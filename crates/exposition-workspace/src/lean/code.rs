//! The surface of a Lean file: what is code in it, where its commands begin and
//! what it declares.
//!
//! This reads the text as it is now, also while Lean is not running. It knows
//! enough to skip comments and strings, to follow namespaces and sections, and
//! to see where a declaration ends. What anything means is for Lean to say.

use std::ops::Range;

/// A text with spaces in the place of comments and of what is in strings, so
/// that every offset stays what it was. A string still begins and ends with a mark.
pub struct Masked {
    pub text: String,
    /// The strings, which say something although they are no code.
    strings: Vec<(Range<usize>, String)>,
}

impl Masked {
    pub fn of(text: &str) -> Self {
        let mut code = String::with_capacity(text.len());
        let mut strings = Vec::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let len = if rest.starts_with("--") {
                rest.find(['\r', '\n']).unwrap_or(rest.len())
            } else if rest.starts_with("/-") {
                comment(rest)
            } else if c == '"' {
                string(rest)
            } else if let Some(len) = raw_string(rest).filter(|_| !code.ends_with(is_name)) {
                len
            } else {
                // A quotation mark as a character is not the start of a string.
                let mark = ["'\"'", "'\\\"'"].into_iter().find(|mark| rest.starts_with(mark));
                let len = mark.map_or(c.len_utf8(), str::len);
                code.push_str(&rest[..len]);
                rest = &rest[len..];
                continue;
            };
            let (hidden, after) = rest.split_at(len);
            if !hidden.starts_with(['-', '/']) {
                strings.push((code.len()..code.len() + len, hidden.replace("\r\n", "\n")));
                // Whatever is cut off at its end does not lose it.
                let is_closed = len > 1 && hidden.ends_with(['"', '#']);
                let inside = &hidden[1..len - usize::from(is_closed)];
                code.push('"');
                code.extend(inside.chars().flat_map(blank));
                code.extend(is_closed.then_some('"'));
                rest = after;
                continue;
            }
            code.extend(hidden.chars().flat_map(blank));
            rest = after;
        }
        Self { text: code, strings }
    }

    /// Where the next command after `offset` begins, or the end of the text.
    pub fn next_command(&self, offset: usize) -> usize {
        let mut at = self.text[..offset].rfind('\n').map_or(0, |end| end + 1);
        for line in self.text[at..].split_inclusive('\n') {
            if at > offset && begins_command(&self.text[at..]) {
                return at;
            }
            at += line.len();
        }
        self.text.len()
    }
}

/// Spaces as long as a character. A line stays one.
fn blank(c: char) -> impl Iterator<Item = char> {
    let (kept, count) = if matches!(c, '\r' | '\n') { (c, 1) } else { (' ', c.len_utf8()) };
    std::iter::repeat_n(kept, count)
}

/// Whether a character can belong to a name.
fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '.' | '!' | '?' | '«' | '»') || ('₀'..='ₜ').contains(&c)
}

/// Whether a stretch of code is a word by itself.
pub fn is_word(code: &str, range: &Range<usize>) -> bool {
    !code[..range.start].ends_with(is_name) && !code[range.end..].starts_with(is_name)
}

const THEOREMS: &[&str] = &["theorem", "lemma"];
const DECLARATIONS: &[&str] =
    &["theorem", "lemma", "def", "abbrev", "instance", "opaque", "axiom", "structure", "inductive", "class"];
const MODIFIERS: &[&str] =
    &["private", "protected", "public", "noncomputable", "partial", "unsafe", "nonrec", "scoped", "local", "meta"];
/// Commands that change what is said after them, up to the end of their scope.
const CONTEXT: &[&str] = &["variable", "open", "universe", "include", "omit"];
const SCOPES: &[&str] = &["namespace", "section", "end", "mutual", "variable", "open"];

