//! The works that a paper can cite: all of its bibliographies together, as they are on
//! the screen or on disk.
//!
//! The files are found from the main document on, chapters that are closed included. A
//! file that is open and not part of the paper has its own bibliographies too.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::bib::{self, Bib, Trouble};
use super::cites::{self, Citation, Read};
use super::identifier::{Arxiv, Identifier};
use super::library::About;
use super::records::Record;
use crate::files;
use crate::lean::uri::same_path;
use crate::project::Kind;
use crate::server::hold;
use crate::typst::names::resolve;
use crate::typst::syntax::Parsed;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// No paper reads more sources than this.
const FILES: usize = 2000;

/// An entry of a bibliography, as it is read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub key: String,
    /// The key in the text of its file.
    pub place: Range<usize>,
    /// All of the entry there.
    pub range: Range<usize>,
    pub kind: String,
    pub title: String,
    /// Everyone, as it is written.
    pub authors: String,
    /// The same in a few words.
    pub people: String,
    pub year: String,
    /// The journal, the book or the publisher.
    pub venue: String,
    pub doi: String,
    pub eprint: String,
    /// Other keys that it can be cited by.
    pub ids: Vec<String>,
    pub trouble: Option<Trouble>,
    /// All that it is searched by, as [`folded`] has it.
    pub sought: String,
}

/// Small letters without accents. Who looks for Erdos means Erdős.
pub fn folded(text: &str) -> String {
    let small = text.to_lowercase().replace('ł', "l").replace('ø', "o").replace('ß', "ss");
    small.nfd().filter(|c| !is_combining_mark(*c)).collect()
}

/// How a work that is there is like one that is to be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Likeness {
    Same,
    /// Another version of the same preprint, or the preprint without a version.
    OtherVersion,
    /// Only its title is the same. It may be the preprint of what was published.
    Title,
}

impl Work {
    fn ready_to_search(mut self) -> Self {
        let parts = [&self.key, &self.title, &self.authors, &self.year, &self.venue, &self.doi, &self.eprint];
        self.sought = folded(&parts.map(String::as_str).join("\n"));
        self
    }

    fn arxiv(&self) -> Option<Arxiv> {
        Arxiv::of(&self.eprint)
    }

    /// Whether a number is that of this work, in whatever version.
    fn has(&self, what: &Identifier) -> bool {
        match what {
            Identifier::Doi(doi) => {
                let of_arxiv = || {
                    Some(Arxiv::of(doi.to_lowercase().strip_prefix("10.48550/arxiv.")?)?.is_same_work(&self.arxiv()?))
                };
                self.doi.eq_ignore_ascii_case(doi) || of_arxiv().unwrap_or(false)
            }
            Identifier::Arxiv(arxiv) => self.arxiv().is_some_and(|own| own.is_same_work(arxiv)),
        }
    }
    /// Who wrote what, and when.
    pub fn said(&self) -> String {
        let parts = [&self.authors, &self.title, &self.year].into_iter().map(|part| part.trim_end_matches('.'));
        parts.filter(|part| !part.is_empty()).collect::<Vec<_>>().join(". ")
    }

    pub fn about(&self) -> About {
        About { title: self.title.clone(), doi: self.doi.clone(), eprint: self.eprint.clone() }
    }
}

/// One bibliography.
#[derive(Clone, Debug)]
pub struct Book {
    pub path: PathBuf,
    pub text: Arc<str>,
    pub works: Arc<Vec<Work>>,
}

/// All of them.
#[derive(Clone, Debug, Default)]
pub struct Shelf {
    pub books: Vec<Book>,
    /// Those that a source names and that are not there.
    pub missing: Vec<PathBuf>,
    /// A source names one in a way that is not followed here.
    pub has_unknown: bool,
    /// A source loads the package that has bibliographies in its own way.
    pub has_biblatex: bool,
}

impl Shelf {
    /// Everything with this key. More than one means that it is not certain which is
    /// meant.
    pub fn find(&self, key: &str) -> Vec<(&Book, &Work)> {
        let is_it = |work: &Work| work.key == key || work.ids.iter().any(|id| id == key);
        self.works().filter(|(_, work)| is_it(work)).collect()
    }

    /// Whether a key that is not in here is surely nowhere.
    pub fn is_whole(&self) -> bool {
        self.missing.is_empty() && !self.has_unknown
    }

