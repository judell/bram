//! Readers for shell command lines: words, steps, stages, targets.
//!
//! `read_shell` is the one reader. The functions below it ask it for a line's
//! commands and keep only their own choices.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use tree_sitter::Node;

use crate::guard_policy::mask_heredoc_bodies;
use crate::st_capped_markdown;
use crate::token_accounting::plausible_write_target;
use crate::windows_shell::unwrap_windows_shell_command;

/// A shell line, read. Ranges are byte offsets into `text`.
#[derive(Debug, Default)]
pub(crate) struct ShellLine {
    /// The line with LF endings and heredoc bodies blanked. Text without
    /// newlines is unchanged.
    pub(crate) text: String,
    /// Every command, in line order, however deep in loops or `$(…)`.
    pub(crate) commands: Vec<ShellCommand>,
    /// Where each `;`, `;;`, `|`, `&&` and `||` outside quotes and `$(…)` ends.
    pub(crate) operator_ends: Vec<usize>,
    /// Each `for` loop's variable with a value it takes.
    pub(crate) loop_values: Vec<(String, String)>,
    /// Set when `read_unparsed` guessed the commands. The guard must not
    /// judge a line by a guess.
    pub(crate) unread: Option<Unread>,
    /// With `unread`, the commands in the parts the grammar did read.
    parts: Vec<ShellCommand>,
}

impl ShellLine {
    /// The commands the grammar read, never a guess.
    pub(crate) fn parsed_commands(&self) -> &[ShellCommand] {
        match self.unread {
            Some(_) => &self.parts,
            None => &self.commands,
        }
    }
}

/// Why the grammar's tree for a line wasn't used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Unread {
    /// The grammar found an error in it.
    Error,
    /// Too deep to walk (`MAX_DEPTH`), or still joining lines after `MAX_PARSES`.
    TooComplex,
}

#[derive(Debug)]
pub(crate) struct ShellCommand {
    /// Name and arguments, without leading `VAR=value`s. A line that only
    /// assigns keeps the assignment as its word; a redirect on a whole loop
    /// or group is a command with no words.
    pub(crate) words: Vec<ShellWord>,
    pub(crate) redirects: Vec<ShellRedirect>,
    pub(crate) range: Range<usize>,
    pub(crate) link: Link,
    pub(crate) place: Place,
    /// Inside `( … )`, whose `cd` ends with it.
    pub(crate) in_subshell: bool,
}

#[derive(Debug)]
pub(crate) struct ShellWord {
    /// Quotes and escapes resolved; `$x` and `$(…)` as written.
    pub(crate) text: String,
    pub(crate) range: Range<usize>,
}

#[derive(Debug)]
pub(crate) struct ShellRedirect {
    /// As written, without the descriptor: `>`, `>>`, `&>`, `>&`, `<`, `<<`…
    pub(crate) op: String,
    /// The file, the descriptor, or the heredoc's tag.
    pub(crate) target: ShellWord,
}

/// What joins a command to the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Link {
    /// `;`, `&&`, `&`, a new line, or the first command of a loop or group.
    Start,
    Or,
    Pipe,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    Line,
    /// Inside the `$(…)` of a line that only assigns: `F=$(git log)`.
    Assignment,
    /// Inside any other `$(…)`, `` `…` `` or `<(…)`.
    Substitution,
}

impl ShellCommand {
    fn new(range: Range<usize>, link: Link, place: Place) -> Self {
        ShellCommand {
            words: Vec::new(),
            redirects: Vec::new(),
            range,
            link,
            place,
            in_subshell: false,
        }
    }

    fn args(&self) -> impl Iterator<Item = &str> {
        self.words.iter().skip(1).map(|w| w.text.as_str())
    }

    /// The words from the command a wrapper such as `sudo` runs, or all of
    /// them.
    pub(crate) fn unwrapped(&self) -> &[ShellWord] {
        let mut words = self.words.as_slice();
        while let Some(first) = words.first() {
            let wrapper = first.bare();
            let value_options: &[&str] = match wrapper.as_str() {
                "sudo" => &["-u", "-g"],
                "env" => &["-u"],
                "nice" => &["-n"],
                "xargs" => &["-I", "-L", "-n", "-P"],
                "time" | "nohup" | "command" | "exec" | "caffeinate" => &[],
                _ => break,
            };
            words = &words[1..];
            while let Some(word) = words.first() {
                if !word.text.starts_with('-') && !is_assignment(&word.text) {
                    break;
                }
                let taken = 1 + usize::from(value_options.contains(&word.text.as_str()));
                words = words.get(taken..).unwrap_or(&[]);
            }
        }
        words
    }
}

impl ShellWord {
    /// The word as bash runs it when it names a command: `text` keeps a
    /// backslash inside a word, for Windows paths.
    pub(crate) fn bare(&self) -> String {
        self.text.replace('\\', "")
    }

    /// Two words with nothing between them are one: the grammar ends a word at
    /// the second `$` of `$dir/$name.json`.
    fn extend(&mut self, rest: ShellWord) {
        self.text += &rest.text;
        self.range.end = rest.range.end;
    }
}