/// Whether the first line of a text begins a command. What belongs to the one before is
/// indented, or is one of a few words. Some indent what is in a namespace, and then the
/// first word tells.
fn begins_command(text: &str) -> bool {
    let line = text.split_inclusive('\n').next().unwrap_or_default();
    let mut words = Words(line).skip_while(|word| word.starts_with('@') || MODIFIERS.contains(word));
    if line.starts_with([' ', '\t']) {
        let Some(word) = words.next() else { return false };
        return match behind_in(line) {
            // Statements and proofs open a namespace for a part of them, too. What
            // all of it is for tells which it is.
            Some(at) if is_for_next(word) => {
                let mut rest = &text[at..];
                loop {
                    let next = Words(rest).find(|word| !word.starts_with('@'));
                    if !next.is_some_and(is_for_next) {
                        break next.is_some_and(|word| DECLARATIONS.contains(&word) || MODIFIERS.contains(&word));
                    }
                    let Some(at) = behind_in(rest.split("\n\n").next().unwrap_or_default()) else { break false };
                    rest = &rest[at..];
                }
            }
            _ => DECLARATIONS.contains(&word) || SCOPES.contains(&word),
        };
    }
    let word = Words(line).next().unwrap_or_default();
    line.starts_with(|c: char| c.is_alphabetic() || c == '@' || c == '#')
        && !matches!(word, "where" | "by" | "with" | "termination_by" | "decreasing_by")
}

/// Whether a command can be one for the next thing only, with `in`.
fn is_for_next(word: &str) -> bool {
    CONTEXT.contains(&word) || word == "set_option"
}

/// Where a line goes on behind the word `in`, which makes a command one for the next
/// thing only. In brackets it is part of a formula, as in `∀ᶠ x in l, p x`.
fn behind_in(line: &str) -> Option<usize> {
    let mut depth = 0_i32;
    let found = Words(line).find(|word| {
        depth += i32::from(word.starts_with(['(', '[', '{', '⟨', '⦃', '⟦']));
        depth -= i32::from(word.starts_with([')', ']', '}', '⟩', '⦄', '⟧']));
        depth == 0 && *word == "in"
    })?;
    Some(found.as_ptr() as usize - line.as_ptr() as usize + found.len())
}

/// The names, keywords and attributes of a line.
struct Words<'a>(&'a str);

impl<'a> Iterator for Words<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.0.trim_start();
        let end = if rest.starts_with("@[") {
            rest.find(']').map_or(rest.len(), |at| at + 1)
        } else {
            let part = |c: char| c.is_alphanumeric() || "_'.!?«»".contains(c);
            let len = rest.find(|c: char| !part(c)).unwrap_or(rest.len());
            // Anything else counts as a word of one character.
            len.max(rest.chars().next()?.len_utf8())
        };
        let (word, rest) = rest.split_at(end);
        self.0 = rest;
        Some(word)
    }
}

/// Something with a name that a file declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// With the namespaces around it.
    pub name: String,
    /// All of it, from its attributes to the end of its proof.
    pub range: Range<usize>,
    /// What it says, from the word before its name to where its proof begins.
    /// `None` when it cannot be told where that is. What is no theorem has no
    /// proof, so all of it counts.
    pub statement: Option<Range<usize>>,
    /// The commands before it that say what its words mean: variables, and the
    /// namespaces that are open.
    pub context: Vec<Range<usize>>,
}

/// A namespace, a section or something else that `end` closes.
struct Scope<'a> {
    namespace: Option<&'a str>,
    /// How many commands of the context there were before it.
    context: usize,
}

/// The parts of a name between its dots. A dot in guillemets is none.
fn parts(name: &str) -> impl Iterator<Item = &str> {
    let mut is_quoted = false;
    name.split(move |c| {
        is_quoted = (is_quoted || c == '«') && c != '»';
        c == '.' && !is_quoted
    })
    .filter(|part| !part.is_empty())
}

