//! TeX log parsing.
//!
//! Engines run with `-file-line-error` and `max_print_line` raised (see
//! [`super::engine`]) so file names and messages are not wrapped at 79
//! columns. Errors carry their own `file:line:` prefix; warnings and box
//! messages are attributed to the file on top of the `(file ... )` nesting
//! stack that TeX prints while reading inputs.

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// One message extracted from a log. Locations are raw (as printed by TeX);
/// [`super::engine`] resolves them to project files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMessage {
    pub severity: Severity,
    pub message: String,
    /// File as printed by TeX (e.g. `./main.tex` or an absolute path).
    pub file: Option<String>,
    /// 1-based inclusive line range.
    pub lines: Option<(u32, u32)>,
    /// Extra context (the `l.N ...` source excerpt, package continuation lines).
    pub context: Vec<String>,
    pub kind: LogMessageKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogMessageKind {
    Error,
    UndefinedReference,
    UndefinedCitation,
    Warning,
    BadBox,
    /// `Missing character: There is no X in font F!`: the character is left
    /// out of the page (see [`missing_character`]).
    MissingCharacter,
}

/// The character and font of a [`LogMessageKind::MissingCharacter`] message:
/// `Missing character: There is no 日 (U+65E5) in font [lmroman10-regular]:+tlig;!`
/// (LuaTeX) or `... There is no ^^A in font cmr10!` (pdfTeX).
pub fn missing_character(message: &str) -> Option<(String, String)> {
    let rest = message.strip_prefix("Missing character: There is no ")?;
    let (character, font) = rest.rsplit_once(" in font ")?;
    let character = match character.rsplit_once(" (U+") {
        Some((c, code)) if code.ends_with(')') => c,
        _ => character,
    };
    let font = font.trim_end_matches('!');
    let font = font.split(':').next().unwrap_or(font).trim_matches(|c| c == '[' || c == ']' || c == '"');
    let font = font.rsplit(['/', '\\']).next().unwrap_or(font);
    Some((character.to_owned(), font.to_owned()))
}

/// Parse a complete log.
pub fn parse_log(log: &str) -> Vec<LogMessage> {
    let lines: Vec<&str> = log.lines().collect();
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut messages = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let current = stack.iter().rev().find_map(|f| f.clone());
        if let Some((file, line_no, text)) = split_file_line_error(line) {
            let context = error_context(&lines, i + 1);
            let line_no = context_line(&context).unwrap_or(line_no);
            messages.push(LogMessage {
                severity: Severity::Error,
                message: whole_error(text, &lines[i + 1..]),
                file: Some(file.to_owned()),
                lines: Some((line_no, line_no)),
                context,
                kind: LogMessageKind::Error,
            });
        } else if let Some(text) = line.strip_prefix("! ") {
            let context = error_context(&lines, i + 1);
            let line_no = context_line(&context);
            messages.push(LogMessage {
                severity: Severity::Error,
                message: whole_error(text, &lines[i + 1..]),
                file: if line_no.is_some() { current.clone() } else { None },
                lines: line_no.map(|l| (l, l)),
                context,
                kind: LogMessageKind::Error,
            });
        } else if let Some((package, rest)) = warning_start(line) {
            // Package warnings continue on lines prefixed with "(package)".
            let mut text = rest.trim().to_owned();
            let mut j = i + 1;
            let continuation = format!("({package})");
            while j < lines.len() && !package.is_empty() && lines[j].starts_with(&continuation) {
                text.push(' ');
                text.push_str(lines[j][continuation.len()..].trim());
                j += 1;
            }
            // LaTeX's own multi-line warnings continue until a blank line.
            if package.is_empty() {
                while j < lines.len() && !lines[j].trim().is_empty() && !text.contains("input line") {
                    text.push(' ');
                    text.push_str(lines[j].trim());
                    j += 1;
                }
            }
            let input_line = input_line_of(&text);
            let kind = if text.starts_with("Reference `") && text.contains("undefined") {
                LogMessageKind::UndefinedReference
            } else if (text.starts_with("Citation `") || text.starts_with("Citation '")) && text.contains("undefined") {
                LogMessageKind::UndefinedCitation
            } else {
                LogMessageKind::Warning
            };
            let message = if package.is_empty() { text } else { format!("{package}: {text}") };
            messages.push(LogMessage {
                severity: Severity::Warning,
                message,
                file: input_line.and(current.clone()),
                lines: input_line.map(|l| (l, l)),
                context: Vec::new(),
                kind,
            });
        } else if line.starts_with("Missing character: There is no ") {
            messages.push(LogMessage {
                severity: Severity::Warning,
                message: line.trim().to_owned(),
                file: None,
                lines: None,
                context: Vec::new(),
                kind: LogMessageKind::MissingCharacter,
            });
        } else if line.starts_with("Overfull \\") || line.starts_with("Underfull \\") {
            let lines_range = box_lines(line);
            messages.push(LogMessage {
                severity: Severity::Info,
                message: line.trim().to_owned(),
                file: lines_range.and(current.clone()),
                lines: lines_range,
                context: lines.get(i + 1).map(|l| vec![l.trim().to_owned()]).unwrap_or_default(),
                kind: LogMessageKind::BadBox,
            });
        }
        track_files(line, &mut stack);
        i += 1;
    }
    // How a run ends says nothing about why.
    let ends = |message: &str| message == "Emergency stop." || message.starts_with("==> Fatal error");
    if messages.iter().any(|m| m.severity == Severity::Error && !ends(&m.message)) {
        messages.retain(|m| m.severity != Severity::Error || !ends(&m.message));
    }
    messages
}