impl ShellRedirect {
    /// `>&2`, `2>&1`, `>&-` and `>&3-` name a descriptor, not a file.
    pub(crate) fn writes_file(&self) -> bool {
        let target = &self.target.text;
        let digits = target.strip_suffix('-').unwrap_or(target);
        let descriptor = self.op.ends_with('&') && digits.chars().all(|c| c.is_ascii_digit());
        self.op.contains('>') && !descriptor
    }
}

/// The commands on a shell line. A tree with any error in it isn't trusted:
/// the grammar recovers by guessing, and a guess can take a word for a command.
/// The whole line then goes to `read_unparsed`.
///
/// The last line read is kept, since a caller asks several questions of one.
pub(crate) fn read_shell(command: &str) -> Rc<ShellLine> {
    thread_local! {
        static LAST: RefCell<Option<(String, Rc<ShellLine>)>> = const { RefCell::new(None) };
    }
    LAST.with_borrow_mut(|last| match last {
        Some((text, line)) if text == command => line.clone(),
        _ => {
            let line = Rc::new(read_shell_uncached(command));
            *last = Some((command.to_string(), line.clone()));
            line
        }
    })
}

fn read_shell_uncached(command: &str) -> ShellLine {
    // Blanked before parsing: tree-sitter-bash ends `<<'E'` at a body line
    // that merely begins with `E`, and reads the rest of the body as commands
    // without reporting an error.
    let text = mask_heredoc_bodies(&unix_lines(command));
    let (trees, unread) = bash_trees(&text);
    let mut reader = TreeReader {
        line: ShellLine {
            text,
            unread,
            ..Default::default()
        },
        last: 0,
        subshells: 0,
    };
    let root = trees.last().map(|tree| tree.root_node());
    if unread.is_none() {
        root.inspect(|root| reader.children(*root, Link::Start, Place::Line));
        return reader.line;
    }
    let mut pending: Vec<Node> = root.into_iter().collect();
    while let Some(node) = pending.pop() {
        if node.has_error() || too_deep(node) {
            let children: Vec<Node> = node.children(&mut node.walk()).collect();
            pending.extend(children.into_iter().rev());
        } else if node.kind() == "file_redirect" {
            // Its command is among the parts that weren't read.
            let at = reader.line.commands.len();
            let command = ShellCommand::new(node.byte_range(), Link::Start, Place::Line);
            reader.line.commands.push(command);
            reader.redirect(node, at, Place::Line);
        } else {
            reader.walk(node, Link::Start, Place::Line);
        }
    }
    read_unparsed(ShellLine {
        text: reader.line.text,
        unread,
        parts: reader.line.commands,
        ..Default::default()
    })
}

/// The tree is walked by recursion, and a stack overflow ends the whole app.
/// The deepest of 85,000 recorded commands has 39 levels; a debug build
/// overflows a 2 MB stack past 1,100. `a && b && …` adds a level each.
const MAX_DEPTH: usize = 200;

/// Recorded commands need 2 at most.
const MAX_PARSES: usize = 5;

/// The library's readings of a line. The grammar can take two lines for one
/// command (`ls | head -5`, then `echo x 2>&1`); each further tree has such
/// lines apart, and the last is right. With an `Unread`, the last is the one
/// that has the error, or is too deep to walk by recursion.
pub(crate) fn bash_trees(text: &str) -> (Vec<tree_sitter::Tree>, Option<Unread>) {
    let mut trees = Vec::new();
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        return (trees, Some(Unread::Error));
    }
    let mut source = text.to_string();
    for _ in 0..MAX_PARSES {
        let Some(tree) = parser.parse(&source, None) else {
            return (trees, Some(Unread::Error));
        };
        let root = tree.root_node();
        let unread = if root.has_error() {
            Some(Unread::Error)
        } else {
            too_deep(root).then_some(Unread::TooComplex)
        };
        if unread.is_some() {
            trees.push(tree);
            return (trees, unread);
        }
        let mut joins = Vec::new();
        joined_lines(tree.root_node(), &source, &mut joins);
        trees.push(tree);
        if joins.is_empty() {
            return (trees, None);
        }
        // A `;` means the same there and can't be misread.
        for at in joins {
            source.replace_range(at..at + 1, ";");
        }
    }
    (trees, Some(Unread::TooComplex))
}

fn too_deep(node: Node) -> bool {
    let mut cursor = node.walk();
    let mut depth = 0;
    while depth <= MAX_DEPTH {
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
            depth -= 1;
        }
    }
    true
}

/// The unescaped line ends between the parts of one command.
fn joined_lines(node: Node, source: &str, out: &mut Vec<usize>) {
    let one_line = node.kind().ends_with("command")
        || matches!(
            node.kind(),
            "file_redirect" | "redirected_statement" | "variable_assignments"
        );
    let mut end = node.start_byte();
    for child in node.children(&mut node.walk()) {
        let gap = &source[end..child.start_byte().max(end)];
        let newline = gap.find('\n').filter(|at| !gap[..*at].ends_with('\\'));
        out.extend(newline.filter(|_| one_line).map(|at| end + at));
        end = child.end_byte();
        joined_lines(child, source, out);
    }
}

