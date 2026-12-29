//! Readers for git's printed output: quoted paths and diff text.

// Added for the library switch that follows; the import keeps it declared as used.
use gix_quote as _;

// A path as git prints it in line-based output (status, --numstat,
// --name-only, `diff --git` headers), as its real name. Git wraps a name in
// quotes and escapes it when it holds a quote, a backslash, a control
// character or, by default (core.quotePath), any non-ASCII byte: `café.txt`
// is printed as `"caf\303\251.txt"`. An unquoted name comes back as it is.
pub(crate) fn git_unquote_path(printed: &str) -> String {
    let Some(inner) = printed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return printed.to_string();
    };
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 == bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let octal = bytes
            .get(i + 1..i + 4)
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u8::from_str_radix(d, 8).ok());
        if let Some(byte) = octal {
            out.push(byte);
            i += 4;
            continue;
        }
        out.push(match bytes[i + 1] {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            other => other,
        });
        i += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// The new-side path of a `diff --git ` header, given what follows that
// prefix: `a/<p> b/<p>`, with either side quoted when its name needs it.
pub(crate) fn diff_header_new_path(rest: &str) -> Option<String> {
    if rest.ends_with('"') {
        // A quote inside a quoted name is escaped, so ` "b/` starts the side.
        let at = rest.rfind(" \"b/")?;
        return git_unquote_path(&rest[at + 1..])
            .strip_prefix("b/")
            .map(str::to_string);
    }
    // Both sides name the same path unless this is a rename: split in half,
    // so a name holding " b/" stays whole.
    let half = rest.len() / 2;
    if let (Some(a), Some(b)) = (rest.get(..half), rest.get(half..)) {
        if let (Some(a), Some(b)) = (a.strip_prefix("a/"), b.strip_prefix(" b/")) {
            if a == b {
                return Some(b.to_string());
            }
        }
    }
    rest.split_once(" b/").map(|(_, b)| b.to_string())
}

// One file's section of a `git diff -U0 --full-index` output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineDiffFile {
    pub(crate) path: String,
    pub(crate) old_blob: String,
    pub(crate) new_blob: String,
    // (old_start, old_count, new_start, new_count); a missing count is 1.
    pub(crate) hunks: Vec<(usize, usize, usize, usize)>,
}

fn parse_hunk_range(s: &str) -> Option<(usize, usize)> {
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

pub(crate) fn parse_line_diff(text: &str) -> Vec<LineDiffFile> {
    let mut out: Vec<LineDiffFile> = Vec::new();
    let mut in_hunks = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let path = diff_header_new_path(rest).unwrap_or_default();
            out.push(LineDiffFile {
                path,
                ..Default::default()
            });
            in_hunks = false;
            continue;
        }
        let Some(cur) = out.last_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("@@ -") {
            // Hunk body lines start with ' ', '+', '-' or '\', never "@@",
            // so this cannot be content.
            in_hunks = true;
            if let Some((spec, _)) = rest.split_once(" @@") {
                let mut it = spec.split_whitespace();
                let old = it.next().and_then(parse_hunk_range);
                let new = it
                    .next()
                    .and_then(|s| s.strip_prefix('+'))
                    .and_then(parse_hunk_range);
                if let (Some((a, b)), Some((c, d))) = (old, new) {
                    cur.hunks.push((a, b, c, d));
                }
            }
            continue;
        }
        if in_hunks {
            // Body line; a `+++ b/x` here is added content, not a header.
            continue;
        }
        if let Some(rest) = line.strip_prefix("index ") {
            let ids = rest.split_whitespace().next().unwrap_or("");
            if let Some((old, new)) = ids.split_once("..") {
                cur.old_blob = old.to_string();
                cur.new_blob = new.to_string();
            }
        } else if let Some(p) = line
            .strip_prefix("+++ ")
            // A deleted file's new side is /dev/null; its path is on "---".
            .or_else(|| line.strip_prefix("--- "))
        {
            let name = git_unquote_path(p.trim_end_matches('\t'));
            if let Some(path) = name.strip_prefix("b/").or_else(|| name.strip_prefix("a/")) {
                cur.path = path.to_string();
            }
        }
    }
    out.retain(|f| !f.path.is_empty());
    out
}

