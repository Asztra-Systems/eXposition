//! What a Typst paper names, in all of its files together: labels, the entries of
//! its bibliographies, and the files themselves.
//!
//! This is read from the sources and not asked of a language server. Tinymist knows
//! labels from the last time it could typeset the paper, so it has none for one that
//! is broken from the start, and calls nothing a use of a citation. A name that is
//! being written makes a paper broken for a moment, every time.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::syntax::{Parsed, Part, Sort, Thing};
use crate::files;
use crate::language::session::{Place, Query, Reply, Suggestion, Symbol};
use crate::lean::positions::{Lines, Span};
use crate::lean::uri::same_path;
use crate::project::{self, Kind};
use crate::research::shelf::{self, Book};
use crate::server::hold;
use crate::tex::syntax::{Context, Naming};

/// No more names than this are offered.
const MOST: usize = 200;
/// No project has more files that are worth naming.
const FILES: usize = 5000;
/// So much of a source is shown to say what a label is of.
const LINES: usize = 12;
const LETTERS: usize = 90;

/// Kinds of the protocol's list: a section, a result, and something else.
const SECTION: u8 = 2;
const RESULT: u8 = 13;
const OTHER: u8 = 19;

/// The texts that were read before, since most of them stay the same.
#[derive(Clone, Default)]
pub struct Known(Arc<Mutex<HashMap<PathBuf, Arc<Parsed>>>>, shelf::Known);

impl Known {
    fn parsed(&self, path: &Path, text: &str) -> Arc<Parsed> {
        let known = hold(&self.0).get(path).filter(|known| known.text() == text).cloned();
        known.unwrap_or_else(|| {
            let parsed = Arc::new(Parsed::of(text));
            hold(&self.0).insert(path.to_path_buf(), parsed.clone());
            parsed
        })
    }
}

/// Where names are looked for.
pub struct Project {
    pub root: PathBuf,
    /// The main document, if there is one.
    pub main: Option<PathBuf>,
    /// The files that are open, as they are on the screen.
    pub open: Arc<HashMap<PathBuf, String>>,
    pub known: Known,
}

/// A file that a source names. A path from the root begins with a bar.
pub fn resolve(root: &Path, source: &Path, named: &str) -> PathBuf {
    let (mut path, named) = match named.strip_prefix('/') {
        Some(named) => (root.to_path_buf(), named),
        None => (source.parent().unwrap_or(root).to_path_buf(), named),
    };
    for part in Path::new(named).components() {
        match part {
            Component::Normal(part) => path.push(part),
            Component::ParentDir => _ = path.pop(),
            _ => {}
        }
    }
    path
}

/// What the saved sources of a paper read by name, the main document left out. A name
/// that is put together while the paper is typeset is not among them, and some that
/// are may never be needed.
pub fn read_by(root: &Path, main: &Path) -> Vec<PathBuf> {
    let mut found = vec![main.to_path_buf()];
    let mut next = 0;
    while let Some(source) = found.get(next).cloned() {
        next += 1;
        let Some(file) = files::load(&source).ok().filter(|_| Kind::of(&source) == Kind::Typst) else { continue };
        for link in Parsed::of(&file.text).reads() {
            let path = resolve(root, &source, &link.path);
            if path.is_file() && !found.iter().any(|known| same_path(known, &path)) {
                found.push(path);
            }
        }
    }
    found.split_off(1)
}

/// The files of a paper in the order they are read.
struct Paper {
    sources: Vec<(PathBuf, Arc<Parsed>)>,
    books: Vec<Book>,
}

impl Project {
    fn text(&self, path: &Path) -> Option<String> {
        // An `include` may have other capitals than the file.
        let open = || self.open.iter().find(|(open, _)| same_path(open, path)).map(|(_, text)| text);
        let open = self.open.get(path).or_else(open).cloned();
        open.or_else(|| Some(files::load(path).ok()?.text))
    }

    /// The paper, and what else the file at `own` reads if it is not part of it.
    fn paper(&self, own: &Path) -> Paper {
        let mut paper = Paper { sources: Vec::new(), books: Vec::new() };
        self.main.iter().for_each(|main| self.visit(main, &mut paper));
        self.visit(own, &mut paper);
        paper
    }

