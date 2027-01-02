//! The papers of a project, and whatever else was handed to Lemma to read.
//!
//! Lemma finds them, looks for words in them and reads page after page. Which files those
//! are is settled by the [`Reach`] of a question: the project that it is about, the pages
//! that were typeset from it, and what the researcher attached. Nothing beside them is
//! ever told of, not even that it is there.
//!
//! All of it happens on this computer and only when somebody asks. A file is known by its
//! bytes. What was read of it is kept for a while, and forgotten when the bytes are others.

mod content;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use self::content::{Closed, Content, Form, LARGEST, Page, Picture, State as PageState, labels, tables};
use super::kept::encode;
use super::receipts::{Answer, Code, Turn};
use crate::arrange::Project;
use crate::files::ContentHash;
use crate::passage::floor_boundary;
use crate::project::{self, Kind};
use crate::research::library::Scope;
use crate::state::{PaperId, State, StateError};
use crate::tex::text::{PageText, Phrase};

/// What goes out at once, as the protocol has it.
const MOST_LISTED: usize = 200;
const MOST_MATCHES: usize = 40;
const MOST_ON_A_PAGE: usize = 3;
const MOST_UNREAD: usize = 50;
const MOST_PAGES: usize = 8;
const LARGEST_RESULT: usize = 110 * 1024;
/// A page with more text than this is cut, and says so.
const LARGEST_PAGE: usize = 40 * 1024;
/// How long one request reads before it says how far it came.
const PATIENCE: Duration = Duration::from_secs(6);
/// How many files of a project are looked at.
const MOST_WALKED: usize = 50_000;
/// What is kept: this many opened files, and this many bytes of what they say.
const MOST_OPEN: usize = 3;
const MOST_TEXT: usize = 48 << 20;
const MOST_KNOWN: usize = 4_000;

/// What the pages of a manuscript are called, behind its own name.
const BUILT: &str = " (typeset pages)";

/// Something that the researcher attached, as it was when it was sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Given {
    /// What Lemma calls it.
    pub document: String,
    pub name: String,
    pub path: PathBuf,
    pub hash: ContentHash,
}

/// Where a question may look.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    /// The project, by its name for Lemma.
    pub project: String,
    /// Its folder. A PDF that is read by itself has none, and its neighbours are not told of.
    pub root: Option<PathBuf>,
    pub active: Option<PathBuf>,
    pub main: Option<PathBuf>,
    pub given: Vec<Given>,
    /// Whether it may read a paper that the bibliography was linked to and that is elsewhere.
    pub beyond: bool,
}

impl Reach {
    /// Where a question may look for which this was said: its project, if it has one, and
    /// what it was given.
    pub fn of_turn(state: &State, turn: &Turn, root: Option<PathBuf>) -> Self {
        let apart = || state.apart().map(|(name, _)| name).unwrap_or_default();
        let project = turn.project.clone().unwrap_or_else(apart);
        Self {
            main: root.as_ref().zip(turn.main.as_ref()).map(|(root, main)| root.join(main)),
            active: None,
            given: turn.given.clone(),
            beyond: root.is_some() && is_beyond(state, &project),
            project,
            root,
        }
    }
}

/// Whether Lemma may read the papers of a project that are kept elsewhere.
pub fn is_beyond(state: &State, project: &str) -> bool {
    state.note(&format!("lemma papers {project}")).ok().flatten().as_deref() == Some("yes")
}

pub fn set_beyond(state: &State, project: &str, is_allowed: bool) -> Result<(), StateError> {
    state.set_note(&format!("lemma papers {project}"), if is_allowed { "yes" } else { "no" })
}

/// A file that a question may read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Found {
    document: String,
    name: String,
    path: PathBuf,
    role: &'static str,
    form: Form,
    /// The bytes it has to have. Otherwise it was replaced since it was attached.
    hash: Option<ContentHash>,
    cited_as: Option<String>,
    is_active: bool,
    is_main: bool,
    /// It is not in the project, and the bibliography leads to it.
    is_beyond: bool,
}

impl Found {
    /// Whether these are not the bytes that were meant. What was attached counts as it was, and
    /// so does a paper that is elsewhere, which may be read only because it was linked.
    fn is_replaced(&self, hash: ContentHash) -> bool {
        (self.role == ATTACHED || self.is_beyond) && self.hash.is_some_and(|meant| meant != hash)
    }
}