/// An error of a package goes on in lines that begin with its name in brackets.
/// Of a command that is not known, LaTeX only shows the text that ends with it.
fn whole_error(first: &str, after: &[&str]) -> String {
    let mut text = first.trim().to_owned();
    if text == "Undefined control sequence."
        && let Some(name) = after.first().and_then(|line| Some(line[line.rfind('\\')?..].trim_end()))
    {
        text = format!("Undefined control sequence {name}.");
    }
    let package = first.split_once(" Error:").and_then(|(head, _)| head.rsplit(' ').next());
    if let Some(package) = package.filter(|package| *package != "LaTeX") {
        let mark = format!("({package})");
        for more in after.iter().map_while(|line| line.strip_prefix(&mark)) {
            text.push(' ');
            text.push_str(more.trim());
        }
    }
    text
}

/// Whether the log asks for another engine pass.
pub fn rerun_requested(log: &str) -> bool {
    log.contains("Rerun to get")
        || log.contains("Label(s) may have changed")
        || log.contains("Please rerun LaTeX")
        || log.contains("Rerun LaTeX")
}

/// `file:line: message` as printed with `-file-line-error`.
fn split_file_line_error(line: &str) -> Option<(&str, u32, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' && i > 0 {
            let digits_end = bytes[i + 1..].iter().position(|b| !b.is_ascii_digit()).map(|p| i + 1 + p);
            if let Some(end) = digits_end
                && end > i + 1
                && bytes.get(end) == Some(&b':')
                && bytes.get(end + 1) == Some(&b' ')
            {
                let file = &line[..i];
                if looks_like_path(file) {
                    let number = line[i + 1..end].parse().ok()?;
                    return Some((file, number, &line[end + 2..]));
                }
            }
        }
        i += 1;
    }
    None
}

/// The file that the engine could not write, since its folder is missing.
pub fn unwritable(log: &str) -> Option<String> {
    let (_, rest) = log.split_once("I can't write on file `")?;
    Some(rest.split_once('\'')?.0.to_owned())
}

/// The files that were looked for in vain, under each name they could have.
pub fn missing_files(log: &str) -> Vec<String> {
    const USUAL: [&str; 5] = ["tex", "pdf", "png", "jpg", "jpeg"];
    let mut names: Vec<String> = Vec::new();
    for line in log.lines() {
        // `\input` and `\includegraphics`, and then `\include`.
        let input = || Some(line.split_once("File `")?.1.split_once("' not found")?.0);
        // `\input` without braces is TeX's own.
        let plain = || Some(line.split_once("I can't find file `")?.1.split_once('\'')?.0);
        let name = input().or_else(plain).or_else(|| line.strip_prefix("No file ")?.strip_suffix('.'));
        let Some(name) = name else { continue };
        names.push(name.to_owned());
        if !name.rsplit(['/', '\\']).next().unwrap_or(name).contains('.') {
            names.extend(USUAL.iter().map(|extension| format!("{name}.{extension}")));
        }
    }
    names.sort();
    names.dedup();
    names
}