// issue-317: split one batched `git diff` into per-file bodies, so batching
// does not cost the per-file `cap_patch` treatment. Keys on the b-side path of
// each `diff --git a/<p> b/<p>` header, unquoted, so the lookup matches the
// string the caller declared.
pub(crate) fn split_diff_by_file(batched: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut current: Option<String> = None;
    let mut body = String::new();
    for line in batched.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(path) = current.take() {
                out.push((path, std::mem::take(&mut body)));
            }
            current = diff_header_new_path(rest);
        }
        if current.is_some() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(path) = current {
        out.push((path, body));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unquotes_what_git_quotes() {
        assert_eq!(git_unquote_path("plain name.txt"), "plain name.txt");
        assert_eq!(
            git_unquote_path(r#""docs/caf\303\251.txt""#),
            "docs/café.txt"
        );
        assert_eq!(git_unquote_path(r#""a \"b\"\t\\c""#), "a \"b\"\t\\c");
        assert_eq!(
            diff_header_new_path("a/x b/y b/x b/y").as_deref(),
            Some("x b/y")
        );
        assert_eq!(
            diff_header_new_path(r#"a/old.txt "b/caf\303\251.txt""#).as_deref(),
            Some("café.txt")
        );
    }

    #[test]
    fn parser_reads_paths_blobs_and_hunks_across_files() {
        let z = "0".repeat(40);
        let b1 = "1".repeat(40);
        let b2 = "2".repeat(40);
        let b3 = "3".repeat(40);
        let text = format!(
            "diff --git a/m.txt b/m.txt\nindex {b1}..{b2} 100644\n--- a/m.txt\n+++ b/m.txt\n\
@@ -3 +3 @@\n-old\n+new\n@@ -10,0 +11,2 @@\n+x\n+++ b/fake\n\
diff --git a/n.txt b/n.txt\nnew file mode 100644\nindex {z}..{b3} \n--- /dev/null\n+++ b/n.txt\n\
@@ -0,0 +1,2 @@\n+p\n+q\n\
diff --git a/d.txt b/d.txt\ndeleted file mode 100644\nindex {b1}..{z}\n--- a/d.txt\n+++ /dev/null\n\
@@ -1,3 +0,0 @@\n-a\n-b\n-c\n\
diff --git a/bin.dat b/bin.dat\nindex {b2}..{b3} 100644\nBinary files a/bin.dat and b/bin.dat differ\n"
        );
        let files = parse_line_diff(&text);
        assert_eq!(
            files,
            vec![
                LineDiffFile {
                    path: "m.txt".into(),
                    old_blob: b1.clone(),
                    new_blob: b2.clone(),
                    hunks: vec![(3, 1, 3, 1), (10, 0, 11, 2)],
                },
                LineDiffFile {
                    path: "n.txt".into(),
                    old_blob: z.clone(),
                    new_blob: b3.clone(),
                    hunks: vec![(0, 0, 1, 2)],
                },
                LineDiffFile {
                    path: "d.txt".into(),
                    old_blob: b1,
                    new_blob: z,
                    hunks: vec![(1, 3, 0, 0)],
                },
                LineDiffFile {
                    path: "bin.dat".into(),
                    old_blob: b2,
                    new_blob: b3,
                    hunks: vec![],
                },
            ]
        );
    }

    #[test]
    fn batched_diff_splits_into_per_file_bodies() {
        // issue-317: batching must not cost the per-file cap_patch treatment,
        // so one `git diff` over many paths is split back apart by header.
        let batched = "diff --git a/src/a.rs b/src/a.rs\nindex 111..222 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/docs/b.md b/docs/b.md\nindex 333..444 100644\n--- a/docs/b.md\n+++ b/docs/b.md\n@@ -1 +1 @@\n-x\n+y\n";
        let parts = split_diff_by_file(batched);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert_eq!(parts[0].0, "src/a.rs");
        assert_eq!(parts[1].0, "docs/b.md");
        assert!(parts[0].1.contains("+new"), "{}", parts[0].1);
        assert!(!parts[0].1.contains("docs/b.md"), "bodies must not bleed");
        assert!(parts[1].1.contains("+y"), "{}", parts[1].1);
    }

    #[test]
    fn batched_diff_split_handles_quoted_paths_and_empty_input() {
        // git quotes paths that need escaping; the key must match what the
        // item declared.
        let batched = "diff --git \"a/we ird.txt\" \"b/we ird.txt\"\n@@ -1 +1 @@\n+z\n";
        let parts = split_diff_by_file(batched);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].0, "we ird.txt");
        assert!(split_diff_by_file("").is_empty());
    }
}