/// A file as its bytes are.
struct Known {
    hash: ContentHash,
    content: Mutex<Option<Arc<Content>>>,
    about: Result<About, Closed>,
    pages: Mutex<HashMap<usize, Arc<Page>>>,
}

struct About {
    pages: usize,
    labels: Vec<Option<String>>,
    title: Option<String>,
}

/// When a file was seen with which bytes.
struct Stamp {
    size: u64,
    written: Option<SystemTime>,
    hash: ContentHash,
}

/// What was read so far. One is enough for a whole process.
#[derive(Default)]
pub struct Papers {
    stamps: Mutex<HashMap<PathBuf, Stamp>>,
    /// The one used last is the last one.
    known: Mutex<Vec<Arc<Known>>>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn is_asked(tool: &str) -> bool {
    matches!(tool, "list_papers" | "search_papers" | "read_pages" | "view_page")
}

impl Papers {
    /// What the bytes of a file are now, without reading it again if nothing was written.
    pub fn hash(&self, path: &Path) -> Result<ContentHash, Closed> {
        let data = fs::metadata(path).map_err(|_| Closed::Damaged)?;
        if !data.is_file() {
            return Err(Closed::Unknown);
        }
        if data.len() > LARGEST {
            return Err(Closed::TooLarge);
        }
        let (size, written) = (data.len(), data.modified().ok());
        if let Some(stamp) = held(&self.stamps).get(path)
            && (stamp.size, stamp.written) == (size, written)
            && written.is_some()
        {
            return Ok(stamp.hash);
        }
        let hash = fs::File::open(path).and_then(|mut file| ContentHash::of_all(&mut file));
        let hash = hash.map_err(|_| Closed::Damaged)?;
        let mut stamps = held(&self.stamps);
        if stamps.len() > MOST_KNOWN {
            stamps.clear();
        }
        stamps.insert(path.to_path_buf(), Stamp { size, written, hash });
        Ok(hash)
    }

    fn find(&self, hash: ContentHash) -> Option<Arc<Known>> {
        let mut known = held(&self.known);
        let at = known.iter().rposition(|one| one.hash == hash)?;
        let one = known.remove(at);
        known.push(one.clone());
        Some(one)
    }

    fn open(&self, path: &Path, form: Form) -> Result<Arc<Known>, Closed> {
        let hash = self.hash(path)?;
        if let Some(known) = self.find(hash) {
            return Ok(known);
        }
        // That it cannot be read just now is nothing to remember. What is in it is.
        let bytes = read_as(path, hash)?;
        let (about, content) = match Content::read(form, bytes) {
            Ok(content) => {
                let about = About { pages: content.pages(), labels: content.labels(), title: content.title() };
                (Ok(about), Some(Arc::new(content)))
            }
            Err(closed) => (Err(closed), None),
        };
        let one = Arc::new(Known { hash, content: Mutex::new(content), about, pages: Mutex::default() });
        held(&self.known).push(one.clone());
        self.tidy();
        Ok(one)
    }

    /// Let go of what was not used for longest.
    fn tidy(&self) {
        let mut known = held(&self.known);
        let (mut open, mut text) = (0, 0);
        for one in known.iter().rev() {
            let mut content = held(&one.content);
            open += usize::from(content.is_some());
            if open > MOST_OPEN {
                *content = None;
            }
            let mut pages = held(&one.pages);
            text += pages.values().map(|page| page.text.len()).sum::<usize>();
            if text > MOST_TEXT {
                pages.clear();
            }
        }
        let extra = known.len().saturating_sub(MOST_KNOWN);
        known.drain(..extra);
    }

    fn content(&self, one: &Known, path: &Path, form: Form) -> Option<Arc<Content>> {
        let mut content = held(&one.content);
        if content.is_none() {
            let bytes = read_as(path, one.hash).ok()?;
            *content = Content::read(form, bytes).ok().map(Arc::new);
        }
        content.clone()
    }

    /// The text of a page, counted from 0.
    fn page(&self, one: &Known, path: &Path, form: Form, index: usize) -> Option<Arc<Page>> {
        if let Some(page) = held(&one.pages).get(&index) {
            return Some(page.clone());
        }
        let page = Arc::new(self.content(one, path, form)?.page(index));
        held(&one.pages).insert(index, page.clone());
        Some(page)
    }