/// The files that `\include` looked for in vain. LaTeX goes on without them.
pub fn missing_includes(log: &str) -> Vec<&str> {
    let names = log.lines().filter_map(|line| line.strip_prefix("No file ")?.strip_suffix('.'));
    let mut names: Vec<&str> = names.filter(|name| name.ends_with(".tex")).collect();
    names.dedup();
    names
}

/// Names with spaces are told from words by how they begin.
fn looks_like_path(text: &str) -> bool {
    let begins = text.starts_with("./") || text.starts_with("../") || text.starts_with('/');
    let is_whole = text.as_bytes().get(1..3).is_some_and(|start| start == b":/" || start == b":\\");
    begins || is_whole || (!text.contains(' ') && (text.contains('/') || text.contains('\\') || text.contains('.')))
}

fn error_context(lines: &[&str], from: usize) -> Vec<String> {
    let mut context = Vec::new();
    for line in lines.iter().skip(from).take(12) {
        if line.starts_with("l.") {
            context.push(line.trim_end().to_owned());
            break;
        }
    }
    context
}

fn context_line(context: &[String]) -> Option<u32> {
    context.iter().find_map(|l| {
        let rest = l.strip_prefix("l.")?;
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        rest[..end].parse().ok()
    })
}

/// `LaTeX Warning: ...`, `Package foo Warning: ...`, `Class foo Warning: ...`.
fn warning_start(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = line.strip_prefix("LaTeX Warning:") {
        return Some((String::new(), rest));
    }
    for prefix in ["Package ", "Class ", "LaTeX "] {
        if let Some(rest) = line.strip_prefix(prefix)
            && let Some(pos) = rest.find(" Warning:")
        {
            let name = &rest[..pos];
            if !name.contains(' ') {
                return Some((name.to_owned(), &rest[pos + " Warning:".len()..]));
            }
        }
    }
    None
}