/// What a file declares, from its beginning to its end.
pub fn declarations(code: &Masked) -> Vec<Declared> {
    let code = code.text.as_str();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut context: Vec<Range<usize>> = Vec::new();
    let mut found: Vec<Declared> = Vec::new();
    // What was begun, and whether that was a declaration.
    let mut open: Option<bool> = None;
    // What holds for the next declaration only.
    let mut once: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let (mut line, mut start) = (line, at);
        at += line.len();
        if !begins_command(&code[start..]) {
            continue;
        }
        let closed = open.take();
        end_at(code, start, closed, &mut found, &mut context);
        if closed == Some(false) {
            match context.pop_if(|last| Words(&code[last.clone()]).last() == Some("in")) {
                Some(last) => once.push(last),
                None => once.clear(),
            }
        }
        // What it is for can stand in the same line.
        while let Some(end) = behind_in(line).filter(|end| !line[*end..].trim().is_empty())
            && Words(line).next().is_some_and(is_for_next)
        {
            once.push(start + (line.len() - line.trim_start().len())..start + end);
            (line, start) = (&line[end..], start + end);
        }
        start += line.len() - line.trim_start_matches([' ', '\t']).len();
        let mut words = Words(line).skip_while(|word| word.starts_with('@') || MODIFIERS.contains(word));
        let mut own = || words.next().filter(|word| word.starts_with(|c: char| is_name(c) && c != '.'));
        match Words(line).find(|word| !word.starts_with('@') && !MODIFIERS.contains(word)) {
            Some("namespace") => {
                once.clear();
                own();
                let parts = parts(own().unwrap_or_default());
                scopes.extend(parts.map(|part| Scope { namespace: Some(part), context: context.len() }));
            }
            Some("section" | "mutual") => {
                once.clear();
                own();
                // A name with dots makes as many as it has parts, here too.
                let count = own().map_or(1, |name| parts(name).count()).max(1);
                scopes.extend((0..count).map(|_| Scope { namespace: None, context: context.len() }));
            }
            Some("end") => {
                once.clear();
                own();
                let count = own().map_or(1, |name| parts(name).count()).max(1);
                for _ in 0..count {
                    if let Some(closed) = scopes.pop() {
                        context.truncate(closed.context);
                    }
                }
            }
            Some(word) if CONTEXT.contains(&word) => {
                context.push(start..start);
                open = Some(false);
            }
            Some(word) if DECLARATIONS.contains(&word) => {
                own();
                let Some(own) = own().map(|own| own.trim_end_matches('.')).filter(|own| !own.is_empty()) else {
                    once.clear();
                    continue;
                };
                let name = match own.strip_prefix("_root_.") {
                    Some(own) => own.to_owned(),
                    None => {
                        let around = scopes.iter().filter_map(|scope| scope.namespace);
                        around.chain([own]).collect::<Vec<_>>().join(".")
                    }
                };
                let context = context.iter().cloned().chain(once.drain(..)).collect();
                found.push(Declared { name, range: start..start, statement: None, context });
                open = Some(true);
            }
            // It was for this one, unless that is for the next, too. An attribute in a
            // line of its own belongs to what comes next.
            Some(_) if behind_in(line).is_none() => once.clear(),
            _ => {}
        }
    }
    end_at(code, code.len(), open, &mut found, &mut context);
    found
}

/// Something new begins at `end`, so what was open is over.
fn end_at(code: &str, end: usize, open: Option<bool>, found: &mut [Declared], context: &mut [Range<usize>]) {
    let whole = |start: usize| start..start + code[start..end].trim_end().len();
    match open {
        Some(true) => {
            if let Some(last) = found.last_mut() {
                last.range = whole(last.range.start);
                last.statement = statement(code, &last.range);
            }
        }
        Some(false) => {
            if let Some(last) = context.last_mut() {
                *last = whole(last.start);
            }
        }
        None => {}
    }
}

/// Where the name of a declaration is, or its first word if it has none there.
pub fn name_of(code: &Masked, found: &Declared) -> Range<usize> {
    let text = &code.text[found.range.clone()];
    let mut words = Words(text).skip_while(|word| !DECLARATIONS.contains(word));
    let (keyword, name) = (words.next(), words.next());
    let Some(word) = name.or(keyword) else { return found.range.start..found.range.start };
    let start = found.range.start + (word.as_ptr() as usize - text.as_ptr() as usize);
    start..start + word.len()
}

/// What a declaration says, without its attributes, comments and proof.
fn statement(code: &str, declaration: &Range<usize>) -> Option<Range<usize>> {
    let text = &code[declaration.clone()];
    let is_keyword = |word: &&str| DECLARATIONS.contains(word);
    let keyword = Words(text).find(is_keyword)?;
    let start = keyword.as_ptr() as usize - text.as_ptr() as usize;
    if !THEOREMS.contains(&keyword) {
        return Some(declaration.start + start..declaration.end);
    }
    let end = start + proof_begins(&text[start..])?;
    Some(declaration.start + start..declaration.start + start + text[start..end].trim_end().len())
}

