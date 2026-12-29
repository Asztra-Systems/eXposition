//! From the pages to what the paper says about itself: which statement a link or
//! a passage belongs to, and where that is referred to.
//!
//! A number on a page or the place of a link is not a name. It leads to text that
//! came from a source, and that is in something with a label. The label is looked
//! up in the source as it is now, and [`crate::names`] is asked about it there,
//! whether the file is open or not.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::files;
use exposition_workspace::language::session::{Place, Query, Reply};
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::markup::{self, Labelled};
use exposition_workspace::project::Kind;
use exposition_workspace::tex::{Build, PagePoint, PageSpan, Source, SourceSpan};
use floem::kurbo::Point;
use floem::prelude::*;

use crate::menu::Menu;
use crate::places::Hit;
use crate::reader::{Document, Pointed, is_same};
use crate::session::Session;
use crate::shell::Shell;
use crate::sources::CHANGED;

/// An answer that takes longer is worth a word.
const PATIENCE: Duration = Duration::from_millis(500);
/// How far below its place the text of a link may begin, in lines. A heading
/// can consist of nothing but its number.
const BELOW: usize = 2;

const NO_LABEL: &str = "There is no label here whose references could be listed.";
pub const OLDER: &str = "These pages are older than the source. Try again once the paper compiles.";

/// A label in a source as it is now.
#[derive(Clone, Debug)]
pub struct Label {
    pub file: PathBuf,
    pub text: String,
    /// Its key.
    pub range: Range<usize>,
}

impl Label {
    pub fn key(&self) -> &str {
        self.text[self.range.clone()].trim()
    }

    fn span(&self) -> Span {
        let lines = Lines::of(&self.text);
        Span { start: lines.position(self.range.start), end: lines.position(self.range.end) }
    }
}

/// The sources of what is pointed at. Of a link that is the line it leads to, or
/// what comes right below that if the line is a number and nothing else.
pub fn sources_of(document: &Document, build: &Build, pointed: &Pointed) -> Vec<SourceSpan> {
    match pointed {
        Pointed::Link { target, .. } => {
            let Some(line) = document.line_at(target) else { return Vec::new() };
            let found = build.sources_of(&line);
            if !found.is_empty() {
                return found;
            }
            let page = target.page;
            let rows =
                document.span_rects(&PageSpan { end: PagePoint { page, slot: usize::MAX }, start: line.end }, page);
            let Some(last) = rows.iter().take(BELOW).map(|row| row.y1).reduce(f64::max) else { return Vec::new() };
            let glyphs = build.pages[page].glyphs();
            let end = (line.end.slot..glyphs.len()).take_while(|slot| glyphs[*slot].bbox.center().1 < last).last();
            let Some(end) = end else { return Vec::new() };
            // Only the first of it: further on something else may begin.
            build
                .sources_of(&PageSpan { start: line.end, end: PagePoint { page, slot: end + 1 } })
                .into_iter()
                .take(1)
                .collect()
        }
        Pointed::Text { page, x, y } => {
            build.pages.get(*page).and_then(|view| view.source_at(*x, *y)).into_iter().collect()
        }
        Pointed::Passage(span) => build.sources_of(span),
        // Only papers by others are marked.
        Pointed::Mark(_) => Vec::new(),
    }
}

/// The labels of what is pointed at, in the texts that the pages were made of.
pub fn labels_of(build: &Build, found: &[SourceSpan]) -> Vec<SourceSpan> {
    let mut labels: Vec<SourceSpan> = Vec::new();
    let mut files: Vec<usize> = found.iter().map(|one| one.file).collect();
    files.sort_unstable();
    files.dedup();
    for file in files {
        let source = &build.sources[file];
        let statements = Labelled::of(Kind::of(&source.path), &source.text);
        let mut seen: Option<usize> = None;
        // A selection can be pages long. What it is in shows in fewer places.
        let step = found.len() / 200 + 1;
        for offset in found.iter().step_by(step).filter(|one| one.file == file).map(|one| one.range.start) {
            if seen.replace(offset) == Some(offset) {
                continue;
            }
            for range in statements.labels_at(offset) {
                let label = SourceSpan { file, range };
                if !labels.contains(&label) {
                    labels.push(label);
                }
            }
        }
    }
    labels
}

impl Shell {
    /// Look for what refers to the thing that is pointed at on the pages.
    pub fn find_references_from(self: &Rc<Self>, session: &Rc<Session>, document: &Document, pointed: &Pointed) {
        session.viewer.reader.leave_full();
        let Some(build) = document.build() else { return };
        if build.detached {
            return session.tell(OLDER);
        }
        if matches!(pointed, Pointed::Link { target, .. } if target.y.is_none()) {
            return session.tell("This link leads to a page and names no place on it.");
        }
        let found = sources_of(document, build, pointed);
        if found.is_empty() {
            return session.tell("This text is generated. It has no source to look up.");
        }
        let labels = labels_of(build, &found);
        let now: Result<Vec<Label>, String> =
            labels.into_iter().map(|label| self.label_now(&build.sources[label.file], label.range)).collect();
        let now = match now {
            Ok(now) => now,
            Err(reason) => return session.tell(reason),
        };
        match now.as_slice() {
            [] => session.tell(NO_LABEL),
            [label] => self.look_up(session, label.clone()),
            _ => self.ask_which(session, now),
        }
    }

