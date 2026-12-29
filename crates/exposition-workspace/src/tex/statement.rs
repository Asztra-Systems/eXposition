//! What a passage of a paper belongs to that others can refer to: the theorem,
//! the equation or the section around it, by the label it has.
//!
//! Nothing here guesses. A label counts for a passage only if it is that of
//! something the passage is in, and where several are, all of them are given.

use std::ops::Range;

use super::syntax;
use crate::passage::{self, Environment};

/// Environments in which each row has a number of its own.
const ROWS: [&str; 5] = ["align", "gather", "alignat", "flalign", "eqnarray"];
const HEADINGS: [&str; 7] = ["part", "chapter", "section", "subsection", "subsubsection", "paragraph", "subparagraph"];

/// Environments that are nothing that can be referred to. What is in them belongs to
/// the section.
const LAYOUT: [&str; 6] = ["document", "appendices", "multicols", "multicols*", "landscape", "subappendices"];

/// The text with blanks for what is printed as it is. All places stay.
pub fn without_printed(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for range in syntax::verbatim(text) {
        bytes[range].iter_mut().filter(|byte| !matches!(byte, b'\n' | b'\r')).for_each(|byte| *byte = b' ');
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

/// The environments that LaTeX sees: none that is a comment or printed.
pub fn environments(text: &str) -> Vec<Environment> {
    passage::environments(&without_printed(text))
}

/// A text with everything in it that can be referred to.
pub struct Statements<'a> {
    text: &'a str,
    environments: Vec<Environment>,
    /// The keys, with the environment each is right in.
    labels: Vec<(Range<usize>, Option<usize>)>,
    headings: Vec<Range<usize>>,
}

impl<'a> Statements<'a> {
    pub fn of(text: &'a str) -> Self {
        let environments = environments(text);
        let labels = syntax::labels(text).into_iter().filter(|label| !text[label.clone()].trim().is_empty());
        let labels = labels.map(|label| (label.clone(), innermost(&environments, label.start))).collect();
        Self { text, environments, labels, headings: headings(text) }
    }

    /// The labels of what is around an offset: of the innermost thing that has
    /// one. More than one means that the source does not say which is meant.
    pub fn labels_at(&self, offset: usize) -> Vec<Range<usize>> {
        // What has headings in it is a stretch of the paper, however it is called.
        let has_headings =
            |index| self.headings.iter().any(|heading| innermost(&self.environments, heading.start) == Some(index));
        let mut around: Vec<usize> = (0..self.environments.len())
            .filter(|index| self.environments[*index].range.contains(&offset))
            .filter(|index| !LAYOUT.contains(&self.environments[*index].name.as_str()) && !has_headings(*index))
            .collect();
        around.reverse();
        for index in around {
            let part = self.part(index, offset);
            let own =
                self.labels.iter().filter(|(label, right_in)| *right_in == Some(index) && part.contains(&label.start));
            let own: Vec<_> = own.map(|(label, _)| label.clone()).collect();
            if !own.is_empty() {
                return own;
            }
        }
        self.heading_at(offset).into_iter().collect()
    }

    /// All of what has the label at `label`. A heading has too much to it to be
    /// one statement, so that is `None`.
    pub fn stated(&self, label: &Range<usize>) -> Option<Range<usize>> {
        let (_, right_in) = self.labels.iter().find(|(own, _)| own == label)?;
        let index = (*right_in)?;
        let is_layout = LAYOUT.contains(&self.environments[index].name.as_str());
        let has_heading =
            self.headings.iter().any(|heading| innermost(&self.environments, heading.start) == Some(index));
        (!is_layout && !has_heading).then(|| self.part(index, label.start))
    }

    /// The labels of the statement that an offset is in, or right behind the end of.
    pub fn stated_at(&self, offset: usize) -> Vec<Range<usize>> {
        let at = |place: usize| {
            let is_in =
                |label: &Range<usize>| self.stated(label).is_some_and(|all| all.start <= offset && offset <= all.end);
            self.labels_at(place).into_iter().filter(is_in).collect::<Vec<_>>()
        };
        let here = at(offset);
        let before = self.text[..offset].chars().next_back().filter(|letter| *letter != '\n');
        match before {
            Some(letter) if here.is_empty() => at(offset - letter.len_utf8()),
            _ => here,
        }
    }

    /// What of an environment an offset is in: the item of a list or the row of
    /// a display, where each can have a label, or else all of it.
    fn part(&self, index: usize, offset: usize) -> Range<usize> {
        let environment = &self.environments[index];
        let has_rows = ROWS.contains(&environment.name.trim_end_matches('*'));
        let mark = if has_rows { "\\\\" } else { "\\item" };
        let whole = environment.range.clone();
        let marks = self.text[whole.clone()].match_indices(mark).map(|(at, _)| whole.start + at).filter(|at| {
            // A line can also be broken inside of an argument.
            (!has_rows || !is_in_group(self.text, whole.start..*at))
                && innermost(&self.environments, *at) == Some(index)
                && !syntax::is_escaped(self.text, *at)
                && !syntax::is_comment(self.text, *at)
        });
        let mut part = whole.clone();
        for at in marks {
            if at <= offset {
                part.start = at;
            } else {
                part.end = at;
                break;
            }
        }
        part
    }

    /// The label of the heading that an offset is in: in its title, or right
    /// after it.
    fn heading_at(&self, offset: usize) -> Option<Range<usize>> {
        let text = self.text;
        let heading = self.headings.iter().find(|heading| heading.contains(&offset))?;
        let after = text[heading.end..].trim_start();
        let next = text.len() - after.len() + "\\label{".len();
        let is_its = |label: &Range<usize>| {
            heading.contains(&label.start) || after.starts_with("\\label{") && label.start == next
        };
        self.labels.iter().map(|(label, _)| label.clone()).find(is_its)
    }
}

fn innermost(environments: &[Environment], offset: usize) -> Option<usize> {
    environments.iter().rposition(|environment| environment.range.contains(&offset))
}

/// The headings of a text, each from its command to the end of its title.
fn headings(text: &str) -> Vec<Range<usize>> {
    let commands = text.match_indices('\\').filter_map(|(at, _)| {
        let rest = &text[at + 1..];
        let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        if !HEADINGS.contains(&&rest[..end]) || syntax::is_escaped(text, at) || syntax::is_comment(text, at) {
            return None;
        }
        let mut from = at + 1 + end;
        from += usize::from(text[from..].starts_with('*'));
        if text[from..].starts_with('[') {
            from += text[from..].find(']')? + 1;
        }
        Some(at..closing_brace(text, from)? + 1)
    });
    commands.collect()
}

/// Whether a group that begins in a part of a text is still open at its end.
fn is_in_group(text: &str, part: Range<usize>) -> bool {
    let braces =
        text[part.clone()].match_indices(['{', '}']).filter(|(at, _)| !syntax::is_escaped(text, part.start + at));
    braces.fold(0_i32, |depth, (_, brace)| if brace == "{" { depth + 1 } else { depth - 1 }) > 0
}

/// Where the group that begins at an offset ends, if one does.
fn closing_brace(text: &str, from: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate().skip(from) {
        match byte {
            b'{' if !syntax::is_escaped(text, at) => depth += 1,
            b'}' if !syntax::is_escaped(text, at) => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// A text without comments, with one space for any number of them.
pub fn plain(text: &str) -> String {
    let seen = without_printed(text);
    let mut plain = String::with_capacity(text.len());
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let mut marks = seen[at..at + line.len()].match_indices('%').map(|(mark, _)| mark);
        let end = marks.find(|mark| !syntax::is_escaped(&seen, at + mark)).unwrap_or(line.len());
        plain.push_str(&line[..end]);
        plain.push(' ');
        at += line.len();
    }
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where the label at `label` of an older text is in a newer one of which it is
/// not known what was changed. That is only certain if what it names is there
/// once, word for word.
pub fn carry(old: &str, label: &Range<usize>, new: &str) -> Option<Range<usize>> {
    let around = environments(old).into_iter().filter(|one| one.range.contains(&label.start) && one.name != "document");
    let whole = around.map(|environment| environment.range).next_back()?;
    let mut found = new.match_indices(&old[whole.clone()]);
    let (at, _) = found.next().filter(|_| found.next().is_none())?;
    let start = at + label.start - whole.start;
    let is_label = syntax::labels(new).contains(&(start..start + label.len()));
    is_label.then(|| start..start + label.len())
}

/// A proof, with the name it gives itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub range: Range<usize>,
    pub name: String,
    /// How it begins, on one line.
    pub beginning: String,
}

/// How many letters of a proof tell it from another.
const BEGINNING: usize = 90;

/// The proofs of a text. What they prove is not said here: that a proof comes
/// after a theorem does not make it the proof of it.
pub fn proofs(text: &str) -> Vec<Proof> {
    let found = environments(text).into_iter().filter(|environment| environment.name == "proof");
    found
        .map(|Environment { range, .. }| {
            let mut from = range.start + "\\begin{proof}".len();
            let mut name = "Proof".to_owned();
            if let Some(rest) = text[from..range.end].strip_prefix('[')
                && let Some(end) = rest.find(']')
            {
                name = rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
                from += end + 2;
            }
            let body = text[from..range.end].trim_end_matches("\\end{proof}");
            let words = body.lines().map(|line| line.split('%').next().unwrap_or_default());
            let words = words.flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
            let beginning = words.chars().take(BEGINNING).collect();
            Proof { range, name, beginning }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: &str = r"\section{A \emph{first} one}
\label{sec:a}
\begin{theorem}[Gauss]\label{thm:g}
Let $x$. Then
\begin{equation}\label{eq:g} x = 1 \end{equation}
and \begin{align} a &= b \label{eq:one}\\ c &= \begin{matrix}1\\2\end{matrix} \label{eq:two} \\ e &= f \end{align}
\begin{enumerate}\item\label{it:one} One. \item Two. \end{enumerate}
\end{theorem}
\begin{proof} Clear, by \eqref{eq:g}. \end{proof}
\begin{lemma}Bare.\end{lemma}
\begin{verbatim}
\begin{lemma}\label{no}printed\end{theorem}
\end{verbatim}
% \begin{lemma}\label{neither}gone\end{lemma}
\section*{Another}
\begin{figure}\label{f:a}\caption{Two}\label{f:b}\end{figure}
";

    fn at(words: &str) -> Vec<&'static str> {
        let offset = PAPER.find(words).unwrap();
        Statements::of(PAPER).labels_at(offset).into_iter().map(|label| &PAPER[label]).collect()
    }

    #[test]
    fn a_passage_belongs_to_the_innermost_thing_with_a_label() {
        assert_eq!(at("Let $x$"), ["thm:g"]);
        assert_eq!(at("[Gauss]"), ["thm:g"]);
        assert_eq!(at("x = 1"), ["eq:g"]);
        assert_eq!(at("a &= b"), ["eq:one"]);
        assert_eq!(at("1\\\\2"), ["eq:two"]);
        // A row and an item without a number of their own are in the theorem.
        assert_eq!(at("e &= f"), ["thm:g"]);
        assert_eq!(at("One. "), ["it:one"]);
        assert_eq!(at("Two. "), ["thm:g"]);
        assert_eq!(at("first"), ["sec:a"]);
    }

    #[test]
    fn what_has_no_label_gets_none_of_its_neighbours() {
        for words in ["Clear, by", "Bare.", "printed", "gone", "Another"] {
            assert_eq!(at(words), [""; 0], "{words}");
        }
        assert_eq!(at("caption"), ["f:a", "f:b"]);
    }

    #[test]
    fn a_wrapper_is_nothing_that_has_a_label() {
        let paper = r"\begin{appendices}\section{A}\label{app:a} One. \section{B} Two. \begin{lemma}Bare.\end{lemma}\end{appendices}
\begin{ourparts}\section{C}\label{c} Three. \begin{lemma}\label{l}Four.\end{lemma}\end{ourparts}
\begin{multicols}{2}\label{m} Five.\end{multicols}";
        let statements = Statements::of(paper);
        let at = |words: &str| -> Vec<&str> {
            statements.labels_at(paper.find(words).unwrap()).into_iter().map(|label| &paper[label]).collect()
        };
        for words in ["One.", "Two.", "Bare.", "Three.", "Five."] {
            assert_eq!(at(words), [""; 0], "{words}");
        }
        assert_eq!((at("{A}"), at("{C}"), at("Four.")), (vec!["app:a"], vec!["c"], vec!["l"]));
    }

    #[test]
    fn a_line_break_in_an_argument_ends_no_row() {
        let paper = r"\begin{theorem}\label{thm}\begin{align}\sum_{\substack{i\\j}} a &= b \label{one}\\ c &= \text{\} d}\\ e \label{two}\end{align}\end{theorem}";
        let statements = Statements::of(paper);
        let at = |words: &str| -> Vec<&str> {
            statements.labels_at(paper.find(words).unwrap()).into_iter().map(|label| &paper[label]).collect()
        };
        assert_eq!((at("sum"), at("j}"), at("b ")), (vec!["one"], vec!["one"], vec!["one"]));
        assert_eq!((at("c &"), at("e \\label")), (vec!["thm"], vec!["two"]));
    }

    #[test]
    fn a_label_is_carried_into_an_unknown_text_only_with_all_it_names() {
        let old = "\\begin{lemma}\\label{a}One.\\end{lemma}\n";
        let label = 20..21;
        assert_eq!(&old[label.clone()], "a");
        assert_eq!(carry(old, &label, &format!("New.\r\n{old}")), Some(26..27));
        assert_eq!(carry(old, &label, &old.replace("One", "Two")), None);
        assert_eq!(carry(old, &label, &old.repeat(2)), None);
        assert_eq!(carry(old, &label, &format!("% {old}")), None);
    }

    #[test]
    fn proofs_are_found_with_a_name_or_without() {
        let found = proofs(PAPER);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].name.as_str(), found[0].beginning.as_str()), ("Proof", "Clear, by \\eqref{eq:g}."));
        let named = proofs("\\begin{proof}[Proof of\n  Theorem 1]% Now\r\n  We do.\\end{proof}\\begin{proof}open");
        assert_eq!(
            (named.len(), named[0].name.as_str(), named[0].beginning.as_str()),
            (1, "Proof of Theorem 1", "We do.")
        );
    }
}