/// Where the proof of a theorem begins, if that is certain. Brackets can have a
/// `:=` of their own, and so can a `let` in the statement.
fn proof_begins(text: &str) -> Option<usize> {
    let mut open = Vec::new();
    // Where a line began with a bar, as the cases of a proof do.
    let mut bar = None;
    let mut line_is_empty = false;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let next = at + c.len_utf8();
        match c {
            '(' | '[' | '{' | '⟨' | '⦃' | '⟦' | '⌊' | '⌈' => open.push(c),
            ')' | ']' | '}' | '⟩' | '⦄' | '⟧' | '⌋' | '⌉' => {
                const PAIRS: &str = "()[]{}⟨⟩⦃⦄⟦⟧⌊⌋⌈⌉";
                let opener = open.pop()?;
                let expected = PAIRS.chars().skip_while(|pair| *pair != opener).nth(1);
                // `⌊x⌉` rounds, and is closed by the other one.
                if expected != Some(c) && !(opener == '⌊' && c == '⌉') {
                    return None;
                }
            }
            '|' if open.is_empty() && line_is_empty => bar = bar.or(Some(at)),
            ':' if open.is_empty() && text[next..].starts_with('=') => return bar.is_none().then_some(at),
            c if is_name(c) => {
                let len = text[at..].find(|c| !is_name(c)).unwrap_or(text.len() - at);
                let word = &text[at..at + len];
                if open.is_empty() && matches!(word, "let" | "have" | "show" | "suffices" | "where" | "letI" | "haveI")
                {
                    return None;
                }
                at += len;
                line_is_empty = false;
                continue;
            }
            _ => {}
        }
        line_is_empty = c == '\n' || (line_is_empty && c.is_whitespace());
        at = next;
    }
    bar.filter(|bar| open.is_empty() && text[*bar..].contains("=>"))
}

/// A text without what makes no difference: comments, and how it is spaced. What is in
/// strings does make one, and so do the spaces there.
pub fn plain(code: &Masked, range: &Range<usize>) -> String {
    let mut plain = String::new();
    let mut is_apart = false;
    let mut add = |part: &str, is_code: bool| {
        for c in part.chars() {
            if is_code && c.is_whitespace() {
                is_apart = true;
                continue;
            }
            if std::mem::take(&mut is_apart) && !plain.is_empty() {
                plain.push(' ');
            }
            plain.push(c);
        }
    };
    let mut at = range.start;
    let first = code.strings.partition_point(|(string, _)| string.start < range.start);
    for (string, content) in code.strings[first..].iter().take_while(|(string, _)| string.start < range.end) {
        add(&code.text[at..string.start], true);
        add(content, false);
        at = string.end.min(range.end);
    }
    add(&code.text[at..range.end], true);
    plain
}