    pub fn works(&self) -> impl Iterator<Item = (&Book, &Work)> {
        self.books.iter().flat_map(|book| book.works.iter().map(move |work| (book, work)))
    }

    /// Everything that has all the words that were typed, and what has them in its key
    /// first. Of a public number, the works that have it.
    pub fn search(&self, typed: &str) -> Vec<(&Book, &Work)> {
        if let Some(what) = Identifier::parse(typed) {
            return self.works().filter(|(_, work)| work.has(&what)).collect();
        }
        let typed = folded(typed);
        let words: Vec<&str> = typed.split_whitespace().collect();
        let mut found: Vec<_> =
            self.works().filter(|(_, work)| words.iter().all(|word| work.sought.contains(word))).collect();
        if let [first, ..] = words.as_slice() {
            found.sort_by_cached_key(|(_, work)| {
                let (key, title) = (folded(&work.key), folded(&work.title));
                match () {
                    () if key == *typed.trim() => 0,
                    () if key.starts_with(first) => 1,
                    () if title.starts_with(typed.trim()) => 2,
                    () if words.iter().all(|word| key.contains(word)) => 3,
                    () if words.iter().all(|word| title.contains(word)) => 4,
                    () => 5,
                }
            });
        }
        found
    }

    /// The works that are there already and may be the same as a record.
    pub fn like(&self, record: &Record) -> Vec<(&Book, &Work, Likeness)> {
        // Of a formula, both have only what can be read.
        let letters =
            |title: &str| -> String { folded(&bib::plain(title)).chars().filter(|c| c.is_alphanumeric()).collect() };
        let title = letters(&record.title);
        let likeness = |work: &Work| {
            if let (Some(own), Some(new)) = (work.arxiv(), &record.arxiv)
                && own.is_same_work(new)
            {
                // The version that is written down counts, not the one that is newest.
                let asked = match &record.asked {
                    Identifier::Arxiv(asked) => asked.version,
                    Identifier::Doi(_) => None,
                };
                return Some(if own.version == asked { Likeness::Same } else { Likeness::OtherVersion });
            }
            if record.doi.as_ref().is_some_and(|doi| work.doi.eq_ignore_ascii_case(doi)) {
                return Some(Likeness::Same);
            }
            (!title.is_empty() && letters(&work.title) == title).then_some(Likeness::Title)
        };
        let mut found: Vec<_> = self.works().filter_map(|(book, work)| Some((book, work, likeness(work)?))).collect();
        found.sort_by_key(|(_, _, likeness)| *likeness as u8);
        found
    }

    /// A key like this one that no entry has, whatever its capitals are.
    pub fn free_key(&self, wanted: &str) -> String {
        let taken: HashSet<String> = self.works().map(|(_, work)| work.key.to_lowercase()).collect();
        let is_free = |key: &String| !taken.contains(&key.to_lowercase());
        let letters = ('a'..='z').map(|letter| format!("{wanted}{letter}"));
        let numbers = (2..).map(|number| format!("{wanted}-{number}"));
        std::iter::once(wanted.to_owned()).chain(letters).chain(numbers).find(is_free).unwrap_or_default()
    }
}

/// The bibliographies that were read before, since most of them stay the same.
#[derive(Clone, Default)]
pub struct Known(Arc<Mutex<HashMap<PathBuf, Book>>>);

/// Where bibliographies are looked for.
pub struct Desk {
    pub root: PathBuf,
    /// The main document, if there is one.
    pub main: Option<PathBuf>,
    /// The files that are open, as they are on the screen.
    pub open: Arc<HashMap<PathBuf, String>>,
    pub known: Known,
}

/// What a paper is written in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub files: Vec<(PathBuf, Option<String>)>,
    /// One of them reads another by a name that only TeX can make out.
    pub has_unknown: bool,
}

/// How a DOI is compared: without the address before it.
fn doi(text: &str) -> String {
    let text = text.trim();
    let start = text.find("10.").unwrap_or(0);
    text[start..].trim_end_matches('.').to_owned()
}