fn unix_lines(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

struct TreeReader {
    line: ShellLine,
    /// The command a redirect after a pipeline or list belongs to.
    last: usize,
    subshells: usize,
}

impl TreeReader {
    fn children(&mut self, node: Node, mut link: Link, place: Place) {
        // In a test or a `for ((…))` these aren't operators.
        let operators = !matches!(node.kind(), "binary_expression" | "c_style_for_statement");
        let mut after_group = false;
        for child in node.children(&mut node.walk()) {
            if child.is_named() {
                self.walk(child, link, place);
                link = Link::Start;
                after_group = is_group(child);
                continue;
            }
            link = match child.kind() {
                "|" if node.kind() == "case_item" => continue,
                "||" => Link::Or,
                // `done | sort`: the loop's last command isn't what's piped.
                "|" | "|&" if !after_group => Link::Pipe,
                "|" | "|&" | "&&" | ";" | ";;" => Link::Start,
                _ => continue,
            };
            let ends_nothing = child.start_byte() == child.end_byte();
            if operators && place == Place::Line && !ends_nothing {
                self.line.operator_ends.push(child.end_byte());
            }
        }
    }

    fn walk(&mut self, node: Node, link: Link, place: Place) {
        match node.kind() {
            "command"
            | "declaration_command"
            | "unset_command"
            | "test_command"
            | "variable_assignment"
            | "variable_assignments" => self.command(node, link, place),
            "redirected_statement" => {
                let body = node.child_by_field_name("body");
                if let Some(body) = body {
                    self.walk(body, link, place);
                }
                if body.is_none_or(is_group) {
                    self.last = self.line.commands.len();
                    self.line.commands.push(ShellCommand::new(
                        node.end_byte()..node.end_byte(),
                        Link::Start,
                        place,
                    ));
                }
                let at = self.last;
                for redirect in node.children_by_field_name("redirect", &mut node.walk()) {
                    self.redirect(redirect, at, place);
                }
            }
            "for_statement" => {
                if let Some(variable) = node.child_by_field_name("variable") {
                    let name = self.shell_word(variable).text;
                    for value in node.children_by_field_name("value", &mut node.walk()) {
                        let value = self.shell_word(value).text;
                        self.line.loop_values.push((name.clone(), value));
                    }
                }
                self.children(node, link, place);
            }
            "command_substitution" | "process_substitution" => {
                let place = match place {
                    Place::Line => Place::Substitution,
                    inner => inner,
                };
                self.children(node, Link::Start, place);
            }
            "subshell" => {
                self.subshells += 1;
                self.children(node, link, place);
                self.subshells -= 1;
            }
            _ => self.children(node, link, place),
        }
    }

    fn command(&mut self, node: Node, link: Link, place: Place) {
        let at = self.line.commands.len();
        let mut command = ShellCommand::new(node.byte_range(), link, place);
        command.in_subshell = self.subshells > 0;
        self.line.commands.push(command);
        let assigns = node.kind().starts_with("variable_assignment");
        // What a word's own `$(…)` holds.
        let within = match place {
            Place::Substitution => place,
            _ if assigns => Place::Assignment,
            _ => Place::Substitution,
        };
        if assigns {
            self.word(node, at);
            self.children(node, Link::Start, within);
        }
        let mut assigned = node.start_byte();
        for child in node.children(&mut node.walk()).filter(|_| !assigns) {
            // The rest of `f=$dir/$name.json`, which it ends at the second `$`.
            let assignment_goes_on = assigned > node.start_byte() && child.start_byte() == assigned;
            match child.kind() {
                "file_redirect" | "heredoc_redirect" => self.redirect(child, at, place),
                "herestring_redirect" => self.children(child, Link::Start, within),
                // `time (…)`: the commands are the ones inside.
                "subshell" => {
                    self.line.commands[at].words.clear();
                    self.walk(child, Link::Start, place);
                }
                kind if assignment_goes_on
                    || (kind == "variable_assignment" && node.kind() == "command") =>
                {
                    assigned = child.end_byte();
                    self.children(child, Link::Start, within)
                }
                _ => {
                    self.word(child, at);
                    self.children(child, Link::Start, within);
                }
            }
        }
        if self.line.commands[at].words.is_empty() && assigned > node.start_byte() {
            let range = node.start_byte()..assigned;
            let text = self.line.text[range.clone()].to_string();
            self.line.commands[at].words.push(ShellWord { text, range });
        }
        self.last = at;
    }

    fn word(&mut self, node: Node, at: usize) {
        let word = self.shell_word(node);
        let command = &mut self.line.commands[at];
        command.range.end = command.range.end.max(word.range.end);
        match command.words.last_mut() {
            Some(last) if last.range.end == word.range.start => last.extend(word),
            _ => command.words.push(word),
        }
    }

    fn shell_word(&self, node: Node) -> ShellWord {
        ShellWord {
            text: word_text(node, &self.line.text),
            range: node.byte_range(),
        }
    }

    fn redirect(&mut self, node: Node, at: usize, place: Place) {
        let mut op = String::new();
        let mut target: Option<ShellWord> = None;
        for child in node.children(&mut node.walk()) {
            match (child.kind(), &mut target) {
                ("file_descriptor", _) => {}
                (kind, None) if !child.is_named() => op = kind.to_string(),
                (_, None) => target = Some(self.shell_word(child)),
                (_, Some(_)) if node.kind() == "heredoc_redirect" => {}
                (_, Some(file)) if file.range.end == child.start_byte() => {
                    file.extend(self.shell_word(child))
                }
                // Words after a redirect are still arguments (`2>&1 --body x`),
                // but the grammar keeps them with the redirect.
                _ => self.word(child, at),
            }
        }
        for argument in node.children_by_field_name("argument", &mut node.walk()) {
            self.word(argument, at);
        }
        if let Some(target) = target {
            let command = &mut self.line.commands[at];
            command.range.start = command.range.start.min(node.start_byte());
            command.range.end = command.range.end.max(target.range.end);
            command.redirects.push(ShellRedirect { op, target });
        }
        for inner in node.children_by_field_name("redirect", &mut node.walk()) {
            self.redirect(inner, at, place);
        }
        // The rest of a heredoc's opening line (`<<EOF | grep x`) sits inside
        // the redirect too.
        self.children(node, Link::Start, place);
    }
}

/// A loop, branch, `{ … }` or `( … )`: commands of its own.
fn is_group(node: Node) -> bool {
    match node.kind() {
        "redirected_statement" => node.child_by_field_name("body").is_none_or(is_group),
        "subshell" => true,
        "test_command" => false,
        kind => kind.ends_with("_statement") || kind == "function_definition",
    }
}

/// A word with its quotes and escapes resolved, `$…` left as written.
fn word_text(node: Node, source: &str) -> String {
    let raw = &source[node.byte_range()];
    match node.kind() {
        "raw_string" => raw[1..raw.len() - 1].to_string(),
        "ansi_c_string" => raw[2..raw.len() - 1].to_string(),
        "heredoc_start" => raw.trim_matches(['\'', '"', '\\']).to_string(),
        "simple_expansion"
        | "expansion"
        | "arithmetic_expansion"
        | "command_substitution"
        | "process_substitution"
        | "variable_assignment"
        | "variable_assignments" => raw.to_string(),
        "string" => {
            let (mut out, mut at) = (String::new(), node.start_byte() + 1);
            for child in node.children(&mut node.walk()) {
                if child.is_named() && child.kind() != "string_content" {
                    out += &unescape(&source[at..child.start_byte()], true);
                    out += &source[child.byte_range()];
                    at = child.end_byte();
                }
            }
            out + &unescape(&source[at..node.end_byte() - 1], true)
        }
        _ if node.named_child_count() > 0 => node
            .children(&mut node.walk())
            .map(|child| word_text(child, source))
            .collect(),
        _ => unescape(raw, false),
    }
}

fn unescape(raw: &str, quoted: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        let next = chars.clone().next();
        match (c, next) {
            ('\\', Some('\n')) => _ = chars.next(),
            // Unquoted, bash drops any backslash. One inside a word before a
            // letter is kept, for `C:\x\a.md`: PowerShell reads as bash too.
            ('\\', Some(n))
                if (quoted && matches!(n, '"' | '\\' | '$' | '`'))
                    || (!quoted && (out.is_empty() || !n.is_alphanumeric())) =>
            {
                out.push(n);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// The fallback for text the grammar can't read: PowerShell, a quote left
/// open, a tree too deep to walk, and some valid bash (`echo ==;`). Splits at operators outside quotes,
/// then into words; loop keywords stay as words.
fn read_unparsed(mut line: ShellLine) -> ShellLine {
    let text = std::mem::take(&mut line.text);
    let mut tags = HashSet::new();
    let (mut start, mut link) = (0, Link::Start);
    let mut quote = None;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|(_, n)| *n);
        let (skip, joins) = match c {
            _ if quote == Some(c) => {
                quote = None;
                continue;
            }
            '\\' if quote != Some('\'') && next.is_some_and(|n| !n.is_alphanumeric()) => {
                chars.next();
                continue;
            }
            _ if quote.is_some() => continue,
            '\'' | '"' => {
                quote = Some(c);
                continue;
            }
            '&' if next == Some('&') => (2, Link::Start),
            '|' if next == Some('|') => (2, Link::Or),
            '|' => (1, Link::Pipe),
            // Not the `&` of `2>&1` or `&>`.
            '&' if next != Some('>') && !text[..i].ends_with('>') => (1, Link::Start),
            ';' | '\n' => (1, Link::Start),
            _ => continue,
        };
        push_unparsed(&mut line, &mut tags, &text, start..i, link);
        if skip == 2 {
            chars.next();
        }
        if c != '\n' && c != '&' || skip == 2 {
            line.operator_ends.push(i + skip);
        }
        // `cat f |` carries on to the next line.
        if c != '\n' || !text[start..i].trim().is_empty() {
            link = joins;
        }
        start = i + skip;
    }
    push_unparsed(&mut line, &mut tags, &text, start..text.len(), link);
    line.text = text;
    line
}

/// `tags`: the heredoc tags seen so far.
fn push_unparsed(
    line: &mut ShellLine,
    tags: &mut HashSet<String>,
    text: &str,
    span: Range<usize>,
    link: Link,
) {
    let mut words = word_ranges(&text[span.clone()], usize::MAX, true)
        .into_iter()
        .map(|(text, r)| ShellWord {
            text,
            range: span.start + r.start..span.start + r.end,
        });
    let mut command = ShellCommand::new(span.clone(), link, Place::Line);
    while let Some(mut word) = words.next() {
        command.range.end = word.range.end;
        let raw = text[word.range.clone()].trim_start_matches(|c: char| c.is_ascii_digit());
        let op_len = raw.len() - raw.trim_start_matches(['<', '>', '&']).len();
        if op_len == 0 {
            command.words.push(word);
            continue;
        }
        let op = raw[..op_len].to_string();
        if op_len == raw.len() {
            let Some(next) = words.next() else { break };
            command.range.end = next.range.end;
            word = next;
        } else {
            let at = word.text.find(&op).unwrap_or(0) + op_len;
            word.text.drain(..at);
        }
        command.redirects.push(ShellRedirect { op, target: word });
    }
    if let Some(first) = command.words.first() {
        command.range.start = first.range.start;
    }
    // The line that ends a heredoc isn't a command.
    let ends_heredoc = command
        .words
        .first()
        .is_some_and(|w| tags.contains(&w.text));
    if ends_heredoc || (command.words.is_empty() && command.redirects.is_empty()) {
        return;
    }
    let heredocs = command.redirects.iter().filter(|r| r.op == "<<");
    tags.extend(heredocs.map(|r| r.target.text.clone()));
    line.commands.push(command);
}

pub(crate) fn split_shell_words_limited(input: &str, limit: usize) -> Vec<String> {
    split_words(input, limit, false)
}

// `windows`: a backslash is an ordinary character (a path's separator), except
// before a double quote, which it escapes.
pub(crate) fn split_words(input: &str, limit: usize, windows: bool) -> Vec<String> {
    word_ranges(input, limit, windows)
        .into_iter()
        .map(|(word, _)| word)
        .collect()
}

fn word_ranges(input: &str, limit: usize, windows: bool) -> Vec<(String, Range<usize>)> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut start = 0;
    let mut quote = None;
    let mut chars = input.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        match ch {
            c if quote == Some(c) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            '\\' if quote != Some('\'') && (!windows || matches!(chars.peek(), Some((_, '"')))) => {
                current.extend(chars.next().map(|(_, next)| next));
            }
            c if c.is_whitespace() && quote.is_none() => {
                if !current.is_empty() {
                    words.push((std::mem::take(&mut current), start..i));
                    if words.len() >= limit {
                        return words;
                    }
                }
                start = i + c.len_utf8();
            }
            c => current.push(c),
        }
    }
    if words.len() < limit && !current.is_empty() {
        words.push((current, start..input.len()));
    }
    words
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `NAME=…`
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

pub(crate) fn unwrap_codex_shell_command(command: &str) -> Option<String> {
    let words = split_shell_words_limited(command, 3);
    if words.len() >= 3 {
        let shell = basename(&words[0]);
        let flag = words[1].as_str();
        let is_shell = matches!(shell, "bash" | "sh" | "zsh");
        let is_command_flag = flag.starts_with('-') && flag.contains('c');
        if is_shell && is_command_flag && !words[2].trim().is_empty() {
            return Some(words[2].trim().to_string());
        }
    }
    unwrap_windows_shell_command(command)
}

// Break a single-line shell command after its top-level `;` `|` `||` `&&` so
// the Transcript expansion shows one operation per line.
pub(crate) fn st_line_oriented_command_display(command: &str) -> String {
    let text = unix_lines(command);
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return text.to_string();
    }
    let mut out = String::new();
    let mut at = 0;
    for &end in &read_shell(text).operator_ends {
        out += text[at..end].trim_start_matches(' ');
        out.push('\n');
        at = end;
    }
    out + text[at..].trim_start_matches(' ')
}