    /// The label at a place of a typeset text as it is now, open or not. The
    /// place is followed through the edits. In a file that something else wrote,
    /// all of what has the label has to be there as it was.
    pub fn label_now(&self, typeset: &Source, range: Range<usize>) -> Result<Label, String> {
        let kind = Kind::of(&typeset.path);
        let again = |text: &str| markup::carry(kind, &typeset.text, &range, text);
        let (file, text, now) = match self.sources.find(&typeset.path) {
            Some(source) => {
                let (file, text) = (&source.file, source.file.text());
                let followed = file.revision_of(typeset.hash);
                let followed = followed.and_then(|revision| file.log().translate(range.clone(), revision).ok());
                let now = followed.or_else(|| again(&text));
                (file.path(), text, now)
            }
            None => {
                let loaded = files::load(&typeset.path).map_err(|error| error.to_string())?;
                let now = if loaded.hash == typeset.hash { Some(range.clone()) } else { again(&loaded.text) };
                (typeset.path.clone(), loaded.text, now)
            }
        };
        let now = now.filter(|now| text.get(now.clone()) == Some(&typeset.text[range.clone()]));
        now.map(|range| Label { file, text, range }).ok_or_else(|| CHANGED.into())
    }

    /// The label that a hit names, if it is still there.
    pub fn label_of(&self, hit: &Hit) -> Option<Label> {
        let file = hit.place.file.clone();
        let text = self.sources.text_of(&file).or_else(|| Some(files::load(&file).ok()?.text))?;
        let range = Lines::of(&text).range(hit.label?);
        (text.get(range.clone())?.trim() == hit.note).then_some(Label { file, text, range })
    }

    /// Several things may be meant. Say which there are.
    fn ask_which(self: &Rc<Self>, session: &Rc<Session>, labels: Vec<Label>) {
        let hits = labels.iter().map(|label| {
            let place = Place { file: label.file.clone(), span: label.span() };
            Hit::new(place, &label.text, label.range.clone(), self.sources.name(&label.file), label.key())
        });
        let hits = Rc::new(hits.collect::<Vec<_>>());
        let session = session.clone();
        self.show_choices("Which of these is meant?".into(), hits, move |shell, at| {
            shell.look_up(&session, labels[at].clone());
        });
    }

    /// Ask where a label is used, and list that.
    pub fn look_up(self: &Rc<Self>, session: &Rc<Session>, label: Label) {
        let turn = self.asking.get() + 1;
        self.asking.set(turn);
        let attention = session.viewer.reader.attention();
        let is_waited_for = {
            let session = session.clone();
            move |shell: &Rc<Self>| {
                shell.asking.get() == turn
                    && shell.over.with_untracked(Option::is_none)
                    && session.viewer.reader.attention() == attention
                    && shell.session.with_untracked(|now| now.as_ref().is_some_and(|now| Rc::ptr_eq(now, &session)))
            }
        };
        let is_waited_for = Rc::new(is_waited_for);
        let is_answered = Rc::new(std::cell::Cell::new(false));
        let (shell, waited, answered, asked) =
            (self.clone(), is_waited_for.clone(), is_answered.clone(), session.clone());
        Timer::after(PATIENCE, move || {
            if !answered.get() && waited(&shell) {
                asked.tell("Looking for what refers to it…");
            }
        });
        let (shell, session) = (self.clone(), session.clone());
        let (file, text, start) = (label.file.clone(), label.text.clone(), label.range.start);
        let names = self.names_for(&file).clone();
        names.clone().ask_in(Query::References, &file, Some(text), start, move |reply| {
            is_answered.set(true);
            if !is_waited_for(&shell) {
                return;
            }
            let Some(Reply::Places(places)) = reply else {
                return session.tell(names.is_unavailable().unwrap_or_else(|| CHANGED.into()));
            };
            // It has to have read the same text: then it knows the label there.
            let lines = Lines::of(&label.text);
            let is_it = |place: &Place| {
                is_same(&place.file, &label.file) && lines.range(place.span).contains(&label.range.start)
            };
            if !places.iter().any(is_it) {
                return session.tell(CHANGED);
            }
            let (listing, key, own) = (shell.clone(), label.key().to_owned(), label.file.clone());
            names.map(move |map| {
                if is_waited_for(&listing) {
                    session.notice.set(None);
                    listing.list_uses(&key, places, &map, &own);
                }
            });
        });
    }