fn input_line_of(text: &str) -> Option<u32> {
    let pos = text.find("input line ")?;
    let rest = &text[pos + "input line ".len()..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `... at lines 10--12` or `... detected at line 12`.
fn box_lines(line: &str) -> Option<(u32, u32)> {
    if let Some(pos) = line.find("at lines ") {
        let rest = &line[pos + "at lines ".len()..];
        let mut parts = rest.split("--");
        let a: u32 = parts.next()?.trim().parse().ok()?;
        let b_text = parts.next()?;
        let end = b_text.find(|c: char| !c.is_ascii_digit()).unwrap_or(b_text.len());
        let b: u32 = b_text[..end].parse().ok()?;
        return Some((a.min(b), a.max(b)));
    }
    if let Some(pos) = line.find("at line ") {
        let rest = &line[pos + "at line ".len()..];
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        let n: u32 = rest[..end].parse().ok()?;
        return Some((n, n));
    }
    None
}

/// Where a name that begins at `start` ends. LuaTeX puts one with spaces in quotes.
/// The others only print it, so it ends with the first thing like `.tex`.
fn name_end(chars: &[char], start: usize) -> usize {
    let is_stop = |c: char| matches!(c, ' ' | '(' | ')' | '[' | '{' | '<');
    if chars.get(start) == Some(&'"')
        && let Some(length) = chars[start + 1..].iter().position(|c| *c == '"')
    {
        return start + length + 2;
    }
    let plain = (start..chars.len()).find(|at| is_stop(chars[*at])).unwrap_or(chars.len());
    let begins: String = chars[start..plain].iter().collect();
    let mut depth = 0;
    for end in start..=chars.len() {
        let next = chars.get(end).copied();
        let name = &chars[start..end];
        if next.is_none_or(is_stop) && has_extension(name) {
            return if looks_like_path(&begins) { end } else { plain };
        }
        match next {
            Some('(') => depth += 1,
            Some(')') if depth == 0 => break,
            Some(')') => depth -= 1,
            _ => {}
        }
    }
    plain
}

fn has_extension(name: &[char]) -> bool {
    let Some(dot) = name.iter().rposition(|c| *c == '.') else { return false };
    let extension = &name[dot + 1..];
    extension.first().is_some_and(char::is_ascii_alphabetic)
        && extension.len() <= 6
        && extension.iter().all(char::is_ascii_alphanumeric)
}

/// Maintain the stack of open input files from `(path` / `)` in a log line.
fn track_files(line: &str, stack: &mut Vec<Option<String>>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '(' => {
                let start = i + 1;
                let mut end = name_end(&chars, start);
                let token: String = chars[start..end].iter().filter(|c| **c != '"').collect();
                if chars.get(start) == Some(&'"') {
                    end = end.max(start + 1);
                }
                let is_file = !token.is_empty()
                    && (token.starts_with("./")
                        || token.starts_with('/')
                        || token.starts_with("../")
                        || (token.len() > 2 && token.as_bytes()[1] == b':')
                        || token.ends_with(".tex")
                        || token.ends_with(".sty")
                        || token.ends_with(".cls")
                        || token.ends_with(".aux")
                        || token.ends_with(".bbl"));
                stack.push(is_file.then_some(token));
                i = end;
                continue;
            }
            ')' => {
                stack.pop();
            }
            _ => {}
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_of_a_package_is_read_to_its_end() {
        let log = "! Fatal Package fontspec Error: The fontspec package requires either XeTeX or\n(fontspec)                      LuaTeX.\n\nFor immediate help";
        let messages = parse_log(log);
        let whole = "Fatal Package fontspec Error: The fontspec package requires either XeTeX or LuaTeX.";
        assert_eq!(messages[0].message, whole);
    }

    #[test]
    fn an_unknown_command_is_named_where_it_stands() {
        // It is in what the citation expands to, and not in the line itself.
        let log = "main.tex:4: Undefined control sequence.\n<argument> \\gone \n               x\nl.4 See \\ref{one}\n";
        assert_eq!(parse_log(log)[0].message, "Undefined control sequence \\gone.");
    }

    #[test]
    fn what_is_missing_is_noticed_in_each_wording() {
        let log = "LaTeX Warning: Citation 'nosuch' on page 1 undefined on input line 5.\n\nNo file chapters/two.tex.\nNo file main.toc.\n";
        assert_eq!(parse_log(log)[0].kind, LogMessageKind::UndefinedCitation);
        assert_eq!(missing_includes(log), ["chapters/two.tex"]);
    }

    #[test]
    fn a_file_with_spaces_in_its_name_is_followed() {
        let warning = "\nLaTeX Warning: Citation `x' on page 1 undefined on input line 2.\n\n";
        for (printed, name) in [
            ("./chapters/01 Début/début.tex", "./chapters/01 Début/début.tex"),
            ("./v1.2 (last)/a b.tex", "./v1.2 (last)/a b.tex"),
            ("\"./chapters/01 Début (a)/début.tex\"", "./chapters/01 Début (a)/début.tex"),
            ("c:/My Papers/one.tex", "c:/My Papers/one.tex"),
        ] {
            let log = format!(
                "(./main.tex (./README) (see the manual v.2 for more)\n({printed}\n{warning}) [2 <./a b.png>] (./two.tex\n{warning}))\n{warning}"
            );
            let files: Vec<Option<String>> = parse_log(&log).into_iter().map(|message| message.file).collect();
            assert_eq!(files, [Some(name.into()), Some("./two.tex".into()), None], "{log}");
        }
    }

    /// Characters the font cannot show are reported.
    #[test]
    fn missing_characters_are_parsed() {
        let log = "Missing character: There is no 日 (U+65E5) in font [lmroman10-regular]:+tlig;!\nMissing character: There is no ^^A in font cmr10!\n";
        let messages = parse_log(log);
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().all(|m| m.kind == LogMessageKind::MissingCharacter && m.severity == Severity::Warning));
        assert_eq!(missing_character(&messages[0].message), Some(("日".into(), "lmroman10-regular".into())));
        assert_eq!(missing_character(&messages[1].message), Some(("^^A".into(), "cmr10".into())));
    }

    const SAMPLE: &str = r"This is pdfTeX, Version 3.141592653-2.6-1.40.29 (TeX Live 2026)
(./main.tex
LaTeX2e <2026-06-01>
(c:/texlive/texmf-dist/tex/latex/base/article.cls
Document Class: article 2025/01/22 v1.4n Standard LaTeX document class
(c:/texlive/texmf-dist/tex/latex/base/size10.clo
File: size10.clo 2025/01/22 v1.4n Standard LaTeX file (size option)
)
\c@part=\count276
) (./main.aux)
./main.tex:8: Undefined control sequence.
l.8 This line has an \undefinedmacro
                                    {} in it.
The control sequence at the end of the top line

LaTeX Warning: Reference `sec:nowhere' on page 1 undefined on input line 9.


Package natbib Warning: Citation `x' on page 1 undefined on input line 9.

(./sections/part.tex
./sections/part.tex:1: Undefined control sequence.
l.1 An included file with a second error: $x^2 \badmathcmd
                                                           + 1$.

Underfull \hbox (badness 10000) in paragraph at lines 3--5
[]\OT1/cmr/m/n/10 word
)
Overfull \hbox (135.8172pt too wide) detected at line 12
\OT1/cmr/m/n/10 averyveryverylongwordthatcannotpossiblyfit
 []

LaTeX Warning: There were undefined references.

LaTeX Warning: Label(s) may have changed. Rerun to get cross-references right.

 )
";

    #[test]
    fn the_end_of_a_run_is_no_error_beside_its_cause() {
        let end =
            "./main.tex:10: Emergency stop.\n./main.tex:10:  ==> Fatal error occurred, no output PDF file produced!\n";
        let told = |log: &str| parse_log(log).into_iter().map(|m| m.message).collect::<Vec<_>>();
        let missing = "./main.tex:10: LaTeX Error: File `chapters/open/proof.tex' not found.\n";
        assert_eq!(told(&format!("{missing}{end}")), ["LaTeX Error: File `chapters/open/proof.tex' not found."]);
        assert_eq!(told(end).len(), 2);
    }

    #[test]
    fn parses_errors_warnings_and_boxes_with_files() {
        let messages = parse_log(SAMPLE);
        let summary: Vec<_> =
            messages.iter().map(|m| (m.kind, m.file.as_deref(), m.lines, m.message.as_str())).collect();
        assert_eq!(
            summary,
            vec![
                (
                    LogMessageKind::Error,
                    Some("./main.tex"),
                    Some((8, 8)),
                    "Undefined control sequence \\undefinedmacro."
                ),
                (
                    LogMessageKind::UndefinedReference,
                    Some("./main.tex"),
                    Some((9, 9)),
                    "Reference `sec:nowhere' on page 1 undefined on input line 9."
                ),
                (
                    LogMessageKind::UndefinedCitation,
                    Some("./main.tex"),
                    Some((9, 9)),
                    "natbib: Citation `x' on page 1 undefined on input line 9."
                ),
                (
                    LogMessageKind::Error,
                    Some("./sections/part.tex"),
                    Some((1, 1)),
                    "Undefined control sequence \\badmathcmd."
                ),
                (
                    LogMessageKind::BadBox,
                    Some("./sections/part.tex"),
                    Some((3, 5)),
                    "Underfull \\hbox (badness 10000) in paragraph at lines 3--5"
                ),
                (
                    LogMessageKind::BadBox,
                    Some("./main.tex"),
                    Some((12, 12)),
                    "Overfull \\hbox (135.8172pt too wide) detected at line 12"
                ),
                (LogMessageKind::Warning, None, None, "There were undefined references."),
                (
                    LogMessageKind::Warning,
                    None,
                    None,
                    "Label(s) may have changed. Rerun to get cross-references right."
                ),
            ]
        );
        assert_eq!(messages[0].context[0], r"l.8 This line has an \undefinedmacro");
        assert!(rerun_requested(SAMPLE));
    }

    #[test]
    fn windows_paths_with_drive_letters_split_correctly() {
        assert_eq!(split_file_line_error("proj ch 1.tex:4: x"), None, "words with spaces are not a path");
        assert_eq!(split_file_line_error("c:/proj/ch 1.tex:4: x"), Some(("c:/proj/ch 1.tex", 4, "x")));
        assert_eq!(
            split_file_line_error("C:/Users/a/proj/main.tex:12: Missing $ inserted."),
            Some(("C:/Users/a/proj/main.tex", 12, "Missing $ inserted."))
        );
        assert_eq!(split_file_line_error("Package: amsmath 2026/05/19 v2.18d"), None);
    }
}
