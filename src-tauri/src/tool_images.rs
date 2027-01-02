//! tool-step-shows-its-picture: the pictures a tool step read, such as a
//! screenshot an agent opened. They come from the session's own record, so
//! they show after the file itself is gone. `/__turns` carries only how many a
//! step has; the pane asks for each one here when the step is opened.

use crate::st_decode_base64;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where a result part keeps its picture.
enum Source<'a> {
    Base64(&'a str),
    /// Antigravity saves its own copy and records the path.
    File(&'a str),
}

fn source(part: &Value) -> Option<Source<'_>> {
    let (uri, is_image) = match part["type"].as_str()? {
        // Claude.
        "image" => {
            let inline = part["source"]["type"] == "base64";
            return part["source"]["data"]
                .as_str()
                .filter(|_| inline)
                .map(Source::Base64);
        }
        // Codex.
        "input_image" | "output_image" => (&part["image_url"], true),
        // OpenCode's own shape, which Antigravity's export follows.
        "file" => (
            &part["uri"],
            part["mime"]
                .as_str()
                .is_some_and(|m| m.starts_with("image/")),
        ),
        _ => return None,
    };
    let uri = uri.as_str().filter(|_| is_image)?;
    match uri.strip_prefix("data:") {
        Some(data) => data.split_once(";base64,").map(|(_, d)| Source::Base64(d)),
        None if Path::new(uri).is_absolute() => Some(Source::File(uri)),
        None => None,
    }
}

/// A saved copy, if it is still there and inside the folder that holds them.
fn saved_copy(path: &str, media_root: Option<&Path>) -> Option<PathBuf> {
    let root = media_root?.canonicalize().ok()?;
    let path = Path::new(path).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}

/// How many of a result's pictures can be shown, and whether any is gone.
pub(crate) fn count(content: &Value, media_root: Option<&Path>) -> (usize, bool) {
    let all: Vec<Source> = content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(source)
        .collect();
    let shown = all
        .iter()
        .filter(|s| match s {
            Source::Base64(_) => true,
            Source::File(path) => saved_copy(path, media_root).is_some(),
        })
        .count();
    (shown, shown < all.len())
}

/// Only what a browser shows as a still picture, told by its first bytes.
fn content_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The `index`th picture that `tool_id`'s result holds, counted as `count`
/// counts them.
pub(crate) fn find(
    jsonl: &str,
    tool_id: &str,
    index: usize,
    media_root: Option<&Path>,
) -> Option<(&'static str, Vec<u8>)> {
    if tool_id.is_empty() {
        return None;
    }
    let bytes = jsonl
        .lines()
        .filter(|line| line.contains(tool_id))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|record| {
            result_content(&record, tool_id)?
                .as_array()?
                .iter()
                .filter_map(|part| match source(part)? {
                    Source::Base64(data) => Some(Ok(data.to_string())),
                    Source::File(path) => saved_copy(path, media_root).map(Err),
                })
                .nth(index)
        })
        .and_then(|found| match found {
            Ok(data) => st_decode_base64(&data),
            Err(path) => std::fs::read(path).ok(),
        })?;
    Some((content_type(&bytes)?, bytes))
}

/// The result `record` gives for `tool_id`, if it is one.
fn result_content<'a>(record: &'a Value, tool_id: &str) -> Option<&'a Value> {
    let payload = &record["payload"];
    if payload["call_id"] == tool_id {
        return payload.get("output");
    }
    record["message"]["content"]
        .as_array()?
        .iter()
        .find(|part| part["type"] == "tool_result" && part["tool_use_id"] == tool_id)?
        .get("content")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    const GIF: &str = "R0lGODlhAQABAAAAACwAAAAAAQABAAACAkQBADs=";

    fn claude(content: Value) -> String {
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": content}]}})
        .to_string()
    }

    #[test]
    fn each_agents_record_gives_its_pictures() {
        let claude_line = claude(json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG}},
            {"type": "text", "text": "and"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/gif", "data": GIF}}
        ]));
        let codex_line = json!({"type": "response_item", "payload": {
            "type": "function_call_output", "call_id": "t1", "output": [
                {"type": "input_text", "text": "Script completed"},
                {"type": "input_image", "image_url": format!("data:image/png;base64,{PNG}")},
                {"type": "input_image", "image_url": format!("data:image/gif;base64,{GIF}")}]}})
        .to_string();
        let opencode_line = claude(json!([
            {"type": "text", "text": "Image read successfully"},
            {"type": "file", "uri": format!("data:image/png;base64,{PNG}"), "mime": "image/png"},
            {"type": "file", "uri": format!("data:image/gif;base64,{GIF}"), "mime": "image/gif"}
        ]));
        for line in [claude_line, codex_line, opencode_line] {
            let log = format!(
                "{}\n{line}\n",
                claude(json!("t1 was only text")).replace("\"t1\"", "\"t0\"")
            );
            let record: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(
                count(result_content(&record, "t1").unwrap(), None),
                (2, false)
            );
            let kind = |n| find(&log, "t1", n, None).map(|(kind, _)| kind);
            assert_eq!(
                [kind(0), kind(1), kind(2)],
                [Some("image/png"), Some("image/gif"), None]
            );
            assert_eq!(find(&log, "t0", 0, None), None);
            assert_eq!(find(&log, "", 0, None), None);
        }
    }

    #[test]
    fn a_saved_copy_shows_only_from_the_agents_own_folder() {
        let root = std::env::temp_dir().join(format!("bram-tool-images-{}", std::process::id()));
        let media = root.join("media");
        std::fs::create_dir_all(&media).unwrap();
        let png = st_decode_base64(PNG).unwrap();
        std::fs::write(media.join("a.png"), &png).unwrap();
        std::fs::write(root.join("secret.png"), &png).unwrap();
        let part = |path: PathBuf| json!([{"type": "file", "uri": path, "mime": "image/png"}]);
        for (path, want) in [
            (media.join("a.png"), (1, false)),
            (media.join("gone.png"), (0, true)),
            (media.join("../secret.png"), (0, true)),
        ] {
            let content = part(path.clone());
            assert_eq!(count(&content, Some(&media)), want, "{}", path.display());
            let found = find(&claude(content), "t1", 0, Some(&media));
            assert_eq!(found.is_some(), want.0 == 1, "{}", path.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_not_a_picture_is_left_out() {
        let text = claude(json!([{"type": "image", "source":
            {"type": "base64", "media_type": "image/png", "data": "PHN2Zz48L3N2Zz4="}}]));
        assert_eq!(find(&text, "t1", 0, None), None);
        for content in [
            json!("plain"),
            json!([{"type": "file", "uri": "data:text/html;base64,PGI+", "mime": "text/html"}]),
            json!([{"type": "input_image", "image_url": "https://example.com/a.png"}]),
        ] {
            assert_eq!(count(&content, None), (0, false), "{content}");
        }
    }
}