    /// What can be done with what is under the pointer on the pages.
    pub fn page_menu(self: &Rc<Self>, session: &Rc<Session>, pointed: Option<Pointed>, at: Point) {
        let reader = session.viewer.reader.clone();
        let mut menu = Menu::default();
        if session.viewer.selected().is_some() {
            let copied = reader.clone();
            menu = menu.row("Copy", "Ctrl+C", move |_| copied.copy()).rule();
        }
        if let Some(formula) = session.formula_at(pointed.as_ref()) {
            let reader = reader.clone();
            menu = menu.row("Find this formula", "Ctrl+Shift+M", move |shell| {
                reader.leave_full();
                shell.search_formula(formula.clone());
            });
        }
        // New pages may come while the menu is open. What is chosen is about these.
        let shown = reader.shown.get_untracked();
        if let Some((pointed, shown)) = pointed.zip(shown) {
            if let Pointed::Link { target, .. } = pointed {
                let followed = reader.clone();
                menu = menu.row(format!("Go to page {}", target.page + 1), "", move |_| _ = followed.follow(target));
            }
            if self.cites_at(&shown.document, &pointed).is_some() {
                let (asked, document) = (session.clone(), shown.document.clone());
                menu = menu.row("Open the paper", "Ctrl+F12", move |shell| {
                    shell.open_cited_on_page(&asked, &document, &pointed);
                });
            }
            let (asked, document) = (session.clone(), shown.document.clone());
            menu = menu.row("Find references", "Shift+F12", move |shell| {
                shell.find_references_from(&asked, &document, &pointed);
            });
            menu = self.proof_rows_on_page(menu, session, &shown.document, pointed);
            if let Pointed::Text { page, x, y } = pointed {
                let revealed = session.clone();
                menu = menu.row("Show source", "", move |_| {
                    revealed.viewer.reader.show_source(&shown.document, page, x, y);
                });
            }
            menu = menu.rule();
        }
        menu = menu.row("Find a statement", "Ctrl+T", Self::find_statement);
        self.show_menu(menu, at);
    }
}

/// What is not seen as a use, so that a count is not taken for all there is.
fn not_listed(kind: Kind) -> &'static str {
    match kind {
        Kind::Typst => "Uses that your own functions make from a text are not listed.",
        _ => "Uses through your own commands or \\hyperref are not listed.",
    }
}

/// How many uses were found, and in how many files.
pub fn tally(kind: Kind, uses: usize, files: usize, definitions: usize, outside: usize) -> String {
    let mut said = match (uses, files) {
        (0, _) => "No references were found in this paper.".to_owned(),
        (1, _) => "1 reference.".to_owned(),
        (uses, 1) => format!("{uses} references in 1 file."),
        (uses, files) => format!("{uses} references in {files} files."),
    };
    if definitions > 1 {
        said.push_str(&format!(" The label is given {definitions} times, so it is not certain which is meant."));
    }
    if outside > 0 {
        said.push_str(&format!(" {outside} more outside of this paper."));
    }
    said.push(' ');
    said.push_str(not_listed(kind));
    said
}

/// Whether a key in LaTeX or in a bibliography is given there, and not used.
pub fn is_definition(text: &str, start: usize) -> bool {
    // The label in a bibliography is that of its entry.
    let line = text[..start].rfind('\n').map_or(0, |end| end + 1);
    let before = &text[line..start];
    before.ends_with("\\label{") || before.trim_start().starts_with('@')
}

pub fn is_in(map: &crate::names::Map, build: Option<&Build>, path: &Path) -> bool {
    let is_typeset = |build: &Build| build.sources.iter().any(|source| is_same(&source.path, path));
    map.contains(path) || build.is_some_and(is_typeset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_counted_is_said_with_what_makes_it_uncertain() {
        let said = |uses, files, definitions, outside| {
            let said = tally(Kind::Tex, uses, files, definitions, outside);
            said.strip_suffix(not_listed(Kind::Tex)).expect("what is not listed is always said").trim_end().to_owned()
        };
        assert_eq!(said(0, 0, 1, 0), "No references were found in this paper.");
        assert_eq!(said(1, 1, 1, 0), "1 reference.");
        assert_eq!(said(5, 3, 1, 0), "5 references in 3 files.");
        assert_eq!(
            said(2, 1, 2, 3),
            "2 references in 1 file. The label is given 2 times, so it is not certain which is meant. 3 more outside \
             of this paper."
        );
    }

    #[test]
    fn a_definition_is_told_from_a_use() {
        let text = "\\label{a} \\ref{b}\n@article{c,";
        let at = |key: &str| is_definition(text, text.find(key).unwrap());
        assert!(at("a}") && !at("b}") && at("c,"));
    }
}
