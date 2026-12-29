//! Readers for shell command lines: words, steps, stages, targets.

use crate::st_capped_markdown;
use crate::token_accounting::plausible_write_target;
use crate::windows_shell::unwrap_windows_shell_command;

pub(crate) fn split_shell_words_limited(input: &str, limit: usize) -> Vec<String> {
    split_words(input, limit, false)
}

// `windows`: a backslash is an ordinary character (a path's separator), except
// before a double quote, which it escapes.
pub(crate) fn split_words(input: &str, limit: usize, windows: bool) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    let mut single = false;
    let mut double = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '\\' if !single && (!windows || chars.peek() == Some(&'"')) => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !single && !double => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                    if words.len() >= limit {
                        break;
                    }
                }
            }
            c => current.push(c),
        }
    }
    if words.len() < limit && !current.is_empty() {
        words.push(current);
    }
    words
}

fn shell_basename(command: &str) -> &str {
    command.rsplit('/').next().unwrap_or(command)
}

pub(crate) fn unwrap_codex_shell_command(command: &str) -> Option<String> {
    let words = split_shell_words_limited(command, 3);
    if words.len() >= 3 {
        let shell = shell_basename(&words[0]);
        let flag = words[1].as_str();
        let is_shell = matches!(shell, "bash" | "sh" | "zsh");
        let is_command_flag = flag.starts_with('-') && flag.contains('c');
        if is_shell && is_command_flag && !words[2].trim().is_empty() {
            return Some(words[2].trim().to_string());
        }
    }
    unwrap_windows_shell_command(command)
}