fn of_bib(text: &str) -> Vec<Work> {
    let bib = Bib::of(text);
    // Which keys are there more than once is seen for all of them at once.
    let mut same: HashMap<String, Vec<&str>> = HashMap::new();
    for entry in bib.shown() {
        let key = bib.key(entry);
        same.entry(key.to_lowercase()).or_default().push(key);
    }
    let trouble = |entry: &bib::Entry| {
        let key = bib.key(entry);
        let same = &same[&key.to_lowercase()];
        match same.iter().filter(|other| **other == key).count() {
            _ if !entry.is_whole => Some(Trouble::Unfinished),
            1 if same.len() == 1 => None,
            1 => Some(Trouble::OnlyCapitals),
            _ => Some(Trouble::Again),
        }
    };
    let work = |entry: &bib::Entry| {
        let said = |name: &str| bib.said(entry, name).unwrap_or_default();
        let first = |names: &[&str]| names.iter().map(|name| said(name)).find(|said| !said.is_empty());
        let who = bib.value(entry, "author").or_else(|| bib.value(entry, "editor")).unwrap_or_default();
        // Where the number of a preprint is, if it has one. Other archives have `eprint` too.
        let of_doi = || doi(&said("doi")).to_lowercase().strip_prefix("10.48550/arxiv.").map(str::to_owned);
        let elsewhere = || {
            let mut places = ["journal", "note", "howpublished", "url"].iter().map(|name| said(name));
            places.find_map(|said| Arxiv::within(&said)).map(|arxiv| arxiv.to_string())
        };
        let eprint = of_doi().or_else(|| Some(said("eprint")).filter(|eprint| !eprint.is_empty()));
        let eprint = eprint.or_else(elsewhere).unwrap_or_default();
        Work {
            key: bib.key(entry).to_owned(),
            place: entry.key.clone(),
            range: entry.range.clone(),
            kind: bib.kind(entry),
            title: said("title"),
            authors: bib::plain(&who),
            people: bib::people(&who),
            year: bib.year(entry).unwrap_or_default(),
            venue: first(&["journal", "journaltitle", "booktitle", "publisher", "school", "institution"])
                .unwrap_or_default(),
            doi: doi(&said("doi")),
            eprint: eprint.trim_start_matches("arXiv:").to_owned(),
            ids: said("ids").split(',').map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()).collect(),
            trouble: trouble(entry),
            sought: String::new(),
        }
        .ready_to_search()
    };
    bib.shown().map(work).collect()
}

/// The entries in the format of Typst's own. The file is only read, so what is of no
/// use here is passed over.
fn of_yaml(text: &str) -> Vec<Work> {
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let Some(key) = line.trim_end().strip_suffix(':') else { continue };
        if key.is_empty() || key.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let key = key.trim_matches(['"', '\'']);
        starts.push(start + line.find(key).unwrap_or(0)..start + line.find(key).unwrap_or(0) + key.len());
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|key| key.start).chain([text.len()]).collect();
    let work = |(place, end): (Range<usize>, usize)| {
        let body = &text[place.end..end];
        let clean = |value: &str| value.trim().trim_matches(['"', '\'']).to_owned();
        let depth = |line: &str| line.len() - line.trim_start().len();
        // Of several with one name, what is furthest left is of the entry itself.
        let field = |name: &str| -> Vec<String> {
            let lines: Vec<&str> = body.lines().skip(1).collect();
            let is_it = |line: &&str| line.trim_start().strip_prefix(name).is_some_and(|rest| rest.starts_with(':'));
            let found = lines.iter().enumerate().filter(|(_, line)| is_it(line)).min_by_key(|(_, line)| depth(line));
            let Some((at, line)) = found else { return Vec::new() };
            let value = line.trim_start()[name.len() + 1..].trim();
            if let Some(list) = value.strip_prefix('[').and_then(|list| list.strip_suffix(']')) {
                let mut names = vec![String::new()];
                let mut is_quoted = false;
                for c in list.chars() {
                    match c {
                        '"' => is_quoted = !is_quoted,
                        ',' if !is_quoted => names.push(String::new()),
                        c => names.last_mut().expect("there is one from the start").push(c),
                    }
                }
                return names.iter().map(|name| clean(name)).collect();
            }
            if !value.is_empty() {
                return vec![clean(value)];
            }
            let below = lines[at + 1..]
                .iter()
                .take_while(|line| depth(line) > depth(lines[at]) || line.trim().starts_with('-'));
            below.filter_map(|line| Some(clean(line.trim_start().strip_prefix("- ")?))).collect()
        };
        let one = |name: &str| field(name).into_iter().next().unwrap_or_default();
        let authors = field("author");
        let year = one("date");
        Work {
            key: text[place.clone()].to_owned(),
            range: place.start..place.start + text[place.start..end].trim_end().len(),
            place,
            kind: one("type").to_lowercase(),
            title: one("title"),
            people: bib::people(&authors.join(" and ")),
            authors: authors.join(" and "),
            year: year.get(..4).unwrap_or(&year).to_owned(),
            venue: one("publisher"),
            doi: doi(&one("doi")),
            eprint: one("arxiv").trim_start_matches("arXiv:").to_owned(),
            ids: Vec::new(),
            trouble: None,
            sought: String::new(),
        }
        .ready_to_search()
    };
    let mut works: Vec<Work> = starts.into_iter().zip(ends).map(work).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    works.iter().for_each(|work| *count.entry(work.key.clone()).or_default() += 1);
    works.iter_mut().filter(|work| count[&work.key] > 1).for_each(|work| work.trouble = Some(Trouble::Again));
    works
}