    /// What a file says of itself, for the card that stands for it: its pages and its title,
    /// or why it cannot be read.
    pub fn look(&self, path: &Path) -> Result<(usize, Option<String>), Closed> {
        let known = self.open(path, Form::of(path))?;
        known.about.as_ref().map(|about| (about.pages, about.title.clone())).map_err(|closed| *closed)
    }

    /// How a text or a table begins, up to so many bytes.
    pub fn start(&self, path: &Path, most: usize) -> Option<String> {
        let form = Form::of(path);
        let known = self.open(path, form).ok()?;
        let mut start = String::new();
        for index in 0..known.about.as_ref().ok()?.pages {
            if start.len() >= most {
                break;
            }
            start.push_str(&self.page(&known, path, form, index)?.text);
        }
        start.truncate(floor_boundary(&start, most));
        Some(start)
    }

    /// Whether a page says these words now. `None` if nobody can tell.
    pub fn says(&self, path: &Path, index: usize, words: &str) -> Option<bool> {
        let form = Form::of(path);
        let known = self.open(path, form).ok()?;
        let page = self.page(&known, path, form, index)?;
        let phrase = Phrase::of(words)?;
        (page.state == PageState::Text).then(|| !PageText::of_text(&page.text).find(&phrase).is_empty())
    }

    /// Answer a request. `stop` is asked before each page.
    pub fn answer(&self, state: &State, reach: &Reach, tool: &str, asked: &Value, stop: &dyn Fn() -> bool) -> Answer {
        let text = |name: &str| asked.get(name).and_then(Value::as_str).unwrap_or_default();
        let number = |name: &str| asked.get(name).and_then(Value::as_u64).and_then(|one| usize::try_from(one).ok());
        let answer = match tool {
            "list_papers" => self.list(state, reach, text("after"), stop),
            "search_papers" => self.search(state, reach, (text("query"), text("document"), text("after")), stop),
            "read_pages" => {
                let first = number("first").unwrap_or(1);
                let pages = (first, number("last").unwrap_or(first));
                self.read(state, reach, text("document"), text("revision"), pages)
            }
            "view_page" => {
                let part = ["left", "top", "right", "bottom"].map(|name| asked.get(name).and_then(Value::as_f64));
                let part = [(part[0], 0.0), (part[1], 0.0), (part[2], 100.0), (part[3], 100.0)];
                let part = part.map(|(given, usual)| given.unwrap_or(usual));
                self.view(state, reach, (text("document"), text("revision")), number("page").unwrap_or(1), part)
            }
            _ => Err(Code::Unsupported),
        };
        match answer {
            _ if stop() => Answer::refused(Code::Cancelled),
            Ok(result) => Answer::completed(result),
            Err(code) => Answer::refused(code),
        }
    }

    fn list(&self, state: &State, reach: &Reach, after: &str, stop: &dyn Fn() -> bool) -> Result<Value, Code> {
        let found = reach.all(state, stop);
        let from = match after {
            "" => 0,
            after => found.iter().position(|one| one.document == after).ok_or(Code::Invalid)? + 1,
        };
        let begun = Instant::now();
        let (mut papers, mut size, mut next) = (Vec::new(), 0, None);
        for one in &found[from..] {
            if stop() {
                return Err(Code::Cancelled);
            }
            let mut told = json!({ "document": one.document, "name": one.name, "role": one.role });
            // What nobody has looked into so far is still on the list.
            let known = (begun.elapsed() < PATIENCE).then(|| self.open(&one.path, one.form));
            let (word, about) = match &known {
                None => ("unread", None),
                Some(Err(closed)) => (closed.word(), None),
                // Nobody has read what is there now, and to read it is refused.
                Some(Ok(known)) if one.is_replaced(known.hash) => ("unread", None),
                Some(Ok(known)) => match &known.about {
                    Ok(about) => ("ready", Some((about, known.hash))),
                    Err(closed) => (closed.word(), None),
                },
            };
            told["state"] = word.into();
            if let Some((about, _)) = about {
                told["pages"] = about.pages.into();
                if let Some(title) = &about.title {
                    told["title"] = title.as_str().into();
                }
            }
            // An entry was linked to these bytes, and to no others.
            let is_linked = about.is_some_and(|(_, hash)| one.hash.is_none_or(|linked| linked == hash));
            if let (Some(cited), true) = (&one.cited_as, is_linked) {
                told["cited_as"] = cited.as_str().into();
            }
            for (name, holds) in [("active", one.is_active), ("main", one.is_main)] {
                if holds {
                    told[name] = true.into();
                }
            }
            size += told.to_string().len() + 1;
            if papers.len() >= MOST_LISTED || size > LARGEST_RESULT {
                next = papers.last().map(|last: &Value| last["document"].clone());
                break;
            }
            papers.push(told);
        }
        let mut result = json!({ "papers": papers });
        if let Some(next) = next {
            result["next"] = next;
        }
        Ok(result)
    }