    fn visit(&self, path: &Path, paper: &mut Paper) {
        let is_known = paper.sources.iter().map(|(known, _)| known).chain(paper.books.iter().map(|book| &book.path));
        if is_known.into_iter().any(|known| known == path) {
            return;
        }
        let Some(text) = self.text(path) else { return };
        if Kind::of(path) != Kind::Typst {
            return paper.books.push(self.known.1.book(path, &text));
        }
        let parsed = self.known.parsed(path, &text);
        paper.sources.push((path.to_path_buf(), parsed.clone()));
        for link in parsed.links() {
            self.visit(&resolve(&self.root, path, &link.path), paper);
        }
    }

    /// Answer a question about a file and a place in it. Nothing means that it is
    /// about something that a source does not say by itself.
    pub fn answer(&self, query: &Query, path: &Path, offset: usize) -> Option<Reply> {
        let text = self.text(path).unwrap_or_default();
        let parsed = self.known.parsed(path, &text);
        let offset = text.floor_char_boundary(offset);
        match query {
            Query::Links => {
                let lines = Lines::of(&text);
                let links = parsed.links().into_iter();
                let links = links.map(|link| (lines.position(link.range.start), resolve(&self.root, path, &link.path)));
                Some(Reply::Links(links.filter(|(_, file)| file.is_file()).collect()))
            }
            Query::Symbols => Some(Reply::Symbols(symbols(&parsed))),
            Query::Suggestions => match parsed.context(offset) {
                Context::Name { naming: Naming::File, word } => {
                    Some(Reply::Suggestions(self.files(path, &parsed, word, offset)))
                }
                Context::Name { word, .. } => Some(Reply::Suggestions(self.keys(path, &parsed, word, offset))),
                _ => None,
            },
            Query::Definition | Query::References | Query::Hover => {
                let (thing, range) = parsed.named_at(offset)?;
                let key = &text[range];
                match (thing, query) {
                    (Thing::Name, _) => None,
                    (Thing::File, Query::Hover) => Some(Reply::Hover(None)),
                    (Thing::File, _) => Some(Reply::Places(Vec::new())),
                    (Thing::Key, Query::Hover) => Some(Reply::Hover(self.said_of(path, key))),
                    (Thing::Key, _) => Some(Reply::Places(self.places(path, key, *query == Query::References))),
                }
            }
            Query::Details(_) => Some(Reply::Details(None)),
        }
    }

    /// Where a key is given and, if that is asked, where it is used.
    fn places(&self, own: &Path, key: &str, with_uses: bool) -> Vec<Place> {
        let paper = self.paper(own);
        let mut found = Vec::new();
        for (file, parsed) in &paper.sources {
            let text = parsed.text();
            let lines = Lines::of(text);
            let uses = if with_uses { parsed.uses() } else { Vec::new() };
            let named = parsed.labels().into_iter().chain(uses).filter(|range| &text[range.clone()] == key);
            found.extend(named.map(|range| place(file, &lines, range)));
        }
        for book in &paper.books {
            let lines = Lines::of(&book.text);
            let named = book.works.iter().filter(|work| work.key == key);
            found.extend(named.map(|work| place(&book.path, &lines, work.place.clone())));
        }
        found
    }

    /// What has a key, in a few words.
    fn said_of(&self, own: &Path, key: &str) -> Option<String> {
        let paper = self.paper(own);
        for (file, parsed) in &paper.sources {
            let text = parsed.text();
            let is_it = |part: &Part| part.label.as_ref().is_some_and(|label| &text[label.clone()] == key);
            if let Some(part) = parsed.parts().into_iter().find(is_it) {
                let name = project::relative(&self.root, file);
                let source = &text[part.range.clone()];
                let source: Vec<&str> = source.lines().take(LINES).collect();
                let title = if part.sort == Sort::Equation { "Equation" } else { &part.name };
                return Some(format!("{title}\n\n```typ\n{}\n```\n\n*{name}*", source.join("\n")));
            }
        }
        let mut works = paper.books.iter().flat_map(|book| book.works.iter());
        works.find(|work| work.key == key).map(shelf::Work::said).filter(|said| !said.is_empty())
    }

    /// The labels and citations that fit what is typed.
    fn keys(&self, own: &Path, parsed: &Parsed, word: Range<usize>, caret: usize) -> Vec<Suggestion> {
        let paper = self.paper(own);
        let mut named = Vec::new();
        for (_, parsed) in &paper.sources {
            let text = parsed.text();
            for part in parsed.parts() {
                let Some(label) = part.label else { continue };
                let said = match part.sort {
                    Sort::Equation => in_a_line(text[part.range].trim_matches('$')),
                    _ => part.name,
                };
                named.push((text[label].to_owned(), said));
            }
        }
        for book in &paper.books {
            named.extend(book.works.iter().map(|work| (work.key.clone(), work.said())));
        }
        let typed = parsed.text()[word.clone()].to_lowercase();
        // The rest of a name that the caret is in goes with it.
        let end = parsed.named_at(caret).filter(|(thing, range)| *thing == Thing::Key && range.start < caret);
        fitting(named, &typed, parsed.text(), word.start..end.map_or(caret, |(_, range)| range.end))
    }