pub fn is_bib(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("bib"))
}

pub fn is_yaml(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("yml") || ending.eq_ignore_ascii_case("yaml"))
}

pub fn works(path: &Path, text: &str) -> Vec<Work> {
    if is_bib(path) { of_bib(text) } else { of_yaml(text) }
}

impl Known {
    pub fn book(&self, path: &Path, text: &str) -> Book {
        let known = hold(&self.0).get(path).filter(|known| &*known.text == text).cloned();
        known.unwrap_or_else(|| {
            let book = Book { path: path.to_path_buf(), text: text.into(), works: Arc::new(works(path, text)) };
            hold(&self.0).insert(path.to_path_buf(), book.clone());
            book
        })
    }
}

/// What a source in either language cites.
pub fn citations(kind: Kind, text: &str) -> Vec<Citation> {
    match kind {
        Kind::Typst => {
            let around = |key: Range<usize>| {
                let to = key.end + usize::from(text[key.end..].starts_with('>'));
                Citation { range: key.start - 1..to, keys: vec![key] }
            };
            Parsed::of(text).uses().into_iter().map(around).collect()
        }
        Kind::Tex => cites::citations(text),
        _ => Vec::new(),
    }
}

/// The citation at an offset. Between two, the one that begins there is meant.
pub fn cited_at(kind: Kind, text: &str, offset: usize) -> Option<Citation> {
    citations(kind, text).into_iter().rfind(|one| one.range.start <= offset && offset <= one.range.end)
}