// Break a single-line shell command at top-level `;` `|` `||` `&&`
// separators (quote- and escape-aware) so the Transcript expansion shows
// one operation per line.
pub(crate) fn st_line_oriented_command_display(command: &str) -> String {
    let text = command.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.contains('\n') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or('\0');
        if escaped {
            out.push(ch);
            escaped = false;
            i += 1;
            continue;
        }
        if ch == '\\' {
            out.push(ch);
            escaped = true;
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            out.push(ch);
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == ';' || ch == '|' {
            if ch == '|' && next == '|' {
                out.push_str("||\n");
                i += 1;
            } else {
                out.push(ch);
                out.push('\n');
            }
            while chars.get(i + 1).copied() == Some(' ') {
                i += 1;
            }
            i += 1;
            continue;
        }
        if ch == '&' && next == '&' {
            out.push_str("&&\n");
            i += 1;
            while chars.get(i + 1).copied() == Some(' ') {
                i += 1;
            }
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

// A shell heredoc is known to be Markdown when its opening command names a
// `.md` target. Split that body from the shell envelope so the Transcript can
// render the payload as Markdown without treating the surrounding command as
// prose. The display keeps an explicit placeholder between the delimiters.
pub(crate) fn st_bash_markdown_heredoc(command: &str) -> Option<(String, String)> {
    fn markdown_path_hint(line: &str) -> bool {
        let lower = line.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let mut from = 0usize;
        while let Some(found) = lower[from..].find(".md") {
            let after = from + found + 3;
            if after == bytes.len()
                || (!bytes[after].is_ascii_alphanumeric() && bytes[after] != b'_')
            {
                return true;
            }
            from = after;
        }
        false
    }

    fn delimiter(line: &str) -> Option<(String, bool)> {
        let marker = line.find("<<")?;
        let mut rest = &line[marker + 2..];
        if rest.starts_with('<') {
            return None;
        }
        let strip_tabs = rest.starts_with('-');
        if strip_tabs {
            rest = &rest[1..];
        }
        rest = rest.trim_start();
        let first = rest.chars().next()?;
        if first == '\'' || first == '"' {
            let quoted = &rest[first.len_utf8()..];
            let end = quoted.find(first)?;
            let value = &quoted[..end];
            return (!value.is_empty()).then(|| (value.to_string(), strip_tabs));
        }
        let value = rest
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect::<String>();
        (!value.is_empty()).then(|| (value, strip_tabs))
    }

    let normalized = command.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    for start in 0..lines.len() {
        if !markdown_path_hint(lines[start]) {
            continue;
        }
        let Some((end_marker, strip_tabs)) = delimiter(lines[start]) else {
            continue;
        };
        let Some(end) = ((start + 1)..lines.len()).find(|idx| {
            let candidate = if strip_tabs {
                lines[*idx].trim_start_matches('\t')
            } else {
                lines[*idx]
            };
            candidate == end_marker
        }) else {
            continue;
        };
        let markdown = lines[start + 1..end].join("\n");
        if markdown.trim().is_empty() {
            continue;
        }
        let mut display = Vec::with_capacity(lines.len() - (end - start) + 1);
        display.extend(lines[..=start].iter().map(|line| (*line).to_string()));
        display.push("# Markdown body rendered below".to_string());
        display.extend(lines[end..].iter().map(|line| (*line).to_string()));
        return Some((
            display.join("\n"),
            st_capped_markdown(markdown.trim_matches('\n')),
        ));
    }
    None
}

// promote-tool-descriptions-to-row: the distinct leading command words of
// a Bash invocation ("cargo, jq, curl"), for the collapsed row's
// Bash (…) detail. Heuristic, not a shell parser: split into segments on
// newlines / && / || / ; / |, take each segment's first token after
// skipping env assignments and wrapper prefixes, basename it, dedupe,
// cap at 4. Heredoc bodies are skipped wholesale (a commit-message
// heredoc's prose lines are not commands).
pub(crate) fn st_bash_command_words(cmd: &str) -> String {
    // Prefixes skipped to reach the real command word.
    const WRAPPERS: [&str; 8] = [
        "sudo", "env", "nohup", "time", "command", "do", "then", "else",
    ];
    // Segment openers whose following tokens are variables/conditions,
    // not commands — the whole segment is dropped.
    const DROPPERS: [&str; 12] = [
        "cd", "export", "set", "exit", "for", "while", "until", "if", "fi", "done", "esac", "case",
    ];
    // Quote-aware segmentation: split on | ; && || and newlines only
    // OUTSIDE single/double quotes, so a pipe inside a grep pattern
    // ("a\|b") can never start a phantom segment (the (grep,
    // nameDetail", head, kind:) specimen, 2026-07-22).
    let mut segments: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut heredoc_end: Option<String> = None;
    for line in cmd.lines() {
        if let Some(end) = &heredoc_end {
            if line.trim() == end.as_str() {
                heredoc_end = None;
            }
            continue;
        }
        for ch in line.chars() {
            if escaped {
                cur.push(ch);
                escaped = false;
                continue;
            }
            match ch {
                '\\' if !in_single => {
                    escaped = true;
                    cur.push(ch);
                }
                '\'' if !in_double => {
                    in_single = !in_single;
                    cur.push(ch);
                }
                '"' if !in_single => {
                    in_double = !in_double;
                    cur.push(ch);
                }
                '|' | ';' | '&' if !in_single && !in_double => {
                    if !cur.trim().is_empty() {
                        segments.push(cur.clone());
                    }
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
        // Line boundary ends a segment, unless a trailing backslash continues
        // the line (outside quotes).
        if escaped {
            escaped = false;
            cur.pop();
            cur.push(' ');
        } else if !in_single && !in_double {
            if !cur.trim().is_empty() {
                segments.push(cur.clone());
            }
            cur.clear();
        }
        if let Some(pos) = line.find("<<") {
            let marker = line[pos + 2..]
                .trim_start_matches(['-', ' '])
                .trim()
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['\'', '"'])
                .to_string();
            if !marker.is_empty()
                && marker
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                heredoc_end = Some(marker);
            }
        }
    }
    if !cur.trim().is_empty() {
        segments.push(cur);
    }
    let mut words: Vec<String> = Vec::new();
    for segment in &segments {
        let mut tokens = segment.split_whitespace().peekable();
        if let Some(first) = tokens.peek() {
            if DROPPERS.contains(&first.trim_start_matches(['(', '{']).trim_end_matches(';')) {
                continue;
            }
        }
        while let Some(tok) = tokens.peek() {
            let t = tok.trim_start_matches(['(', '{', '$']);
            if t.is_empty()
                || WRAPPERS.contains(&t)
                || (t.contains('=')
                    && t.split('=').next().is_some_and(|k| {
                        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    }))
            {
                tokens.next();
                continue;
            }
            break;
        }
        let Some(first) = tokens.next() else { continue };
        let word = first
            .trim_start_matches(['(', '{'])
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches([')', '}'])
            .to_string();
        // Bare tool names only: alphabetic start, then [alnum . _ + -].
        // Anything carrying quotes, colons, or pattern debris is not a
        // command word.
        let bare = word.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
        if !bare || DROPPERS.contains(&word.as_str()) {
            continue;
        }
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words.truncate(4);
    words.join(", ")
}

// The Transcript shows single-line commands broken after `|`; undo that so a
// pipeline stays one step. Other newlines are step boundaries.
fn task_join_pipe_continuations(command: &str) -> String {
    let text = command.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    for line in text.lines() {
        // A trailing backslash continues the command on the next line.
        if let Some(stripped) = line.strip_suffix('\\') {
            out.push_str(stripped);
            out.push(' ');
            continue;
        }
        out.push_str(line);
        // A heredoc body is data, not commands: stop at the line that opens it.
        if line.contains("<<") {
            out.push('\n');
            break;
        }
        if line.trim_end().ends_with('|') {
            out.push(' ');
        } else {
            out.push('\n');
        }
    }
    out
}

// Quote-aware split on `&&`, `;` and newline. `|` and `||` are not split
// points: a pipeline is one step.
pub(crate) fn task_split_steps(command: &str) -> Vec<String> {
    let text = task_join_pipe_continuations(command);
    let chars: Vec<char> = text.chars().collect();
    let mut steps: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    let flush = |cur: &mut String, steps: &mut Vec<String>| {
        let t = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            steps.push(t);
        }
        cur.clear();
    };
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && quote != Some('\'') {
            cur.push(ch);
            if let Some(n) = chars.get(i + 1) {
                cur.push(*n);
            }
            i += 2;
            continue;
        }
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            cur.push(ch);
            i += 1;
            continue;
        }
        if ch == ';' || ch == '\n' {
            flush(&mut cur, &mut steps);
            i += 1;
            continue;
        }
        if ch == '&' && chars.get(i + 1) == Some(&'&') {
            flush(&mut cur, &mut steps);
            i += 2;
            continue;
        }
        cur.push(ch);
        i += 1;
    }
    flush(&mut cur, &mut steps);
    steps
}

pub(crate) fn task_tokens(step: &str) -> Vec<&str> {
    let mut toks: Vec<&str> = step.split_whitespace().collect();
    // Loop and branch keywords that lead a line of a multi-line script.
    while let Some(t) = toks.first() {
        if matches!(*t, "do" | "then" | "else" | "elif") && toks.len() > 1 {
            toks.remove(0);
        } else {
            break;
        }
    }
    // Wrappers are not the command: leading VAR=value assignments, `env`
    // with its `-u VAR` / VAR=value args, sudo, time, nice, caffeinate, nohup.
    let is_assign = |t: &str| {
        t.split_once('=')
            .map(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(false)
            && !t.starts_with('-')
    };
    loop {
        let Some(t) = toks.first().copied() else {
            break;
        };
        if toks.len() <= 1 {
            break;
        }
        let tbase = t.rsplit('/').next().unwrap_or(t);
        if is_assign(t) {
            // `F=$(sqlite3 …)`: the command is inside the substitution.
            let value = t.split_once('=').map(|(_, v)| v).unwrap_or("");
            match value.strip_prefix("$(").or_else(|| value.strip_prefix('`')) {
                Some(rest) if !rest.is_empty() => toks[0] = rest,
                _ => {
                    toks.remove(0);
                }
            }
        } else if tbase == "env" {
            toks.remove(0);
            while let Some(a) = toks.first().copied() {
                if toks.len() <= 1 {
                    break;
                }
                if a == "-u" && toks.len() > 2 {
                    toks.drain(0..2);
                } else if a.starts_with('-') || is_assign(a) {
                    toks.remove(0);
                } else {
                    break;
                }
            }
        } else if matches!(tbase, "sudo" | "time" | "nice" | "caffeinate" | "nohup") {
            toks.remove(0);
            while let Some(a) = toks.first().copied() {
                if toks.len() <= 1 || !a.starts_with('-') {
                    break;
                }
                toks.remove(0);
                if a == "-n" && toks.len() > 1 && toks[0].chars().all(|c| c.is_ascii_digit()) {
                    toks.remove(0);
                }
            }
        } else {
            break;
        }
    }
    toks
}

fn task_basename(tok: &str) -> String {
    let t = tok.trim_matches(|c| c == '"' || c == '\'');
    t.rsplit('/').next().unwrap_or(t).to_string()
}

// The file a step's `>` / `>>` writes (its last path component).
pub(crate) fn task_redirect_file(text: &str) -> Option<String> {
    let toks: Vec<&str> = text.split_whitespace().collect();
    for (i, t) in toks.iter().enumerate() {
        let rest = t.trim_start_matches(|c: char| c.is_ascii_digit());
        let target = if rest == ">" || rest == ">>" {
            toks.get(i + 1).copied()
        } else {
            rest.strip_prefix(">>").or_else(|| rest.strip_prefix('>'))
        };
        if let Some(f) = target.filter(|f| !f.is_empty() && !f.starts_with('&')) {
            if f != "/dev/null" {
                return Some(task_basename(f));
            }
        }
    }
    None
}

// The file a curl step sends as its body (`--data @…/body.json`).
pub(crate) fn task_data_file(text: &str) -> Option<String> {
    let toks: Vec<&str> = text.split_whitespace().collect();
    for (i, t) in toks.iter().enumerate() {
        if matches!(*t, "-d" | "--data" | "--data-binary" | "--data-raw") {
            let n = toks.get(i + 1)?.trim_matches(|c| c == '"' || c == '\'');
            if let Some(f) = n.strip_prefix('@') {
                return Some(task_basename(f));
            }
        } else if let Some(f) = t.strip_prefix("--data=@") {
            return Some(task_basename(f));
        }
    }
    None
}

/// The command line split into statements (`;`, `&&`, `||`, newline), each
/// into pipeline stages (`|`), each into words with quotes resolved.
/// Redirections are dropped.
#[allow(unused_assignments)]
pub(crate) fn shell_stages(cmd: &str) -> Vec<Vec<Vec<String>>> {
    let mut stmts: Vec<Vec<Vec<String>>> = Vec::new();
    let mut stages: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    macro_rules! end_word {
        () => {
            if in_word {
                words.push(std::mem::take(&mut cur));
                in_word = false;
            }
        };
    }
    macro_rules! end_stage {
        () => {
            end_word!();
            if !words.is_empty() {
                stages.push(std::mem::take(&mut words));
            }
        };
    }
    macro_rules! end_stmt {
        () => {
            end_stage!();
            if !stages.is_empty() {
                stmts.push(std::mem::take(&mut stages));
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            '\\' => {
                if i + 1 < chars.len() && chars[i + 1] != '\n' {
                    in_word = true;
                    cur.push(chars[i + 1]);
                }
                i += 1;
            }
            ';' | '\n' => {
                end_stmt!();
            }
            '&' if chars.get(i + 1) == Some(&'&') => {
                end_stmt!();
                i += 1;
            }
            '&' if cur.ends_with('>') => cur.push('&'),
            '&' => {
                end_stmt!();
            }
            '|' if chars.get(i + 1) == Some(&'|') => {
                end_stmt!();
                i += 1;
            }
            '|' => {
                end_stage!();
            }
            '(' | ')' => {
                end_word!();
            }
            c if c.is_whitespace() => {
                end_word!();
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
        i += 1;
    }
    end_stmt!();
    for stmt in stmts.iter_mut() {
        for st in stmt.iter_mut() {
            *st = strip_redirects(std::mem::take(st));
        }
        stmt.retain(|st| !st.is_empty());
    }
    stmts.retain(|s| !s.is_empty());
    stmts
}

fn strip_redirects(words: Vec<String>) -> Vec<String> {
    let redirect = |w: &str| {
        let t = w.trim_start_matches(|c: char| c.is_ascii_digit());
        t.starts_with('>') || t.starts_with('<')
    };
    let mut out = Vec::new();
    let mut it = words.into_iter();
    while let Some(w) = it.next() {
        if redirect(&w) {
            // `>` alone takes the next word as its file.
            if w.trim_start_matches(|c: char| c.is_ascii_digit()).len() <= 2 && !w.contains('&') {
                let t = w.trim_start_matches(|c: char| c.is_ascii_digit());
                if t == ">" || t == ">>" || t == "<" {
                    it.next();
                }
            }
            continue;
        }
        out.push(w);
    }
    out
}

/// The absolute folder a command moved to (`cd /abs/dir && ...`).
pub(crate) fn shell_dir(cmds: &[String], workdir: Option<String>) -> Option<String> {
    let mut dir = workdir;
    for cmd in cmds {
        for stmt in shell_stages(cmd) {
            if let [stage] = stmt.as_slice() {
                if let [c, d] = stage.as_slice() {
                    if c == "cd" && d.starts_with('/') {
                        dir = Some(d.clone());
                    }
                }
            }
        }
    }
    dir
}

/// The files a shell command line writes: redirect targets (`>`, `>>`, `&>`),
/// `sed -i` and `tee` files, `cp`/`mv` destinations, `rm` targets. A command
/// may both read and write; this reads nothing about the reads.
pub fn shell_write_targets(cmd: &str) -> Vec<String> {
    // A heredoc's body is text, not commands.
    let cmd = &crate::guard_policy::mask_heredoc_bodies(cmd);
    let mut out: Vec<String> = Vec::new();
    let mut push = |w: &str| {
        let w = w.trim_matches(|c| c == '"' || c == '\'' || c == ',');
        if plausible_write_target(w) {
            let w = w.strip_prefix("./").unwrap_or(w).to_string();
            if !out.contains(&w) {
                out.push(w);
            }
        }
    };
    for stmt in shell_stages(cmd) {
        for words in stmt {
            let Some(first) = words.first() else { continue };
            let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
            match first.as_str() {
                "sed"
                    if args
                        .iter()
                        .any(|a| a.starts_with("-i") || *a == "--in-place") =>
                {
                    // The expression is the first non-flag word, unless `-e`
                    // (or `-f`) carries it.
                    let mut skip_expr = !args.iter().any(|a| matches!(*a, "-e" | "-f"));
                    let mut after_e = false;
                    for a in &args {
                        if after_e {
                            after_e = false;
                            continue;
                        }
                        if matches!(*a, "-e" | "-f") {
                            after_e = true;
                            continue;
                        }
                        // `-i ''` (BSD sed) leaves an empty word.
                        if a.starts_with('-') || a.is_empty() {
                            continue;
                        }
                        if skip_expr {
                            skip_expr = false;
                            continue;
                        }
                        push(a);
                    }
                }
                "tee" => {
                    for a in &args {
                        if !a.starts_with('-') {
                            push(a);
                        }
                    }
                }
                "cp" | "mv" => {
                    let files: Vec<&&str> = args.iter().filter(|a| !a.starts_with('-')).collect();
                    if files.len() >= 2 {
                        push(files[files.len() - 1]);
                    }
                }
                "rm" => {
                    for a in &args {
                        if !a.starts_with('-') {
                            push(a);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // Redirections are dropped by `shell_stages`, so find them in the text,
    // outside quotes: a `>` in a quoted grep pattern, jq filter or code
    // snippet is not a redirect.
    let bytes = cmd.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == q {
                quote = None;
            } else if q == b'"' && bytes[i] == b'\\' {
                i += 1;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            quote = Some(bytes[i]);
            i += 1;
            continue;
        }
        if bytes[i] == b'>' {
            let two = i + 1 < bytes.len() && bytes[i + 1] == b'>';
            let mut j = i + if two { 2 } else { 1 };
            // `2>`, `&>` and `>&2`: the fd forms. `>&` names a descriptor.
            if j < bytes.len() && bytes[j] == b'&' {
                i = j + 1;
                continue;
            }
            // Not a heredoc marker or a `->` arrow in prose.
            let before = if i > 0 { bytes[i - 1] } else { b' ' };
            if before == b'-' || before == b'<' || before == b'=' {
                i += 1;
                continue;
            }
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let start = j;
            let quote = bytes.get(j).copied().filter(|c| *c == b'"' || *c == b'\'');
            if let Some(q) = quote {
                j += 1;
                while j < bytes.len() && bytes[j] != q {
                    j += 1;
                }
                push(&cmd[start + 1..j.min(cmd.len())]);
                i = j + 1;
                continue;
            }
            while j < bytes.len() && !matches!(bytes[j], b' ' | b';' | b'|' | b'&' | b'\n' | b')') {
                j += 1;
            }
            push(&cmd[start..j]);
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

const SHELL_READERS: [&str; 10] = [
    "sed", "cat", "head", "tail", "grep", "rg", "nl", "awk", "less", "bat",
];

const FILE_EXTENSIONS: [&str; 22] = [
    "rs", "js", "ts", "tsx", "md", "xmlui", "xs", "json", "jsonl", "py", "sh", "toml", "html",
    "css", "yml", "yaml", "txt", "log", "ps1", "mjs", "lock", "csv",
];

/// The files a shell command line reads, when it uses a reader such as
/// `sed -n`, `cat`, `head`, `tail` or `grep`. A command naming several files
/// is returned with all of them; the caller splits the bytes evenly, which is
/// approximate.
pub fn shell_named_files(cmd: &str) -> Vec<String> {
    let words: Vec<&str> = cmd
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '<' | '>'))
        .collect();
    let reads = words
        .iter()
        .any(|w| SHELL_READERS.contains(&w.trim_matches('"')));
    if !reads {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for w in words {
        let w = w.trim_matches(|c| c == '"' || c == '\'' || c == '`' || c == ',');
        if w.is_empty() || w.starts_with('-') || w.contains('*') || w.contains('$') {
            continue;
        }
        let name = w.rsplit('/').next().unwrap_or(w);
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if stem.is_empty() || !FILE_EXTENSIONS.contains(&ext) {
            continue;
        }
        if !w
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '#'))
        {
            continue;
        }
        let w = w.strip_prefix("./").unwrap_or(w).to_string();
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

#[cfg(test)]
mod bash_command_words_tests {
    use super::st_bash_command_words;

    #[test]
    fn extracts_pipeline_and_compound_commands() {
        assert_eq!(
            st_bash_command_words("rm a.txt \\\n  b.txt\nls \\\n| wc"),
            "rm, ls, wc"
        );
        assert_eq!(st_bash_command_words("grep -n foo bar.txt"), "grep");
        assert_eq!(
            st_bash_command_words("cd /x && cargo build 2>&1 | tail -1"),
            "cargo, tail"
        );
        assert_eq!(
            st_bash_command_words("RUST_LOG=debug /usr/bin/python3 x.py; rg pat | sed s/a/b/"),
            "python3, rg, sed"
        );
    }

    #[test]
    fn heredoc_bodies_are_not_commands() {
        let cmd = "cat > /tmp/msg.txt <<'EOF'\nSplit the paste and submit writes\n\nprose line here\nEOF\njq -n '{}' > /tmp/b.json && curl -sS http://x";
        assert_eq!(st_bash_command_words(cmd), "cat, jq, curl");
    }

    #[test]
    fn quoted_pipes_and_debris_do_not_become_commands() {
        // Live specimen 2026-07-22: pipes inside grep patterns split
        // phantom segments; debris tokens leaked into the parens.
        let cmd = "grep -n \"_parse\\|nameDetail\" f.xs | head -8; grep -c \"kind: 'tool'\\|kind: \\\"tool\\\"\" f.xs";
        assert_eq!(st_bash_command_words(cmd), "grep, head");
        assert_eq!(
            st_bash_command_words("for pid in $(pgrep -f x); do ps -p $pid; done"),
            "ps"
        );
    }

    #[test]
    fn dedupes_and_caps() {
        assert_eq!(st_bash_command_words("grep a; grep b; grep c"), "grep");
        assert_eq!(
            st_bash_command_words("a1 && b2 && c3 && d4 && e5 && f6"),
            "a1, b2, c3, d4"
        );
    }

    #[test]
    fn codex_exec_variants_carry_detail() {
        use crate::st_codex_name_detail;
        let call = serde_json::json!({
            "type": "function_call",
            "name": "exec_command",
            "arguments": "{\"cmd\": \"rg -n foo | sed s/a/b/\"}"
        });
        assert_eq!(st_codex_name_detail(&call), "rg, sed");
        let unified = serde_json::json!({
            "type": "custom_tool_call",
            "name": "exec",
            "input": "await tools.exec_command({cmd:\"git status --short\"});\ntools.exec_command({cmd:\"ls -la\"});"
        });
        assert_eq!(st_codex_name_detail(&unified), "git, ls");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_and_and_semicolon_not_pipes_or_quotes() {
        assert_eq!(
            task_split_steps("cd a && cargo test; echo done"),
            vec!["cd a", "cargo test", "echo done"]
        );
        assert_eq!(
            task_split_steps("echo 'a && b; c' && ls"),
            vec!["echo 'a && b; c'", "ls"]
        );
        assert_eq!(
            task_split_steps("cat f | grep x | wc -l"),
            vec!["cat f | grep x | wc -l"]
        );
        // The Transcript's pipe-broken display is one step again.
        assert_eq!(task_split_steps("cat f |\ngrep x"), vec!["cat f | grep x"]);
        // A backslash continuation joins lines.
        assert_eq!(
            task_split_steps("sqlite3 \\\n  studio.db \"select 1\""),
            vec!["sqlite3 studio.db \"select 1\""]
        );
        // A heredoc body is not split into steps.
        assert_eq!(
            task_split_steps("cat > f <<'EOF'\nfn a() {}\n}\nEOF"),
            vec!["cat > f <<'EOF'"]
        );
    }

    #[test]
    fn shell_reads_name_their_files_and_other_commands_name_none() {
        assert_eq!(
            shell_named_files("sed -n '100,200p' src-tauri/src/lib.rs"),
            vec!["src-tauri/src/lib.rs"]
        );
        assert_eq!(
            shell_named_files("grep -n \"foo\" app/__shell/helpers.js | head -80"),
            vec!["app/__shell/helpers.js"]
        );
        assert_eq!(shell_named_files("cat a.md b.md"), vec!["a.md", "b.md"]);
        assert!(shell_named_files("cargo build --manifest-path src-tauri/Cargo.toml").is_empty());
    }

    #[test]
    fn heredoc_text_is_not_a_file_written() {
        assert_eq!(
            shell_write_targets("git commit -F - <<'EOF'\nrm docs/old.md\na > b.length\nEOF"),
            Vec::<String>::new()
        );
        assert_eq!(
            shell_write_targets("cat > notes.md <<EOF\nmv a.rs b.rs\nEOF\nrm c.md"),
            ["c.md", "notes.md"]
        );
    }

    #[test]
    fn shell_write_targets_find_redirects_sed_tee_and_moves_and_skip_devices() {
        let w = |c: &str| shell_write_targets(c);
        assert_eq!(w("echo x > /tmp/out.json"), ["/tmp/out.json"]);
        assert_eq!(w("cat a.txt >> notes.md 2>&1"), ["notes.md"]);
        assert_eq!(w("sed -i '' 's/a/b/' /r/d.toml"), ["/r/d.toml"]);
        assert_eq!(w("sed -i -e 's/a/b/' x.rs y.rs"), ["x.rs", "y.rs"]);
        assert_eq!(w("jq . in.json | tee -a /tmp/log.txt"), ["/tmp/log.txt"]);
        assert_eq!(w("cp src/a.rs /tmp/backup/a.rs"), ["/tmp/backup/a.rs"]);
        assert_eq!(w("rm -f docs/old.md"), ["docs/old.md"]);
        assert!(w("cargo test 2>&1 | head").is_empty());
        assert!(w("grep -n 'x -> y' lib.rs > /dev/null").is_empty());
        assert!(
            w("echo \"$OUT\" > $FILE").is_empty(),
            "shell expansion is not a file"
        );
        assert!(w("sed -n '1,5p' a.rs").is_empty(), "sed without -i reads");
        assert!(
            w("grep -n 'if n > 0' lib.rs").is_empty(),
            "a quoted > is not a redirect"
        );
        assert!(w("jq '.[] | select(.n > 5000)' x.json").is_empty());
        assert!(w("awk '$1 > 200' f.txt | head").is_empty());
        assert!(
            w("echo x > deadline").is_empty(),
            "no slash or extension: not taken for a file"
        );
        assert_eq!(w("printf '%s' \"a > b\" > out.txt"), ["out.txt"]);
    }
}