    fn search(
        &self,
        state: &State,
        reach: &Reach,
        (query, document, after): (&str, &str, &str),
        stop: &dyn Fn() -> bool,
    ) -> Result<Value, Code> {
        let phrase = Phrase::of(query).ok_or(Code::Invalid)?;
        let words: Vec<Phrase> = query.split_whitespace().filter_map(Phrase::of).collect();
        let found = match document {
            "" => reach.all(state, stop).into_iter().filter(|one| one.form != Form::Picture).collect(),
            document => vec![reach.find(state, document)?],
        };
        let (from, first) = match after.rsplit_once('/') {
            None if after.is_empty() => (0, 0),
            None => return Err(Code::Invalid),
            Some((document, page)) => {
                let from = found.iter().position(|one| one.document == document).ok_or(Code::Invalid)?;
                (from, page.parse().map_err(|_| Code::Invalid)?)
            }
        };
        let begun = Instant::now();
        // Pages with all the words, for when nobody wrote them next to each other.
        let (mut matches, mut loose, mut unread) = (Vec::new(), Vec::new(), Vec::new());
        let (mut searched, mut size, mut next) = (0, 0, None);
        'papers: for (at, one) in found.iter().enumerate().skip(from) {
            let name = |why: &str| json!({ "document": one.document, "name": one.name, "why": why });
            let known = match self.open(&one.path, one.form) {
                Ok(known) if one.is_replaced(known.hash) => {
                    unread.push(name("replaced"));
                    continue;
                }
                Ok(known) => known,
                Err(closed) => {
                    unread.push(name(closed.word()));
                    continue;
                }
            };
            let about = match &known.about {
                Ok(about) => about,
                Err(closed) => {
                    unread.push(name(closed.word()));
                    continue;
                }
            };
            searched += 1;
            let mut poor = Vec::new();
            for index in if at == from { first } else { 0 }..about.pages {
                if stop() {
                    return Err(Code::Cancelled);
                }
                if begun.elapsed() > PATIENCE || matches.len() >= MOST_MATCHES || size > LARGEST_RESULT / 2 {
                    next = Some(format!("{}/{index}", one.document));
                    break 'papers;
                }
                let Some(page) = self.page(&known, &one.path, one.form, index) else {
                    poor.push((index, "damaged"));
                    continue;
                };
                if !matches!(page.state, PageState::Text | PageState::Blank) {
                    poor.push((index, page.state.word()));
                }
                let text = PageText::of_text(&page.text);
                let told = |at: usize| {
                    let mut told = json!({
                        "document": one.document, "name": one.name, "revision": known.hash.to_string(),
                        "page": index + 1, "text": around(&page.text, at),
                    });
                    if let Some(label) = about.labels.get(index).and_then(Option::as_deref) {
                        told["label"] = label.into();
                    }
                    told
                };
                let exact = text.find(&phrase);
                for place in exact.iter().take(MOST_ON_A_PAGE.min(MOST_MATCHES - matches.len())) {
                    let told = told(place.start);
                    size += told.to_string().len();
                    matches.push(told);
                }
                if exact.is_empty() && words.len() > 1 && loose.len() < MOST_MATCHES {
                    let places: Option<Vec<usize>> =
                        words.iter().map(|word| text.find(word).first().map(|place| place.start)).collect();
                    // The longest word says most about what was meant.
                    let longest = query.split_whitespace().enumerate().max_by_key(|(_, word)| word.len());
                    if let (Some(places), Some((longest, _))) = (places, longest) {
                        loose.push(told(places.get(longest).copied().unwrap_or_default()));
                    }
                }
            }
            self.tidy();
            // A paper that was scanned is one thing to say, not one for each page.
            match poor.as_slice() {
                [] => {}
                [(_, why), ..] if poor.len() == about.pages => unread.push(name(why)),
                some => unread.extend(some.iter().take(5).map(|(index, why)| {
                    let mut told = name(why);
                    told["page"] = (index + 1).into();
                    told
                })),
            }
        }
        if matches.is_empty() {
            matches = loose;
        }
        unread.truncate(MOST_UNREAD);
        let mut result = json!({ "matches": matches, "searched": searched });
        if !unread.is_empty() {
            result["unread"] = unread.into();
        }
        if let Some(next) = next {
            result["next"] = next.into();
        }
        Ok(super::desk::shortened(result, &["matches", "unread"]))
    }

