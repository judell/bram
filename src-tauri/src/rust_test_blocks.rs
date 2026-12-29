//! Where the `#[cfg(test)]` modules of a Rust source start and end.

/// The 1-based inclusive line spans of every `#[cfg(test)] mod name { ... }`
/// in Rust source, found by brace counting that skips strings, raw strings,
/// char literals and comments.
pub fn test_spans(src: &str) -> Vec<(u32, u32)> {
    const ATTR: &str = "#[cfg(test)]";
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut line: u32 = 1;
    let mut depth: i64 = 0;
    let mut spans = Vec::new();
    let mut pending: Option<u32> = None;
    let mut saw_mod = false;
    let mut open: Option<(u32, i64)> = None;
    while i < n {
        let c = b[i];
        match c {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < n && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut nest = 1;
                i += 2;
                while i < n && nest > 0 {
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        nest += 1;
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        nest -= 1;
                        i += 2;
                    } else {
                        if b[i] == b'\n' {
                            line += 1;
                        }
                        i += 1;
                    }
                }
            }
            b'"' => {
                i += 1;
                while i < n && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    if i < n && b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'\'' => {
                let rest = &src[i + 1..];
                match rest.chars().next() {
                    Some('\\') => {
                        // '\n', '\'', '\u{..}': skip to the closing quote.
                        i += 2;
                        while i < n && b[i] != b'\'' {
                            i += 1;
                        }
                        i += 1;
                    }
                    Some(ch) if b.get(i + 1 + ch.len_utf8()) == Some(&b'\'') => {
                        i += 2 + ch.len_utf8();
                    }
                    _ => i += 1, // a lifetime
                }
            }
            b'#' if src[i..].starts_with(ATTR) => {
                if open.is_none() {
                    pending = Some(line);
                    saw_mod = false;
                }
                i += ATTR.len();
            }
            b'{' => {
                if let Some(l) = pending.take() {
                    if saw_mod && open.is_none() {
                        open = Some((l, depth));
                    }
                }
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if let Some((l, d)) = open {
                    if depth == d {
                        spans.push((l, line));
                        open = None;
                    }
                }
                i += 1;
            }
            b';' => {
                pending = None;
                i += 1;
            }
            c if c == b'_' || c.is_ascii_alphabetic() => {
                let start = i;
                while i < n && (b[i] == b'_' || b[i].is_ascii_alphanumeric()) {
                    i += 1;
                }
                let word = &src[start..i];
                if matches!(word, "r" | "br" | "cr") && matches!(b.get(i), Some(b'"') | Some(b'#'))
                {
                    let mut hashes = 0;
                    let mut j = i;
                    while b.get(j) == Some(&b'#') {
                        hashes += 1;
                        j += 1;
                    }
                    if b.get(j) == Some(&b'"') {
                        j += 1;
                        loop {
                            if j >= n {
                                break;
                            }
                            if b[j] == b'\n' {
                                line += 1;
                            }
                            if b[j] == b'"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&b'#'))
                            {
                                j += 1 + hashes;
                                break;
                            }
                            j += 1;
                        }
                        i = j;
                        continue;
                    }
                }
                if pending.is_some() && word == "mod" {
                    saw_mod = true;
                }
            }
            _ => i += 1,
        }
    }
    spans
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SRC: &str = r##"fn a() {
    let s = "}{ not code";
    let c = '{';
    let lt: &'static str = "x";
}
#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = r#"}}}"#;
    #[test]
    fn t() {
        assert_eq!(format!("{}", 1), "1");
    }
}
fn after() {}
#[cfg(test)]
#[path = "x.rs"]
mod other;
#[cfg(test)]
mod second {
    // } in a comment
    fn q() {}
}
"##;

    #[test]
    fn test_spans_skip_braces_in_strings_chars_and_comments() {
        let spans = test_spans(SRC);
        assert_eq!(spans, vec![(6, 14), (19, 23)], "{spans:?}");
    }
}