/// The length of a block comment, with those inside it.
fn comment(text: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with("/-") {
            (depth, at) = (depth + 1, at + 2);
        } else if text[at..].starts_with("-/") {
            (depth, at) = (depth - 1, at + 2);
            if depth == 0 {
                return at;
            }
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    text.len()
}

fn string(text: &str) -> usize {
    let mut escaped = false;
    let end = text.char_indices().skip(1).find(|(_, c)| {
        let ends = *c == '"' && !escaped;
        escaped = *c == '\\' && !escaped;
        ends
    });
    end.map_or(text.len(), |(at, _)| at + 1)
}

/// The length of a string without escapes, such as `r#"a"#`, if one begins here.
fn raw_string(text: &str) -> Option<usize> {
    let marks = text.strip_prefix('r')?;
    let count = marks.len() - marks.trim_start_matches('#').len();
    let content = marks[count..].strip_prefix('"')?;
    let end = format!("\"{}", "#".repeat(count));
    let start = text.len() - content.len();
    Some(content.find(&end).map_or(text.len(), |at| start + at + end.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(text: &str) -> Vec<(String, Option<String>)> {
        let code = Masked::of(text);
        let read = |found: Declared| (found.name, found.statement.map(|range| plain(&code, &range)));
        declarations(&code).into_iter().map(read).collect()
    }

    fn says(text: &str) -> Option<String> {
        declared(text).remove(0).1
    }

    #[test]
    fn names_have_the_namespaces_around_them() {
        let text = "namespace A.B
theorem one : p := h
section Of.Names
  @[simp] private theorem two : p := h
end Of.Names
theorem _root_.three : p := h
end B
theorem four.{u} : p := h
namespace «a.b»
def five := 1
end «a.b»
end A
noncomputable section
theorem six : p := h
end
mutual
def seven := 1
end
instance : Inhabited p := h
theorem eight : p := h
";
        let names: Vec<_> = declared(text).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["A.B.one", "A.B.two", "three", "A.four", "A.«a.b».five", "six", "seven", "eight"]);
    }

    #[test]
    fn a_statement_ends_where_the_proof_begins() {
        let said = "theorem t (n : Nat := 0) (h : 0 < n) : n = n ∧ {x | x = 1} = s";
        for proof in [" := by\n  simp", " :=\n  ⟨rfl, h⟩", "\n  | 0 => rfl\n  | n + 1 => h"] {
            assert_eq!(says(&format!("@[simp] {said}{proof}\n")).as_deref(), Some(said), "{proof}");
        }
        // Comments and spaces say nothing.
        assert_eq!(says("lemma t /- := -/ :\n    p -- := by\n  := h\n").as_deref(), Some("lemma t : p"));
        assert_eq!(says("theorem t : |x| ≤ ⌊y⌉ := h").as_deref(), Some("theorem t : |x| ≤ ⌊y⌉"));
        // All of a definition is what it says.
        assert_eq!(says("def shift (n : Nat) := n + 1\n\n#eval 1").as_deref(), Some("def shift (n : Nat) := n + 1"));
    }

    #[test]
    fn a_statement_that_cannot_be_told_from_its_proof_is_not_guessed() {
        for text in [
            "theorem t : let x := 1; x = 1 := rfl",
            "theorem t (h : p : p := h",
            "theorem t : p",
            "theorem t : f x\n  | y := h",
            "theorem t : p where\n  a := 1",
        ] {
            assert_eq!(says(text), None, "{text}");
        }
    }

    #[test]
    fn the_variables_that_hold_belong_to_it() {
        let text = "variable (p : Prop)\nsection\nvariable {q : Prop}\n  (h : q)\ntheorem one : p := h\nend\ntheorem two : p := h\n";
        let code = Masked::of(text);
        let held = |found: &Declared| found.context.iter().map(|range| plain(&code, range)).collect::<Vec<_>>();
        let found = declarations(&code);
        assert_eq!(held(&found[0]), ["variable (p : Prop)", "variable {q : Prop} (h : q)"]);
        assert_eq!(held(&found[1]), ["variable (p : Prop)"]);
    }

    #[test]
    fn what_is_opened_for_a_part_of_it_ends_no_declaration() {
        // For a part of a proof, and for a part of a statement.
        let text = "theorem a : p := by\n  open Classical in\n  exact h\n\ntheorem b :\n    open Nat in f x = 1 := h\n";
        let code = Masked::of(text);
        let found = declarations(&code);
        assert_eq!(plain(&code, &found[0].range), "theorem a : p := by open Classical in exact h");
        assert_eq!(says(&text[text.find("theorem b").unwrap()..]).as_deref(), Some("theorem b : open Nat in f x = 1"));
        assert!(found[1].context.is_empty());
        // Several of them, one after the other.
        for inner in ["open B in", "set_option linter.all false in", "open B in\n    open C in"] {
            let part = format!("theorem b :\n    open A in\n    {inner} f x = 1 := h\n");
            let code = Masked::of(&part);
            let found = declarations(&code);
            assert!(plain(&code, found[0].statement.as_ref().unwrap()).ends_with("f x = 1"), "{inner}");
            assert!(found[0].context.is_empty(), "{inner}");
            let whole =
                format!("namespace N\n  theorem a : p := h\n\n  open A in\n  {inner}\n  theorem t : p := h\nend N\n");
            let code = Masked::of(&whole);
            let found = declarations(&code);
            assert_eq!((found.len(), plain(&code, &found[0].range).as_str()), (2, "theorem a : p := h"), "{inner}");
            assert_eq!(plain(&code, &found[1].context[0]), "open A in", "{inner}");
        }
        // For the next declaration only, whether that is in the same line or not.
        let text = "namespace N\n  open Nat in\n  theorem one : p := h\n  theorem two : p := h\nend N
open Nat in theorem three : p := h
variable (n : Nat)
  (m : Nat) in
@[simp] theorem four : p := h
set_option maxHeartbeats 400000 in
theorem five : p := h\n";
        let code = Masked::of(text);
        let held = |found: &Declared| found.context.iter().map(|range| plain(&code, range)).collect::<Vec<_>>();
        let all: Vec<_> = declarations(&code).iter().map(|one| (one.name.clone(), held(one).join("; "))).collect();
        let is = |name: &str, held: &str| (name.to_owned(), held.to_owned());
        assert_eq!(
            all,
            [
                is("N.one", "open Nat in"),
                is("N.two", ""),
                is("three", "open Nat in"),
                is("four", "variable (n : Nat) (m : Nat) in"),
                is("five", ""),
            ]
        );
    }

    #[test]
    fn a_formula_with_in_is_no_command_for_the_next() {
        let text = "variable (h : ∀ᶠ x in atTop, f x = 0)\nnamespace N\n  variable (k : ∫ x in a..b, f x = 0)\n  theorem one : p := h\nend N
theorem two : p := h\n";
        let held = |text: &str| {
            let code = Masked::of(text);
            let plain = |found: Declared| found.context.iter().map(|range| plain(&code, range)).collect::<Vec<_>>();
            declarations(&code).into_iter().map(plain).collect::<Vec<_>>()
        };
        let (h, k) = ("variable (h : ∀ᶠ x in atTop, f x = 0)", "variable (k : ∫ x in a..b, f x = 0)");
        assert_eq!(held(text), [vec![h, k], vec![h]]);
        // What is for something without a name is not for the one after it.
        for between in ["example : p := h", "#check p", "instance : Inhabited p := h", "variable (n : Nat)", "end"] {
            let text = format!("section\nopen Foo in\n{between}\ntheorem t : p := h\n");
            assert!(!held(&text).last().unwrap().iter().any(|held| held.contains("Foo")), "{between}");
        }
        for between in ["@[simp]", "set_option linter.all false in", "open Bar in", "/-- What it says. -/"] {
            let text = format!("open Foo in\n{between}\ntheorem t : p := h\n");
            assert_eq!(held(&text)[0][0], "open Foo in", "{between}");
        }
    }

    #[test]
    fn what_a_string_says_counts() {
        let of = |text: &str| says(text).unwrap();
        let said = of("theorem t : parse \"1 +  2\" /- why -/ =   some 3 := rfl");
        assert_eq!(said, "theorem t : parse \"1 +  2\" = some 3");
        for other in ["\"1 +  3\"", "\"1 + 2\"", "\"-- 1\"", "r\"1 +  2\"", "\"1 +  2 \""] {
            assert_ne!(of(&format!("theorem t : parse {other} = some 3 := rfl")), said, "{other}");
        }
        // Also when nothing comes behind it.
        let ends = |text: &str| of(&format!("{text}\n\n#eval 1"));
        assert_eq!(ends("theorem t : greet = \"hello\" := rfl"), "theorem t : greet = \"hello\"");
        assert_eq!(ends("def name := r#\"a \"# -- why"), "def name := r#\"a \"#");
        assert_eq!(ends("def name := \"a -- not closed"), "def name := \"a -- not closed\n\n#eval 1");
        assert_eq!(of("theorem t : a \"x\r\ny\" = b := rfl"), of("theorem t : a \"x\ny\" = b := rfl"));
    }

    #[test]
    fn strings_and_comments_are_no_code() {
        for (text, code) in [
            ("a \"b \\\" c\" d", "a \"      \" d"),
            ("a r#\"b \" c\"# d", "a \"        \" d"),
            ("bar\"b\" d", "bar\" \" d"),
            ("a \"b\n 𝔽", "a \" \n     "),
            ("'\"' a '\\\"' b", "'\"' a '\\\"' b"),
            ("a /- b /- c -/ d -/ e -- f", "a                   e     "),
        ] {
            assert_eq!(Masked::of(text).text, code, "{text}");
        }
        assert_eq!(Masked::of("𝔽 -- 𝔽\r\nx").text.len(), "𝔽 -- 𝔽\r\nx".len());
    }
}