    /// A document of this question in the state that is asked for.
    fn opened(
        &self,
        state: &State,
        reach: &Reach,
        document: &str,
        revision: &str,
    ) -> Result<(Found, Arc<Known>), Code> {
        let one = reach.find(state, document)?;
        let known = self.open(&one.path, one.form).map_err(|closed| match closed {
            Closed::TooLarge => Code::TooLarge,
            Closed::Unknown => Code::Unsupported,
            _ => Code::Unavailable,
        })?;
        // What was read before is not what is there now.
        if one.is_replaced(known.hash) || (!revision.is_empty() && revision != known.hash.to_string()) {
            return Err(Code::Outdated);
        }
        match &known.about {
            Ok(_) => Ok((one, known)),
            Err(Closed::TooLarge) => Err(Code::TooLarge),
            Err(_) => Err(Code::Unsupported),
        }
    }

    fn read(
        &self,
        state: &State,
        reach: &Reach,
        document: &str,
        revision: &str,
        (first, last): (usize, usize),
    ) -> Result<Value, Code> {
        let (one, known) = self.opened(state, reach, document, revision)?;
        let about = known.about.as_ref().map_err(|_| Code::Unsupported)?;
        if first == 0 || first > about.pages || last < first {
            return Err(Code::Invalid);
        }
        let (mut pages, mut size) = (Vec::new(), 0);
        for index in (first - 1..last.min(about.pages)).take(MOST_PAGES) {
            let page = self.page(&known, &one.path, one.form, index);
            let page = page.unwrap_or_else(|| Page { state: PageState::Damaged, text: String::new() }.into());
            let mut told = json!({ "page": index + 1, "state": page.state.word() });
            if let Some(label) = about.labels.get(index).and_then(Option::as_deref) {
                told["label"] = label.into();
            }
            if !page.text.is_empty() {
                let end = floor_boundary(&page.text, LARGEST_PAGE);
                told["text"] = page.text[..end].into();
                if end < page.text.len() {
                    told["more"] = true.into();
                }
            }
            size += told.to_string().len();
            // The pages behind it are asked for next.
            if size > LARGEST_RESULT && !pages.is_empty() {
                break;
            }
            pages.push(told);
        }
        self.tidy();
        Ok(json!({
            "document": one.document, "name": one.name, "revision": known.hash.to_string(), "total": about.pages,
            "pages": pages,
        }))
    }

    fn view(
        &self,
        state: &State,
        reach: &Reach,
        (document, revision): (&str, &str),
        page: usize,
        part: [f64; 4],
    ) -> Result<Value, Code> {
        let (one, known) = self.opened(state, reach, document, revision)?;
        let pages = known.about.as_ref().map_or(0, |about| about.pages);
        let is_part = part.iter().all(|one| (0.0..=100.0).contains(one)) && part[0] < part[2] && part[1] < part[3];
        if page == 0 || page > pages || !is_part {
            return Err(Code::Invalid);
        }
        if !matches!(one.form, Form::Pdf | Form::Picture) {
            return Err(Code::Unsupported);
        }
        let content = self.content(&known, &one.path, one.form).ok_or(Code::Unavailable)?;
        let picture = content.picture(page - 1, part).ok_or(Code::Unavailable)?;
        self.tidy();
        Ok(json!({
            "document": one.document, "name": one.name, "revision": known.hash.to_string(), "page": page,
            "width": picture.width, "height": picture.height,
            "image": {
                "media": picture.media, "sha256": ContentHash::of(&picture.bytes).to_string(),
                "bytes": picture.bytes.len(), "data": encode(&picture.bytes),
            },
        }))
    }
}

/// The bytes of a file, if they are those that were counted on.
fn read_as(path: &Path, hash: ContentHash) -> Result<Vec<u8>, Closed> {
    let bytes = fs::read(path).map_err(|_| Closed::Damaged)?;
    if ContentHash::of(&bytes) == hash { Ok(bytes) } else { Err(Closed::Damaged) }
}