/// With the ending that TeX adds if there is no such file without it.
fn with_ending(path: PathBuf, ending: &str) -> PathBuf {
    let has_it = path.extension().is_some_and(|there| there.eq_ignore_ascii_case(ending));
    if has_it || (path.extension().is_some() && path.is_file()) {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(ending);
    name.into()
}

impl Desk {
    fn text(&self, path: &Path) -> Option<String> {
        let open = || self.open.iter().find(|(open, _)| same_path(open, path)).map(|(_, text)| text);
        self.open.get(path).or_else(open).cloned().or_else(|| Some(files::load(path).ok()?.text))
    }

    /// The bibliographies of the paper, and what the file at `own` reads besides.
    pub fn shelf(&self, own: Option<&Path>) -> Shelf {
        let mut shelf = Shelf::default();
        let mut seen = Vec::new();
        for path in self.main.as_deref().into_iter().chain(own) {
            if is_bib(path) || is_yaml(path) {
                self.take(path.to_path_buf(), &mut shelf);
            } else {
                self.visit(path, &mut seen, &mut shelf);
            }
        }
        shelf
    }

    /// The sources of the paper in the order they are read, as they are on the screen or
    /// on disk. One that is named and cannot be read has no text.
    pub fn sources(&self) -> Sources {
        let mut sources = Sources::default();
        if let Some(main) = &self.main {
            self.follow(main, &mut sources);
        }
        sources
    }

    fn follow(&self, path: &Path, sources: &mut Sources) {
        if sources.files.len() >= FILES || sources.files.iter().any(|(known, _)| same_path(known, path)) {
            return;
        }
        let text = self.text(path);
        sources.files.push((path.to_path_buf(), text.clone()));
        let Some(text) = text else { return };
        if Kind::of(path) == Kind::Typst {
            let parsed = Parsed::of(&text);
            sources.has_unknown |= parsed.has_unknown_source();
            let links = parsed.links().into_iter().map(|link| resolve(&self.root, path, &link.path));
            return links.filter(|file| Kind::of(file) == Kind::Typst).for_each(|file| self.follow(&file, sources));
        }
        sources.has_unknown |= cites::has_unknown_source(&text);
        for read in cites::reads(&text) {
            let name = match read {
                Read::Source(name) => name,
                Read::From(folder, name) => format!("{}/{name}", folder.trim_end_matches('/')),
                Read::Bibliography(_) => continue,
            };
            self.follow(&self.named(path, &name, "tex"), sources);
        }
    }

    fn take(&self, path: PathBuf, shelf: &mut Shelf) {
        let is_known =
            shelf.books.iter().map(|book| &book.path).chain(&shelf.missing).any(|known| same_path(known, &path));
        if is_known {
            return;
        }
        match self.text(&path) {
            Some(text) => shelf.books.push(self.known.book(&path, &text)),
            None => shelf.missing.push(path),
        }
    }

    fn visit(&self, path: &Path, seen: &mut Vec<PathBuf>, shelf: &mut Shelf) {
        if seen.len() >= FILES || seen.iter().any(|known| same_path(known, path)) {
            return;
        }
        let Some(text) = self.text(path) else { return };
        seen.push(path.to_path_buf());
        if Kind::of(path) != Kind::Typst {
            shelf.has_unknown |= cites::has_unknown_book(&text);
            shelf.has_biblatex |= cites::loads(&text, "biblatex").is_some();
        }
        match Kind::of(path) {
            Kind::Typst => {
                for link in Parsed::of(&text).links() {
                    let file = resolve(&self.root, path, &link.path);
                    if Kind::of(&file) == Kind::Typst {
                        self.visit(&file, seen, shelf);
                    } else {
                        self.take(file, shelf);
                    }
                }
            }
            _ => {
                for read in cites::reads(&text) {
                    match read {
                        Read::Source(name) => self.visit(&self.named(path, &name, "tex"), seen, shelf),
                        Read::From(folder, name) => {
                            let name = format!("{}/{name}", folder.trim_end_matches('/'));
                            self.visit(&self.named(path, &name, "tex"), seen, shelf);
                        }
                        Read::Bibliography(name) => self.take(self.named(path, &name, "bib"), shelf),
                    }
                }
            }
        }
    }

    /// LaTeX reads from the folder of the main document. A part that can be compiled
    /// by itself may name a file from its own.
    fn named(&self, source: &Path, name: &str, ending: &str) -> PathBuf {
        let folders = [self.main.as_deref().unwrap_or(source), source];
        let mut paths = folders.iter().filter_map(|path| path.parent()).map(|folder| {
            let path = name.split(['/', '\\']).fold(folder.to_path_buf(), |mut path, part| {
                match part {
                    "" | "." => {}
                    ".." => _ = path.pop(),
                    // A path from the root of a disk begins anew.
                    part if part.ends_with(':') => path = PathBuf::from(format!("{part}\\")),
                    part => path.push(part),
                }
                path
            });
            with_ending(path, ending)
        });
        let first = paths.next().unwrap_or_default();
        let is_there = |path: &PathBuf| path.is_file() || self.open.keys().any(|open| same_path(open, path));
        if is_there(&first) { first } else { paths.find(is_there).unwrap_or(first) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Shelf {
        let path = PathBuf::from("refs.bib");
        Shelf { books: vec![Known::default().book(&path, text)], ..Shelf::default() }
    }

    #[test]
    fn a_work_is_found_by_what_someone_remembers_of_it() {
        let shelf = of("@book{erdos,title={Zahlentheorie},author={Erd{\\H{o}}s, Paul},year=1940}\n\
            @article{nash1950,title={Points in $n$-person games},author={Nash, John},doi={10.1073/pnas.36.1.48}}\n\
            @misc{ricci,title={The entropy formula},eprint={math/0211159v1},author={Perelman, Grisha}}\n\
            @misc{late,title={Nash and his points}}");
        let found = |typed: &str| shelf.search(typed).iter().map(|(_, work)| work.key.clone()).collect::<Vec<_>>();
        assert_eq!(found("erdos 1940"), ["erdos"]);
        assert_eq!(found("ERDŐS"), ["erdos"]);
        assert_eq!(found("nash"), ["nash1950", "late"]);
        assert_eq!(found("points nash"), ["late", "nash1950"]);
        assert_eq!(found("https://doi.org/10.1073/PNAS.36.1.48"), ["nash1950"]);
        assert_eq!(found("arXiv:math/0211159"), ["ricci"]);
        assert_eq!(found("").len(), 4);
        assert_eq!(found("nothing"), Vec::<String>::new());
        assert_eq!(shelf.free_key("Nash1950"), "Nash1950a");
        assert_eq!(shelf.free_key("nash1951"), "nash1951");
    }

    #[test]
    fn the_sources_of_a_paper_are_found_as_they_are_on_the_screen() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().to_path_buf();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write("main.tex", "\\input{four} % \\input{old}\n\\include{gone}\n\\input{four}");
        write("four.tex", "saved");
        write("draft.tex", "not read by the paper");
        let desk = |main: &str, open: &[(&str, &str)]| Desk {
            root: root.clone(),
            main: Some(root.join(main)),
            open: Arc::new(open.iter().map(|(name, text)| (root.join(name), (*text).to_owned())).collect()),
            known: Known::default(),
        };
        let sources = |desk: Desk| {
            let Sources { files, has_unknown } = desk.sources();
            let name = |path: PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
            (files.into_iter().map(|(path, text)| (name(path), text)).collect::<Vec<_>>(), has_unknown)
        };
        let (files, has_unknown) = sources(desk("main.tex", &[("four.tex", "typed")]));
        assert_eq!(files[1..], [("four.tex".into(), Some("typed".into())), ("gone.tex".into(), None)]);
        assert!(!has_unknown);
        // A chapter that was just made, and one whose name TeX puts together.
        let main = [("main.tex", "\\input{new}\n\\input{\\jobname-more}"), ("new.tex", "x")];
        let (files, has_unknown) = sources(desk("main.tex", &main));
        assert_eq!((files.len(), files[1].1.as_deref(), has_unknown), (2, Some("x"), true));
        write("main.typ", "#include \"four.typ\"\n// #include \"old.typ\"");
        write("four.typ", "= Four");
        let (files, has_unknown) = sources(desk("main.typ", &[]));
        assert_eq!(files[1..], [("four.typ".into(), Some("= Four".into()))]);
        assert!(!has_unknown);
        let is_unknown = |main: &str, text: &str| sources(desk(main, &[(main, text)])).1;
        for text in [
            "\\import{\\chapters}{five}",
            "\\subimport{parts}{\\five}",
            "\\subfileinclude{\\five}",
            "\\input\\five",
            "\\input \\five",
        ] {
            assert!(is_unknown("main.tex", text), "{text}");
        }
        for text in
            ["\\import{parts}{five}", "\\let\\old=\\input\n\\renewcommand{\\x}{}", "\\input five \\par", "\\input{}"]
        {
            assert!(!is_unknown("main.tex", text), "{text}");
        }
        for text in ["#for one in all { include one + \".typ\" }", "#include name", "#import (\"a\" + \".typ\"): b"] {
            assert!(is_unknown("main.typ", text), "{text}");
        }
        for text in
            ["#import \"@preview/cetz:0.3.0\"\n#import cetz.draw: *", "#import \"style.typ\": a as b", "#include"]
        {
            assert!(!is_unknown("main.typ", text), "{text}");
        }
    }

    #[test]
    fn a_key_that_is_there_twice_is_told_from_one_with_other_capitals() {
        let trouble = |text: &str| of(text).books[0].works[0].trouble;
        assert_eq!(trouble("@book{dup,}\n@book{dup,}"), Some(Trouble::Again));
        assert_eq!(trouble("@book{Key,}\n@book{key,}"), Some(Trouble::OnlyCapitals));
        assert_eq!(trouble("@book{Key,}\n@book{other,}"), None);
        assert_eq!(trouble("@book{Key,title={Open\n@book{key,}"), Some(Trouble::Unfinished));
    }

    #[test]
    fn a_work_is_known_in_every_way_that_its_number_is_written() {
        use crate::research::records;
        let feed = |id: &str, title: &str| {
            let feed = format!(
                "<feed xmlns='http://www.w3.org/2005/Atom'><entry><id>http://arxiv.org/abs/{id}</id><title>{title}</title></entry></feed>"
            );
            records::arxiv(&Arxiv::of(id.split('v').next().unwrap()).unwrap(), feed.as_bytes()).unwrap()
        };
        let like = |entry: &str, record: &Record| of(entry).like(record).first().map(|(_, _, like)| *like);
        let new = feed("1706.03762v7", "On $L^2(\\mathbb{R}^n)$ estimates");
        for number in [
            "eprint={1706.03762 [cs.CL]}",
            "journal={arXiv preprint arXiv:1706.03762}",
            "note={arXiv:1706.03762}, journal={In print}",
            "url={https://arxiv.org/abs/1706.03762}",
            "doi={https://doi.org/10.48550/arXiv.1706.03762}",
        ] {
            assert_eq!(like(&format!("@misc{{a,title={{Other}},{number}}}"), &new), Some(Likeness::Same), "{number}");
        }
        assert_eq!(like("@misc{a,title={On $L^2(\\mathbb{R}^n)$ Estimates}}", &new), Some(Likeness::Title));
        assert_eq!(like("@misc{a,title={Other},eprint={2020/123}}", &new), None);
        let old = feed("math/0211159v1", "The entropy formula");
        assert_eq!(like("@misc{a,title={Other},eprint={math.DG/0211159}}", &old), Some(Likeness::Same));
        assert_eq!(of("@misc{a,eprint={math.DG/0211159}}").search("math/0211159").len(), 1);

        let printed = br#"{"message":{"DOI":"10.1000/x","type":"journal-article","title":["Points"]}}"#;
        let printed = records::crossref("10.1000/x", printed).unwrap();
        let entry = "@article{a,title={Points, revised},doi={10.1000/X},eprint={1706.03762}}";
        assert_eq!(like(entry, &printed), Some(Likeness::Same), "the number of its preprint is no matter");
        // Another name for an entry leads to it.
        assert_eq!(of("@book{a,ids={old, older}}").find("older").len(), 1);
    }

    #[test]
    fn what_is_there_already_is_told_from_another_version_and_from_a_publication() {
        use crate::research::records;
        let shelf = of(
            "@misc{all,title={Attention},eprint={1706.03762}}\n@misc{first,title={Attention},eprint={1706.03762v1}}\n\
            @article{printed,title={Attention.},doi={10.1000/printed}}\n@misc{other,title={Something}}",
        );
        let feed = "<feed xmlns='http://www.w3.org/2005/Atom'><entry><id>http://arxiv.org/abs/1706.03762v1</id>\
            <title>Attention</title></entry></feed>";
        let record = records::arxiv(&Arxiv::of("1706.03762v1").unwrap(), feed.as_bytes()).unwrap();
        let like: Vec<_> = shelf.like(&record).iter().map(|(_, work, like)| (work.key.clone(), *like)).collect();
        let named = |key: &str, like| (key.to_owned(), like);
        assert_eq!(
            like,
            [named("first", Likeness::Same), named("all", Likeness::OtherVersion), named("printed", Likeness::Title)]
        );
    }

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

        fn desk(&self, main: Option<&str>, open: &[(&str, &str)]) -> Desk {
            Desk {
                root: self.0.path().to_path_buf(),
                main: main.map(|main| self.path(main)),
                open: Arc::new(open.iter().map(|(name, text)| (self.path(name), (*text).to_owned())).collect()),
                known: Known::default(),
            }
        }
    }

    fn keys(shelf: &Shelf) -> Vec<&str> {
        shelf.works().map(|(_, work)| work.key.as_str()).collect()
    }

    const NASH: &str = "@article{Nash1950, author={Nash, Jr., John F.}, title={Equilibrium points in {n}-person games}, journal={PNAS}, year={1950}, doi={https://doi.org/10.1073/pnas.36.1.48}}\n";

    #[test]
    fn a_closed_chapter_and_an_unsaved_bibliography_are_read() {
        let folder = Folder::of(&[
            ("main.tex", "\\input{chapters/one}\n\\bibliography{refs}"),
            ("chapters/one.tex", "\\addbibresource{chapters/own.bib}\\addbibresource{gone.bib}"),
            ("chapters/own.bib", "@book{own,title={Own}}"),
            ("refs.bib", NASH),
        ]);
        let shelf = folder.desk(Some("main.tex"), &[]).shelf(None);
        assert_eq!(keys(&shelf), ["own", "Nash1950"]);
        assert_eq!(shelf.missing, [folder.path("gone.bib")]);
        let open = [("refs.bib", "@book{new,title={New}}"), ("main.tex", "\\bibliography{refs}")];
        assert_eq!(keys(&folder.desk(Some("main.tex"), &open).shelf(None)), ["new"]);
        // A chapter by itself has what it names, from its own folder too.
        let one = folder.path("chapters/one.tex");
        let desk = folder.desk(None, &[("chapters/one.tex", "\\addbibresource{own.bib}")]);
        assert_eq!(keys(&desk.shelf(Some(&one))), ["own"]);
        assert_eq!(keys(&desk.shelf(Some(&folder.path("refs.bib")))), ["Nash1950"]);
    }

    #[test]
    fn a_work_says_what_it_is() {
        let work = &works(Path::new("a.bib"), NASH)[0];
        assert_eq!(work.said(), "Nash, Jr., John F. Equilibrium points in n-person games. 1950");
        assert_eq!((work.people.as_str(), work.venue.as_str(), work.kind.as_str()), ("Nash", "PNAS", "article"));
        assert_eq!(work.doi, "10.1073/pnas.36.1.48");
        assert_eq!(&NASH[work.place.clone()], "Nash1950");
        let text =
            "@misc{a,eprint={arXiv:1706.03762v1}}\n@misc{b,doi={10.48550/arXiv.1706.03762}}\n@misc{B,}\n@misc{a,}";
        let found = works(Path::new("a.bib"), text);
        assert_eq!((found[0].eprint.as_str(), found[1].eprint.as_str()), ("1706.03762v1", "1706.03762"));
        let trouble: Vec<_> = found.iter().map(|work| work.trouble).collect();
        let (again, capitals) = (Some(Trouble::Again), Some(Trouble::OnlyCapitals));
        assert_eq!(trouble, [again, capitals, capitals, again]);
    }

    #[test]
    fn typst_reads_its_own_format_and_several_files() {
        let yaml = "# mine\nharry:\n  type: Book\n  parent:\n    title: Series\n  title: \"Harry\"\n  author: [\"Rowling, J.\", \"Other, A.\"]\n  date: 1997-06\n  serial-number:\n    doi: 10.1/x\ntwo:\n  title: Two\n  author:\n    - Gauss, C.\n    - Euler, L.\n";
        let main = "#bibliography((\"refs.bib\", \"more.yml\"), style: \"ieee\")\n#include \"one.typ\"";
        let folder = Folder::of(&[("main.typ", main), ("one.typ", "@harry"), ("refs.bib", NASH), ("more.yml", yaml)]);
        let shelf = folder.desk(Some("main.typ"), &[]).shelf(None);
        assert_eq!(keys(&shelf), ["Nash1950", "harry", "two"]);
        let (_, harry) = shelf.find("harry")[0];
        assert_eq!(harry.said(), "Rowling, J. and Other, A. Harry. 1997");
        assert_eq!((harry.doi.as_str(), harry.people.as_str()), ("10.1/x", "Rowling and Other"));
        assert_eq!(shelf.find("two")[0].1.people, "Gauss and Euler");
    }

    #[test]
    fn the_citation_at_the_caret_is_found_in_both_languages() {
        let at = |kind, text: &str, word: &str| {
            let found = cited_at(kind, text, text.find(word)?)?;
            Some(found.keys.into_iter().map(|key| text[key].to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(at(Kind::Tex, "See \\cite[p. 2]{a,b}.", "p. 2").unwrap(), ["a", "b"]);
        assert_eq!(at(Kind::Tex, "See \\cite{a}.", "See"), None);
        assert_eq!(at(Kind::Typst, "See @nash[p. 2] and #cite(<b>)", "@nash").unwrap(), ["nash"]);
        assert_eq!(at(Kind::Typst, "See @nash[p. 2] and #cite(<b>)", "b>").unwrap(), ["b"]);
        assert_eq!(at(Kind::Other, "@nash", "nash"), None);
    }

    #[test]
    fn five_thousand_entries_are_read_in_a_moment() {
        let text: String = (0..5000).map(|n| NASH.replace("Nash1950", &format!("Nash{n}"))).collect();
        let known = Known::default();
        let first = std::time::Instant::now();
        assert_eq!(known.book(Path::new("a.bib"), &text).works.len(), 5000);
        let first = first.elapsed();
        let again = std::time::Instant::now();
        known.book(Path::new("a.bib"), &text);
        println!("{} KB: {first:?}, again {:?}", text.len() / 1024, again.elapsed());
        assert!(first.as_secs() < 5);
    }
}