    /// The files that fit what is typed, as they are named from here.
    fn files(&self, own: &Path, parsed: &Parsed, word: Range<usize>, caret: usize) -> Vec<Suggestion> {
        let endings = parsed.endings_at(caret);
        let fits = |path: &Path| {
            let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_lowercase();
            (endings.is_empty() || endings.contains(&ending.as_str())) && path != own
        };
        let walked = project::walk(&self.root, FILES, || false).into_iter();
        let found = walked.filter(|entry| !entry.is_folder() && fits(&entry.path));
        let named = found.map(|entry| (from(own, &entry.path), String::new()));
        let typed = parsed.text()[word.clone()].to_lowercase();
        let end = parsed.named_at(caret).filter(|(thing, _)| *thing == Thing::File).map(|(_, range)| range.end);
        fitting(named.collect(), &typed, parsed.text(), word.start..end.unwrap_or(caret))
    }
}

fn place(file: &Path, lines: &Lines, range: Range<usize>) -> Place {
    let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
    Place { file: file.to_path_buf(), span }
}

/// How a file is named in another one.
fn from(own: &Path, path: &Path) -> String {
    let folder: Vec<Component> = own.parent().into_iter().flat_map(Path::components).collect();
    let parts: Vec<Component> = path.components().collect();
    let same = folder.iter().zip(&parts).take_while(|(one, other)| one == other).count();
    let up = std::iter::repeat_n("..".to_owned(), folder.len() - same);
    let down = parts[same..].iter().map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// Those with every typed word in them. Those that begin with it come first.
fn fitting(named: Vec<(String, String)>, typed: &str, text: &str, range: Range<usize>) -> Vec<Suggestion> {
    let lines = Lines::of(text);
    let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
    let mut found: Vec<(bool, Suggestion)> = Vec::new();
    for (name, said) in named {
        let (low, also) = (name.to_lowercase(), said.to_lowercase());
        if typed.split_whitespace().all(|word| low.contains(word) || also.contains(word))
            && found.iter().all(|(_, known)| known.label != name)
        {
            let one = Suggestion { label: name.clone(), detail: said, text: name, caret: None, span, more: None };
            found.push((!low.starts_with(typed), one));
        }
    }
    found.sort_by_key(|(is_later, _)| *is_later);
    found.truncate(MOST);
    found.into_iter().map(|(_, one)| one).collect()
}

fn in_a_line(source: &str) -> String {
    let line = source.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LETTERS { line } else { line.chars().take(LETTERS).chain(['…']).collect() }
}

/// What a file consists of, in the order it is written.
fn symbols(parsed: &Parsed) -> Vec<Symbol> {
    let text = parsed.text();
    let lines = Lines::of(text);
    let symbol = |part: Part| Symbol {
        kind: match part.sort {
            Sort::Heading(_) => SECTION,
            Sort::Equation | Sort::Figure => OTHER,
            Sort::Other => RESULT,
        },
        key: part.label.map(|label| text[label].to_owned()),
        name: part.name,
        span: Span { start: lines.position(part.range.start), end: lines.position(part.range.end) },
        place: lines.position(part.range.start),
        parts: Vec::new(),
    };
    parsed.parts().into_iter().map(symbol).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(tempfile::TempDir);

    impl Folder {
        fn of(files: &[(&str, &str)]) -> Self {
            let folder = Self(tempfile::tempdir().unwrap());
            for (name, text) in files {
                let path = folder.path(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            folder
        }

        fn path(&self, name: &str) -> PathBuf {
            name.split('/').fold(self.0.path().to_path_buf(), |path, part| path.join(part))
        }

        fn project(&self, open: &[(&str, &str)]) -> Project {
            Project {
                root: self.0.path().to_path_buf(),
                main: Some(self.path("main.typ")),
                open: Arc::new(open.iter().map(|(name, text)| (self.path(name), (*text).to_owned())).collect()),
                known: Known::default(),
            }
        }
    }

    const MAIN: &str = "#include \"parts/one.typ\"\nSee @gauss.\n#bibliography(\"/refs.bib\")\n";
    const ONE: &str = "= Gauss <sec:gauss>\n𝔽 $ integral_0^1 x dif x $ <gauss>\n";
    const REFS: &str = "@book{knuth84, title={The {TeX}book}, author={Knuth, Donald}, year={1984}}\n@article{b,\n  title = \"On \\\"o\",\n  date = 2001-02\n}\n";

    fn labels(reply: Option<Reply>) -> Vec<(String, String)> {
        let Some(Reply::Suggestions(found)) = reply else { panic!("{reply:?}") };
        found.into_iter().map(|one| (one.label, one.detail)).collect()
    }

    #[test]
    fn a_label_is_known_from_a_file_that_is_closed_and_from_one_that_is_not_saved() {
        let folder = Folder::of(&[("main.typ", MAIN), ("parts/one.typ", ONE), ("refs.bib", REFS)]);
        let typed = "@gau and @";
        let ask = |project: &Project, offset| project.answer(&Query::Suggestions, &folder.path("main.typ"), offset);
        let main = format!("{typed}\n{MAIN}");
        let project = folder.project(&[("main.typ", &main)]);
        let found = labels(ask(&project, 4));
        let expected = [("gauss", "integral_0^1 x dif x"), ("sec:gauss", "Gauss")];
        assert_eq!(found, expected.map(|(key, said)| (key.to_owned(), said.to_owned())));
        let all = labels(ask(&project, typed.len()));
        assert_eq!(all.len(), 4);
        assert_eq!(all[2], ("knuth84".to_owned(), "Knuth, Donald. The TeXbook. 1984".to_owned()));
        // The chapter is open now, and says something else.
        let project = folder.project(&[("main.typ", &main), ("parts/one.typ", "$ x $ <gauge>\n")]);
        assert_eq!(labels(ask(&project, 4)), [("gauge".to_owned(), "x".to_owned())]);
    }

    #[test]
    fn a_name_leads_to_where_it_is_given_and_used() {
        let folder = Folder::of(&[("main.typ", MAIN), ("parts/one.typ", ONE), ("refs.bib", REFS)]);
        let main = format!("{MAIN}@knuth84 #undefined\n");
        let project = folder.project(&[("main.typ", &main)]);
        let path = folder.path("main.typ");
        let ask = |query, word: &str| project.answer(&query, &path, main.find(word).unwrap());
        let Some(Reply::Places(found)) = ask(Query::Definition, "gauss") else { panic!() };
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].file.clone(), found[0].span.start.line), (folder.path("parts/one.typ"), 1));
        // In the units of the protocol, of which 𝔽 has two.
        assert_eq!(found[0].span.start.character, 29);
        let Some(Reply::Places(found)) = ask(Query::References, "gauss") else { panic!() };
        assert_eq!(found.len(), 2);
        let Some(Reply::Places(found)) = ask(Query::Definition, "knuth84") else { panic!() };
        assert_eq!((found[0].file.clone(), found[0].span.start.character), (folder.path("refs.bib"), 6));
        let Some(Reply::Hover(Some(said))) = ask(Query::Hover, "gauss") else { panic!() };
        assert!(said.starts_with("Equation\n") && said.contains("dif x") && said.contains("parts/one.typ"));
        assert_eq!(ask(Query::Hover, "undefined"), None);
        let Some(Reply::Links(links)) = ask(Query::Links, "include") else { panic!() };
        assert_eq!(
            links.iter().map(|(_, file)| file.clone()).collect::<Vec<_>>(),
            [folder.path("parts/one.typ"), folder.path("refs.bib")]
        );
    }

    #[test]
    fn files_are_offered_as_they_are_named_from_there() {
        let files = [("main.typ", MAIN), ("parts/one.typ", ONE), ("plots/a.svg", ""), ("refs.bib", REFS)];
        let folder = Folder::of(&files);
        let ask = |text: &str| {
            let project = folder.project(&[("parts/one.typ", text)]);
            let caret = text.find('|').unwrap();
            let open = Arc::new([(folder.path("parts/one.typ"), text.replace('|', ""))].into());
            let project = Project { open, ..project };
            labels(project.answer(&Query::Suggestions, &folder.path("parts/one.typ"), caret))
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
        };
        assert_eq!(ask("#image(\"|\")"), ["../plots/a.svg"]);
        assert_eq!(ask("#include \"ma|\""), ["../main.typ"]);
        assert_eq!(ask("#bibliography(\"re|\")"), ["../refs.bib"]);
        assert_eq!(resolve(&folder.path(""), &folder.path("parts/one.typ"), "../main.typ"), folder.path("main.typ"));
    }
}