/// The words around a place in a text, as they stand there.
fn around(text: &str, at: usize) -> String {
    const BEFORE: usize = 160;
    const AFTER: usize = 320;
    let from = floor_boundary(text, at.saturating_sub(BEFORE));
    let to = floor_boundary(text, at + AFTER);
    let gap = text[from..at].char_indices().find(|(_, letter)| letter.is_whitespace());
    let from = match gap {
        Some((gap, letter)) if from > 0 => from + gap + letter.len_utf8(),
        _ => from,
    };
    let to = if to == text.len() { to } else { text[at..to].rfind(char::is_whitespace).map_or(to, |gap| at + gap) };
    text[from..to.max(from)].trim().to_owned()
}

const ATTACHED: &str = "attachment";

impl Reach {
    /// Everything a question may read: what was attached, then what the researcher has before
    /// them, then the papers, and the pictures last.
    fn all(&self, state: &State, stop: &dyn Fn() -> bool) -> Vec<Found> {
        let mut found: Vec<Found> = self.given.iter().map(attached).collect();
        let Some(root) = &self.root else { return found };
        let cited = self.cited(state);
        found.extend(self.built(state));
        let entries = project::walk(root, MOST_WALKED, stop);
        // A PDF beside the manuscript it has its name from, or in a folder there, was typeset from it.
        let stem = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let manuscripts: HashSet<(PathBuf, String)> = entries
            .iter()
            .filter(|entry| entry.kind.is_manuscript())
            .filter_map(|entry| Some((entry.path.parent()?.to_path_buf(), stem(&entry.path))))
            .collect();
        for entry in entries {
            let form = Form::of(&entry.path);
            if !matches!(form, Form::Pdf | Form::Picture) || entry.is_folder() || entry.kind == Kind::Link {
                continue;
            }
            let Some(document) = self.name(state, &entry.path) else { continue };
            let folder = entry.path.parent();
            let is_output = [folder, folder.and_then(Path::parent)]
                .into_iter()
                .flatten()
                .any(|folder| manuscripts.contains(&(folder.to_path_buf(), stem(&entry.path))));
            let (hash, cited_as) = cited.get(&PaperId::of(&entry.path).key).cloned().unzip();
            found.push(Found {
                document,
                name: project::relative(root, &entry.path),
                role: match form {
                    Form::Picture => "picture",
                    _ if is_output && cited_as.is_none() => "output",
                    _ => "paper",
                },
                is_active: self.is_active(&entry.path),
                is_main: false,
                is_beyond: false,
                path: entry.path,
                form,
                hash,
                cited_as,
            });
        }
        if self.beyond {
            found.extend(self.elsewhere(state));
        }
        let given: HashSet<PathBuf> = self.given.iter().map(|one| one.path.clone()).collect();
        found.retain(|one| one.role == ATTACHED || !given.contains(&one.path));
        found.sort_by_key(|one| {
            let role = ["attachment", "paper", "output", "picture"].iter().position(|role| *role == one.role);
            (one.role != ATTACHED, !one.is_active, role)
        });
        found
    }

    fn is_active(&self, path: &Path) -> bool {
        self.active.as_ref().is_some_and(|active| PaperId::of(active) == PaperId::of(path))
    }

    /// The name of a file in the project, if it is one that Lemma may see.
    fn name(&self, state: &State, path: &Path) -> Option<String> {
        let name = project::relative(self.root.as_deref()?, path);
        let is_hidden = name.split('/').any(|part| part.starts_with('.')) || project::is_hidden(&name);
        if is_hidden || name.len() > 400 {
            return None;
        }
        state.document_name(&self.project, &name).ok()
    }

    /// The pages that were typeset last from the main document.
    fn built(&self, state: &State) -> Option<Found> {
        let (root, main) = (self.root.as_deref()?, self.main.as_deref()?);
        let path = built_from(state, main)?;
        let name = project::relative(root, main);
        Some(Found {
            document: state.document_name(&self.project, &format!("{name}/{BUILT}")).ok()?,
            name: format!("{name}{BUILT}"),
            path,
            role: "output",
            form: Form::Pdf,
            hash: None,
            cited_as: None,
            is_active: self.is_active(main),
            is_main: true,
            is_beyond: false,
        })
    }