// A shell heredoc is known to be Markdown when its opening line names a
// `.md` target. Split that body from the shell envelope so the Transcript can
// render the payload as Markdown without treating the surrounding command as
// prose. The display keeps an explicit placeholder between the delimiters.
pub(crate) fn st_bash_markdown_heredoc(command: &str) -> Option<(String, String)> {
    fn names_markdown(line: &str) -> bool {
        line.to_ascii_lowercase()
            .split(".md")
            .skip(1)
            .any(|after| !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    }
    if !command.contains("<<") {
        return None;
    }
    let source = unix_lines(command);
    let lines: Vec<&str> = source.split('\n').collect();
    let shell = read_shell(command);
    let heredocs = shell.commands.iter().flat_map(|c| {
        let files = c.redirects.iter().map(|r| &r.target);
        let markdown = c.words.iter().chain(files).any(|w| names_markdown(&w.text));
        c.redirects
            .iter()
            .filter(move |r| markdown && r.op.starts_with("<<"))
    });
    // Blanking the bodies kept every line in place.
    let line_ends: Vec<usize> = shell.text.match_indices('\n').map(|(i, _)| i).collect();
    for heredoc in heredocs {
        let start = line_ends.partition_point(|&i| i < heredoc.target.range.start);
        // One that never ends takes in the rest.
        let end = (start + 1..lines.len()).find(|&i| {
            let tabs = if heredoc.op == "<<-" { "\t" } else { "" };
            lines[i].trim_start_matches(tabs) == heredoc.target.text
        })?;
        let markdown = lines[start + 1..end].join("\n");
        if markdown.trim().is_empty() {
            continue;
        }
        let mut display = lines[..=start].to_vec();
        display.push("# Markdown body rendered below");
        display.extend(&lines[end..]);
        return Some((
            display.join("\n"),
            st_capped_markdown(markdown.trim_matches('\n')),
        ));
    }
    None
}

// promote-tool-descriptions-to-row: the distinct command names of a Bash
// invocation ("cargo, jq, curl"), for the collapsed row's Bash (…) detail.
// Capped at 4.
pub(crate) fn st_bash_command_words(cmd: &str) -> String {
    // Prefixes skipped to reach the real command word.
    const WRAPPERS: [&str; 8] = [
        "sudo", "env", "nohup", "time", "command", "do", "then", "else",
    ];
    // Shell plumbing (and, in text the grammar can't read, loop keywords).
    const DROPPERS: [&str; 13] = [
        "cd", "export", "set", "exit", "for", "while", "until", "if", "fi", "done", "esac", "case",
        "read",
    ];
    let mut names: Vec<&str> = Vec::new();
    let shell = read_shell(cmd);
    for command in &shell.commands {
        if command.place == Place::Substitution {
            continue;
        }
        let mut words = command.words.iter().map(|w| w.text.as_str());
        let Some(first) = words.find(|w| !WRAPPERS.contains(w) && !is_assignment(w)) else {
            continue;
        };
        let name = basename(first);
        // Anything carrying quotes, colons, or pattern debris is not a
        // command word.
        let bare = name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
        if bare && !DROPPERS.contains(&name) && !names.contains(&name) {
            names.push(name);
        }
        if names.len() == 4 {
            break;
        }
    }
    names.join(", ")
}

/// The commands as steps: a pipeline or an `||` chain is one. Loop and branch
/// keywords, comments and heredoc bodies belong to none.
pub(crate) fn task_split_steps(command: &str) -> Vec<String> {
    let shell = read_shell(command);
    let mut steps: Vec<Range<usize>> = Vec::new();
    for c in &shell.commands {
        if c.place != Place::Line || c.words.is_empty() {
            continue;
        }
        match steps.last_mut() {
            Some(step) if matches!(c.link, Link::Pipe | Link::Or) => step.end = c.range.end,
            _ => steps.push(c.range.clone()),
        }
    }
    steps
        .into_iter()
        .map(|step| {
            let text = shell.text[step].replace("\\\n", " ");
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

pub(crate) fn task_tokens(step: &str) -> Vec<&str> {
    let shell = read_shell(step);
    // `F=$(sqlite3 …)`: the command is inside the substitution.
    let command = shell
        .commands
        .iter()
        .filter(|c| c.place != Place::Substitution)
        .find(|c| c.words.first().is_some_and(|w| !is_assignment(&w.text)))
        .or(shell.commands.first());
    let mut toks: Vec<&str> = command
        .iter()
        .flat_map(|c| &c.words)
        .filter_map(|w| {
            // `i<rs.length`: a redirect against the word marks a scrap of
            // code, so it stays part of the token.
            let rest = step.get(w.range.end..)?;
            let glued = rest.starts_with(['<', '>']).then(|| rest.split(' ').next());
            step.get(w.range.start..w.range.end + glued.flatten().map_or(0, str::len))
        })
        .collect();
    // Wrappers are not the command: `env` with its `-u VAR` / VAR=value args,
    // sudo, time, nice, caffeinate, nohup; and the loop and branch keywords
    // and assignments left in text the grammar can't read.
    while let Some(&first) = toks.first() {
        let name = basename(first);
        let wraps = matches!(
            name,
            "sudo" | "time" | "nice" | "caffeinate" | "nohup" | "env"
        );
        if !wraps && !is_assignment(first) && !matches!(first, "do" | "then" | "else" | "elif") {
            break;
        }
        toks.remove(0);
        while wraps
            && toks
                .first()
                .is_some_and(|t| t.starts_with('-') || is_assignment(t))
        {
            let flag = toks.remove(0);
            let takes_value = match flag {
                "-u" => name == "env",
                "-n" => toks.first().is_some_and(|n| n.parse::<u32>().is_ok()),
                _ => false,
            };
            if takes_value && !toks.is_empty() {
                toks.remove(0);
            }
        }
    }
    toks
}

// The file a step's `>` / `>>` writes (its last path component).
pub(crate) fn task_redirect_file(text: &str) -> Option<String> {
    let shell = read_shell(text);
    let mut redirects = shell.commands.iter().flat_map(|c| &c.redirects);
    redirects
        .find(|r| r.writes_file() && r.target.text != "/dev/null")
        .map(|r| basename(&r.target.text).to_string())
}

// The file a curl step sends as its body (`--data @…/body.json`).
pub(crate) fn task_data_file(text: &str) -> Option<String> {
    let shell = read_shell(text);
    shell.commands.iter().find_map(|c| {
        c.args()
            .zip(c.args().skip(1).chain([""]))
            .find_map(|(arg, next)| {
                let body = match arg {
                    "-d" | "--data" | "--data-binary" | "--data-raw" => next,
                    _ => arg.strip_prefix("--data=")?,
                };
                Some(basename(body.strip_prefix('@')?).to_string())
            })
    })
}

/// The command line split into statements (`;`, `&&`, `||`, newline), each
/// into pipeline stages (`|`), each into words with quotes resolved.
/// Redirections and leading `VAR=value`s are dropped; the commands inside
/// `$(…)` come last.
pub(crate) fn shell_stages(cmd: &str) -> Vec<Vec<Vec<String>>> {
    let shell = read_shell(cmd);
    let mut stmts: Vec<Vec<Vec<String>>> = Vec::new();
    let (line, inner): (Vec<_>, Vec<_>) = shell
        .commands
        .iter()
        .filter(|c| !c.words.is_empty())
        .partition(|c| c.place == Place::Line);
    for c in line.into_iter().chain(inner) {
        let words = c.words.iter().map(|w| w.text.clone()).collect();
        match stmts.last_mut() {
            Some(stmt) if c.link == Link::Pipe => stmt.push(words),
            _ => stmts.push(vec![words]),
        }
    }
    stmts
}

/// The absolute folder a command moved to (`cd /abs/dir && ...`).
pub(crate) fn shell_dir(cmds: &[String], workdir: Option<String>) -> Option<String> {
    let mut dir = workdir;
    for cmd in cmds {
        for c in &read_shell(cmd).commands {
            if let ([cd, to], Place::Line, false) = (c.words.as_slice(), c.place, c.in_subshell) {
                if cd.text == "cd" && to.text.starts_with('/') {
                    dir = Some(to.text.clone());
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
    let mut out: Vec<String> = Vec::new();
    let mut push = |w: &str| {
        let w = w.trim_matches(',');
        if plausible_write_target(w) {
            let w = w.strip_prefix("./").unwrap_or(w).to_string();
            if !out.contains(&w) {
                out.push(w);
            }
        }
    };
    let shell = read_shell(cmd);
    for c in &shell.commands {
        let flag = |a: &str| a.starts_with('-');
        // `-i ''` (BSD sed) leaves an empty word.
        let files = || c.args().filter(|a| !flag(a) && !a.is_empty());
        match c.words.first().map_or("", |w| &w.text) {
            "tee" | "rm" => files().for_each(&mut push),
            "cp" | "mv" if files().count() >= 2 => files().last().into_iter().for_each(&mut push),
            "sed" if c.args().any(|a| a.starts_with("-i") || a == "--in-place") => {
                // The expression is the first word, unless `-e` (or `-f`)
                // carries it.
                let carried = |a: &str| matches!(a, "-e" | "-f");
                let mut expression = !c.args().any(carried);
                let mut previous = "";
                for a in c.args() {
                    let is_file = !flag(a) && !a.is_empty() && !carried(previous);
                    if is_file && !std::mem::take(&mut expression) {
                        push(a);
                    }
                    previous = a;
                }
            }
            _ => {}
        }
    }
    for redirect in shell.commands.iter().flat_map(|c| &c.redirects) {
        if redirect.writes_file() {
            push(&redirect.target.text);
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

/// `docs/$f` or `docs/${f}` with `f`'s value in place.
fn fill_variable(word: &str, name: &str, value: &str) -> String {
    let word = word.replace(&format!("${{{name}}}"), value);
    match word.split_once(&format!("${name}")) {
        // `$file` isn't `$f`.
        Some((before, after)) if !after.starts_with(|c: char| c.is_alphanumeric() || c == '_') => {
            format!("{before}{value}{after}")
        }
        _ => word,
    }
}

/// The files a shell command line reads with a reader such as `sed -n`, `cat`,
/// `head`, `tail` or `grep`: that command's own arguments and `<` file, with a
/// `for` loop's variable standing for each of its files. A command naming
/// several files is returned with all of them; the caller splits the bytes
/// evenly, which is approximate.
pub fn shell_named_files(cmd: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |w: &str| {
        let named = basename(w)
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && FILE_EXTENSIONS.contains(&ext));
        let plain =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '#');
        let w = w.strip_prefix("./").unwrap_or(w).to_string();
        if named && !w.starts_with('-') && w.chars().all(plain) && !out.contains(&w) {
            out.push(w);
        }
    };
    let shell = read_shell(cmd);
    for c in &shell.commands {
        let name = c.words.first().map_or("", |w| basename(&w.text));
        if !SHELL_READERS.contains(&name) {
            continue;
        }
        let inputs = c.redirects.iter().filter(|r| r.op == "<");
        for w in c.args().chain(inputs.map(|r| r.target.text.as_str())) {
            push(w);
            for (var, value) in shell.loop_values.iter().filter(|_| w.contains('$')) {
                push(&fill_variable(w, var, value));
            }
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

    // Where tree-sitter-bash misreads or can't read a line; a new version of
    // it is checked here.
    #[test]
    fn the_reader_covers_what_the_grammar_gets_wrong() {
        // Its heredoc ends at a body line that only begins with the tag.
        let cmd = "cat > a.md <<'E'\n    Extra rm b.md\nE\nls";
        assert_eq!(st_bash_command_words(cmd), "cat, ls");
        assert_eq!(shell_write_targets(cmd), ["a.md"]);
        assert_eq!(
            st_bash_markdown_heredoc(cmd).unwrap().1,
            "    Extra rm b.md"
        );
        // It splits a word at the second `$`, and gives a redirect the
        // arguments after it.
        assert_eq!(
            shell_stages("cp $a/$b.md 2>&1 c.md"),
            [[["cp", "$a/$b.md", "c.md"]]]
        );
        assert_eq!(st_bash_command_words("f=$a/$b.md; ls $f"), "ls");
        // It takes these two lines for one `head`.
        assert_eq!(
            task_split_steps("ls | head -5\necho x 2>&1"),
            ["ls | head -5", "echo x 2>&1"]
        );
        // `==;` is an error to it, and so is a quote left open.
        assert_eq!(
            task_split_steps("cat a.md; echo ==; ls | wc"),
            ["cat a.md", "echo ==", "ls | wc"]
        );
        assert_eq!(st_bash_command_words("cat <<E\nx\nE\ngrep 'x"), "cat, grep");
    }

    #[test]
    fn a_line_says_when_its_commands_are_a_guess() {
        assert_eq!(read_shell("echo x; ls").unread, None);
        assert_eq!(read_shell("echo ==; ls").unread, Some(Unread::Error));
        let deep = format!("{}ls", "ls && ".repeat(500));
        assert_eq!(read_shell(&deep).unread, Some(Unread::TooComplex));
    }

    #[test]
    fn windows_paths_keep_their_backslashes() {
        for cmd in [
            r"Get-Content C:\x\a.md > C:\x\b.md",
            // Not bash: read by the fallback.
            r"if (Test-Path C:\x) { Get-Content a.md > C:\x\b.md }",
        ] {
            assert_eq!(shell_write_targets(cmd), [r"C:\x\b.md"], "{cmd}");
        }
        assert_eq!(
            shell_write_targets("rm /c/Users/x/a.md"),
            ["/c/Users/x/a.md"]
        );
    }

    #[test]
    fn steps_and_reads_come_from_inside_loops() {
        let cmd = "for f in a.md b.md; do\n  sed -n 1,5p docs/$f | head\ndone; F=$(git log)";
        assert_eq!(shell_named_files(cmd), ["docs/a.md", "docs/b.md"]);
        assert_eq!(st_bash_command_words(cmd), "sed, head, git");
        assert_eq!(
            task_split_steps(cmd),
            ["sed -n 1,5p docs/$f | head", "F=$(git log)"]
        );
        assert_eq!(task_tokens("F=$(git log)"), ["git", "log"]);
        let moves = ["cd /a && ls; (cd /b && ls)".to_string()];
        assert_eq!(shell_dir(&moves, None).as_deref(), Some("/a"));
    }

    // On overflow this ends the test run, not just the test.
    #[test]
    fn deep_nesting_does_not_overflow_the_stack() {
        let shapes = [
            ("echo ", "$(", ")"),
            ("", "echo \"$(", ")\""),
            ("", "echo > $(", ")"),
            ("", "( ", " )"),
            ("", "{ ", "; }"),
            ("", "if true; then ", "; fi"),
            ("", "ls && ", ""),
            ("", "ls || ", ""),
            ("echo $((", "(", ")"),
        ];
        let read = move || {
            // Either side of the limit, and far past it.
            for levels in [60, 190, 5_000] {
                for (before, open, close) in shapes {
                    let (open, close) = (open.repeat(levels), close.repeat(levels));
                    let cmd = format!("{before}{open}ls{close}");
                    assert!(!read_shell(&cmd).commands.is_empty(), "{before}{open:.9}");
                }
            }
        };
        let small = std::thread::Builder::new().stack_size(2 << 20);
        small.spawn(read).unwrap().join().unwrap();
        // A long `&&` chain reads the same past the limit.
        let chain = vec!["cat a.md"; 1_000].join(" && ");
        assert_eq!(task_split_steps(&chain).len(), 1_000);
        assert_eq!(shell_named_files(&chain), ["a.md"]);
    }
}