    /// The PDFs that entries of the bibliography were linked to, by their paths, with the
    /// bytes they had and the keys.
    fn cited(&self, state: &State) -> HashMap<String, (ContentHash, String)> {
        let mut cited: HashMap<String, (ContentHash, String)> = HashMap::new();
        for (key, link) in self.links(state) {
            let entry = cited.entry(PaperId::of(&link.paper.path).key).or_insert((link.paper.hash, String::new()));
            if !entry.1.is_empty() {
                entry.1.push_str(", ");
            }
            entry.1.push_str(&key);
        }
        cited
    }

    fn links(&self, state: &State) -> Vec<(String, crate::research::library::Link)> {
        let Some(root) = &self.root else { return Vec::new() };
        let library = state.library().ok();
        library.and_then(|library| library.citations(&Scope::project(root)).ok()).unwrap_or_default()
    }

    /// Papers that the bibliography leads to outside of the project.
    fn elsewhere(&self, state: &State) -> Vec<Found> {
        let Some(root) = self.root.clone() else { return Vec::new() };
        let mut found: Vec<Found> = Vec::new();
        for (key, link) in self.links(state) {
            let path = link.paper.path;
            if project::is_within(&root, &path) || Form::of(&path) != Form::Pdf || !path.is_file() {
                continue;
            }
            if let Some(known) = found.iter_mut().find(|one| one.path == path) {
                let keys = known.cited_as.get_or_insert_default();
                keys.push_str(", ");
                keys.push_str(&key);
                continue;
            }
            let Ok(document) = state.document_name(&self.project, &path.to_string_lossy()) else { continue };
            found.push(Found {
                document,
                name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                is_active: self.is_active(&path),
                path,
                role: "paper",
                form: Form::Pdf,
                hash: Some(link.paper.hash),
                cited_as: Some(key),
                is_main: false,
                is_beyond: true,
            });
        }
        found
    }

    /// The file that a name stands for, if this question may read it.
    fn find(&self, state: &State, document: &str) -> Result<Found, Code> {
        if let Some(given) = self.given.iter().find(|one| one.document == document) {
            return Ok(attached(given));
        }
        let root = self.root.as_deref().ok_or(Code::NotFound)?;
        let name = state.document_path(&self.project, document).map_err(|_| Code::Unavailable)?;
        let name = name.ok_or(Code::NotFound)?;
        if name.ends_with(BUILT) {
            return self.built(state).filter(|built| built.document == document).ok_or(Code::NotFound);
        }
        let path = root.join(&name);
        if !project::is_within(root, &path) {
            let allowed = if self.beyond { self.elsewhere(state) } else { Vec::new() };
            return allowed.into_iter().find(|one| one.document == document).ok_or(Code::NotAllowed);
        }
        match (Project { root }).check_plain(&path) {
            Ok(()) => {}
            Err(crate::arrange::ArrangeError::Gone(_)) => return Err(Code::NotFound),
            Err(_) => return Err(Code::NotAllowed),
        }
        let form = Form::of(&path);
        if !matches!(form, Form::Pdf | Form::Picture) {
            return Err(Code::Unsupported);
        }
        let role = if form == Form::Picture { "picture" } else { "paper" };
        let is_active = self.is_active(&path);
        Ok(Found {
            document: document.to_owned(),
            name,
            path,
            role,
            form,
            hash: None,
            cited_as: None,
            is_active,
            is_main: false,
            is_beyond: false,
        })
    }

    /// Whether these are the pages of the manuscript, as they were typeset last.
    pub fn is_typeset(&self, state: &State, document: &str) -> bool {
        self.built(state).is_some_and(|built| built.document == document)
    }

    /// Where a document is that was named in an answer, for whoever wants to see it.
    pub fn path(&self, state: &State, document: &str) -> Option<PathBuf> {
        self.find(state, document).ok().map(|one| one.path)
    }
}

fn attached(given: &Given) -> Found {
    Found {
        document: given.document.clone(),
        name: given.name.clone(),
        form: Form::of(Path::new(&given.name)),
        path: given.path.clone(),
        role: ATTACHED,
        hash: Some(given.hash),
        cited_as: None,
        is_active: false,
        is_main: false,
        is_beyond: false,
    }
}

/// Where the pages are that were typeset last from a manuscript.
pub fn built_from(state: &State, main: &Path) -> Option<PathBuf> {
    let folder = state.good_output(&PaperId::of(main));
    let named = folder.join(main.file_stem()?).with_extension("pdf");
    if named.is_file() {
        return Some(named);
    }
    let all = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    all.into_iter().find(|path| path.extension().is_some_and(|end| end == "pdf"))
}

#[cfg(test)]
mod tests;
