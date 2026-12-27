//! A list of places in the sources, to go to one of them: where a label is
//! used, which of several definitions is meant, what the paper consists of, and
//! where some text is in the project. It goes when a place is chosen, and leaves
//! nothing behind.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use exposition_workspace::lean::positions::{Lines, Position, Span};
use exposition_workspace::project;
use exposition_workspace::search::{self, Search, Wanted};
use exposition_workspace::texlab::session::Place;
use floem::prelude::*;
use floem::views::PlaceholderTextClass;
use floem::{AnyView, ViewId};

use crate::finder::choice;
use crate::over::{Over, sheet};
use crate::reader::is_same;
use crate::shell::Shell;
use crate::source::SourceView;
use crate::theme::{self, StyleExt};
use crate::widgets::{Rows, icon, maybe, quiet_scroll, spacer, text};

const ROW: f64 = 44.0;
const HEADING: f64 = 28.0;
const SHOWN: f64 = 9.0;
/// How much of a long line is read, and how much of that before the name.
const EXCERPT: usize = 180;
const BEFORE: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Hit {
    place: Place,
    /// What is there, to be sure of it when it is gone to.
    found: String,
    /// The line it is in.
    excerpt: String,
    /// The file and the line, as they are shown.
    file: String,
    note: String,
    /// How far in it stands, in an outline.
    depth: usize,
}

impl Hit {
    pub fn new(place: Place, text: &str, range: Range<usize>, file: String, note: impl Into<String>) -> Self {
        let start = text[..range.start].rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        let from = start + (line.len() - line.trim_start().len());
        // A paragraph can be one line.
        let from = from.max(text.ceil_char_boundary(range.start.saturating_sub(BEFORE).max(from)));
        let to = text.floor_char_boundary((from + EXCERPT).min(start + line.len())).max(from);
        let cut = |is_cut: bool| if is_cut { "…" } else { "" };
        let is_cut = from > start + (line.len() - line.trim_start().len());
        let excerpt = format!("{}{}{}", cut(is_cut), text[from..to].trim_end(), cut(to < start + line.len()));
        let file = format!("{file}:{}", place.span.start.line + 1);
        Self { found: text[range].to_owned(), place, excerpt, file, note: note.into(), depth: 0 }
    }

    /// A heading or a named result, with the key of its label.
    pub fn heading(place: Place, found: String, name: String, key: Option<String>, file: &str, depth: usize) -> Self {
        let file = format!("{file}:{}", place.span.start.line + 1);
        Self { found, place, excerpt: name, file, note: key.unwrap_or_default(), depth }
    }

    /// Whether it is in this file, and no further down than a line of it.
    pub fn is_above(&self, file: &Path, line: usize) -> bool {
        is_same(&self.place.file, file) && self.place.span.start.line as usize <= line
    }

    fn fits(&self, words: &[String]) -> bool {
        let (excerpt, file) = (self.excerpt.to_lowercase(), self.file.to_lowercase());
        let note = self.note.to_lowercase();
        words.iter().all(|word| excerpt.contains(word) || file.contains(word) || note.contains(word))
    }
}

/// What the list is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// Lines of the sources, which what is typed narrows down.
    Lines,
    Outline,
    /// What is typed is looked for in the project.
    Search,
    /// What is typed is a line of the file in front.
    Number,
}

pub struct Places {
    purpose: Purpose,
    title: String,
    query: RwSignal<String>,
    is_case_sensitive: RwSignal<bool>,
    results: Memo<Rc<Vec<Hit>>>,
    chosen: RwSignal<usize>,
    /// What there is to say besides.
    said: RwSignal<String>,
}

impl Places {
    fn new(scope: Scope, purpose: Purpose, title: String, all: RwSignal<Rc<Vec<Hit>>>) -> Rc<Self> {
        let query = scope.create_rw_signal(String::new());
        let results = scope.create_memo(move |_| {
            if purpose == Purpose::Search {
                return all.get();
            }
            let words: Vec<String> = query.get().to_lowercase().split_whitespace().map(str::to_owned).collect();
            Rc::new(all.with(|all| all.iter().filter(|hit| hit.fits(&words)).cloned().collect::<Vec<_>>()))
        });
        let chosen = scope.create_rw_signal(0);
        scope.create_effect(move |before: Option<()>| {
            query.track();
            if before.is_some() {
                chosen.set(0);
            }
        });
        let (is_case_sensitive, said) = (scope.create_rw_signal(false), scope.create_rw_signal(String::new()));
        Rc::new(Self { purpose, title, query, is_case_sensitive, results, chosen, said })
    }
}

/// No more places than this are listed. Whoever finds as many looks for
/// something more particular.
const MOST: usize = 500;
/// How long typing rests before a project is read.
const TYPING: Duration = Duration::from_millis(120);

impl Shell {
    fn list(self: &Rc<Self>, purpose: Purpose, title: String, hits: Rc<Vec<Hit>>) -> Rc<Places> {
        let scope = self.scope.create_child();
        let places = Places::new(scope, purpose, title, scope.create_rw_signal(hits));
        self.show_over(Over::Places(places.clone()));
        places
    }

    pub fn show_places(self: &Rc<Self>, title: String, hits: Rc<Vec<Hit>>) {
        self.list(Purpose::Lines, title, hits);
    }

    /// Show what the paper consists of, with the place of the caret chosen.
    pub fn show_outline(self: &Rc<Self>, title: String, hits: Vec<Hit>, at: usize) {
        self.list(Purpose::Outline, title, Rc::new(hits)).chosen.set(at);
    }

    /// Ask for a line of the source in front.
    pub fn ask_for_line(self: &Rc<Self>, source: &Rc<SourceView>) {
        let count = source.file.text().matches('\n').count() + 1;
        let places = self.list(Purpose::Number, format!("Go to line, 1 to {count}"), Rc::default());
        let query = places.query;
        let said = places.said;
        self.scope.create_child().create_effect(move |_| {
            let typed = query.get();
            let is_line = typed.trim().is_empty() || line_number(&typed, count).is_some();
            said.set(if is_line { String::new() } else { format!("There are lines 1 to {count}.") });
        });
    }

    /// Look for text in every source and note of the project. Nothing is changed
    /// by it.
    pub fn search_project(self: &Rc<Self>) {
        let Some(root) = self.folder.get_untracked() else { return };
        let scope = self.scope.create_child();
        let all = scope.create_rw_signal(Rc::default());
        let places = Places::new(scope, Purpose::Search, "Find in the project".into(), all);
        let turn = Arc::new(AtomicU64::new(0));
        let (query, is_case_sensitive, said) = (places.query, places.is_case_sensitive, places.said);
        let shell = Rc::downgrade(self);
        let over = self.over;
        scope.create_effect(move |_| {
            let wanted = Wanted { text: query.get(), is_case_sensitive: is_case_sensitive.get(), ..Wanted::default() };
            // Without the list, nobody waits for what is still being read.
            over.track();
            let mine = turn.fetch_add(1, Ordering::Relaxed) + 1;
            let is_open = over.with_untracked(|over| matches!(over, Some(Over::Places(open)) if open.query == query));
            let search = Search::of(&wanted).ok().flatten().filter(|_| is_open);
            let (Some(search), Some(shell)) = (search, shell.upgrade()) else {
                said.set(String::new());
                return all.set(Rc::default());
            };
            let (root, turn) = (root.clone(), turn.clone());
            Timer::after(TYPING, move || {
                if turn.load(Ordering::Relaxed) != mine {
                    return;
                }
                let texts = Effect::untrack(|| shell.open_texts());
                let still = turn.clone();
                let found = shell.scope.create_sender(move |(hits, status): (Vec<Hit>, String)| {
                    if still.load(Ordering::Relaxed) == mine {
                        said.set(status);
                        all.set(Rc::new(hits));
                    }
                });
                std::thread::spawn(move || {
                    let give_up = || turn.load(Ordering::Relaxed) != mine;
                    let (hits, status) = search_in(&root, &search, &texts, give_up);
                    if !give_up() {
                        found((hits, status));
                    }
                });
            });
        });
        self.show_over(Over::Places(places));
    }

    /// Every open file as it is on the screen.
    fn open_texts(&self) -> Vec<(PathBuf, String)> {
        let sources = self.sources.list.with(|all| all.iter().map(|one| one.file.clone()).collect::<Vec<_>>());
        let lean = self.lean.files.with(|all| all.iter().map(|one| one.file.clone()).collect::<Vec<_>>());
        sources.into_iter().chain(lean).map(|file| (file.path(), file.text())).collect()
    }
}

fn search_in(
    root: &Path,
    search: &Search,
    texts: &[(PathBuf, String)],
    give_up: impl Fn() -> bool,
) -> (Vec<Hit>, String) {
    let (mut hits, mut files, mut is_cut) = (Vec::new(), 0, false);
    let open = |path: &Path| texts.iter().find(|(open, _)| is_same(open, path)).map(|(_, text)| text.clone());
    let extent = search::each_text(root, open, give_up, |path, text| {
        let mut matches = search.matches(text).peekable();
        if matches.peek().is_none() {
            return true;
        }
        files += 1;
        let (name, lines) = (project::relative(root, path), Lines::of(text));
        for range in matches {
            if hits.len() == MOST {
                is_cut = true;
                return false;
            }
            let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
            hits.push(Hit::new(Place { file: path.to_path_buf(), span }, text, range, name.clone(), ""));
        }
        true
    });
    let mut status = match (hits.len(), files) {
        (0, _) => "Nothing found.".to_owned(),
        (_, _) if is_cut => format!("The first {MOST} places. There are more."),
        (_, 1) => "In 1 file.".to_owned(),
        (_, files) => format!("In {files} files."),
    };
    if extent.skipped > 0 {
        status.push_str(&format!(
            " {} could not be read.",
            if extent.skipped == 1 { "1 file".into() } else { format!("{} files", extent.skipped) }
        ));
    }
    (hits, status)
}

fn line_number(typed: &str, count: usize) -> Option<usize> {
    typed.trim().parse().ok().filter(|line| (1..=count).contains(line))
}

impl Places {
    pub fn key(self: &Rc<Self>, shell: &Rc<Shell>, key: NamedKey) -> bool {
        let last = self.results.with_untracked(|results| results.len().saturating_sub(1));
        let at = self.chosen.get_untracked();
        match key {
            NamedKey::Enter if self.purpose == Purpose::Number => self.go_to_number(shell),
            NamedKey::ArrowDown => self.chosen.set(if at >= last { 0 } else { at + 1 }),
            NamedKey::ArrowUp => self.chosen.set(if at == 0 { last } else { at - 1 }),
            NamedKey::PageDown => self.chosen.set((at + 8).min(last)),
            NamedKey::PageUp => self.chosen.set(at.saturating_sub(8)),
            NamedKey::Enter => self.choose(shell, at),
            _ => return false,
        }
        true
    }

    fn go_to_number(&self, shell: &Rc<Shell>) {
        let Some(source) = Effect::untrack(|| shell.front_source()) else { return };
        let text = source.file.text();
        let count = text.matches('\n').count() + 1;
        let Some(line) = line_number(&self.query.get_untracked(), count) else { return };
        shell.close_over();
        let start = Position { line: line as u32 - 1, character: 0 };
        let lines = Lines::of(&text);
        let from = lines.offset(start);
        let end = lines.position(from + text[from..].lines().next().unwrap_or_default().len());
        shell.go_to(&Place { file: source.file.path(), span: Span { start, end } });
    }

    fn choose(&self, shell: &Rc<Shell>, at: usize) {
        let Some(hit) = self.results.with_untracked(|results| results.get(at).cloned()) else { return };
        shell.close_over();
        // The file may have been written since the list was made.
        let open = Effect::untrack(|| shell.open_texts());
        let open = open.into_iter().find(|(path, _)| is_same(path, &hit.place.file)).map(|(_, text)| text);
        let text = open.or_else(|| Some(exposition_workspace::files::load(&hit.place.file).ok()?.text));
        let is_there = text.is_some_and(|text| text.get(Lines::of(&text).range(hit.place.span)) == Some(&hit.found));
        match is_there {
            true => shell.go_to(&hit.place),
            false => shell.say(format!("{} has changed since. Look again to find it.", hit.file)),
        }
    }
}

pub fn view(shell: &Rc<Shell>, places: &Rc<Places>) -> impl IntoView + use<> {
    let input = TextInput::new(places.query);
    let id: ViewId = input.id();
    Timer::next_frame(move || id.request_focus());
    let input = input.placeholder(places.title.clone()).accessible_label(places.title.clone()).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .height(30.0)
            .items_center()
            .font_size(14.0)
            .color(theme::text())
            .keyboard_navigable()
            .class(PlaceholderTextClass, |s| s.color(theme::muted()))
    });
    let (results, chosen, said, purpose) = (places.results, places.chosen, places.said, places.purpose);
    let row_height = if purpose == Purpose::Outline { HEADING } else { ROW };
    let count = text(move || match results.with(|results| results.len()) {
        0 => String::new(),
        count => count.to_string(),
    })
    .style(|s| s.color(theme::subtle()).font_size(12.0).flex_shrink(0.0));
    let case = (purpose == Purpose::Search).then(|| choice("Aa", "Match case", places.is_case_sensitive));
    let field = Stack::horizontal()
        .children((icon(icon::SEARCH, 15.0, theme::subtle), input, count))
        .children(maybe(case))
        .style(|s| s.width_full().gap(9.0).padding_horiz(13.0).padding_vert(6.0).items_center());
    let rows = {
        let (places, shell) = (places.clone(), shell.clone());
        VirtualStack::with_view(
            move || Rows(results.get()).enumerate(),
            move |(index, hit)| row(&shell, &places, index, &hit),
        )
        .item_size_fixed(move || row_height)
        .scroll_to_item(move || Some(chosen.get()))
        .style(|s| s.width_full())
    };
    let list = quiet_scroll(Scroll::new(rows)).style(move |s| {
        s.width_full()
            .height(results.with(|results| results.len() as f64).min((SHOWN * ROW / row_height).floor()) * row_height)
    });
    let nothing = text(move || {
        let is_empty = results.with(|results| results.is_empty());
        match (said.get(), purpose) {
            (said, _) if !said.is_empty() => said,
            (_, Purpose::Lines | Purpose::Outline) if is_empty => "Nothing here fits that.".into(),
            _ => String::new(),
        }
    });
    let nothing = nothing.style(move |s| {
        let s =
            s.color(theme::muted()).font_size(12.5).padding_horiz(9.0).padding_vert(6.0).text_wrap().max_width_full();
        let is_quiet = said.with(String::is_empty)
            && (matches!(purpose, Purpose::Search | Purpose::Number) || !results.with(|results| results.is_empty()));
        s.apply_if(is_quiet, |s| s.hide())
    });
    let rule = Empty::new().style(|s| s.width_full().height(1.0).background(theme::border_subtle()));
    let is_bare = move || said.with(String::is_empty) && results.with(|results| results.is_empty());
    let hides = move || matches!(purpose, Purpose::Search | Purpose::Number) && is_bare();
    let body = Stack::vertical()
        .children((list, nothing))
        .style(move |s| s.width_full().padding(5.0).apply_if(hides(), |s| s.hide()));
    let width = match purpose {
        Purpose::Number => 300.0,
        Purpose::Outline => 600.0,
        _ => 680.0,
    };
    sheet(
        vec![field.into_any(), rule.style(move |s| s.apply_if(hides(), |s| s.hide())).into_any(), body.into_any()],
        width,
    )
}

fn row(shell: &Rc<Shell>, places: &Rc<Places>, index: usize, hit: &Hit) -> AnyView {
    let chosen = places.chosen;
    let (shell, places) = (shell.clone(), places.clone());
    if places.purpose == Purpose::Outline {
        return heading(&shell, &places, index, hit).into_any();
    }
    let excerpt = Label::new(hit.excerpt.clone())
        .style(|s| s.width_full().min_width(0.0).text_ellipsis().font_family(theme::MONO.to_owned()).font_size(12.5));
    let below = Stack::horizontal()
        .children((
            Label::new(hit.file.clone()).style(|s| s.color(theme::subtle()).min_width(0.0).text_ellipsis()),
            Label::new(hit.note.clone()).style(|s| s.color(theme::accent_text()).flex_shrink(0.0)),
        ))
        .style(|s| s.width_full().gap(12.0).font_size(11.5));
    Stack::vertical()
        .children((excerpt, below))
        .on_event_stop(listener::Click, move |_, _| places.choose(&shell, index))
        .accessible_label(format!("{} {} {}", hit.excerpt, hit.file, hit.note))
        .style(move |s| {
            s.width_full()
                .height(ROW)
                .gap(3.0)
                .padding_horiz(9.0)
                .justify_center()
                .border_radius(7.0)
                .apply_if(chosen.get() == index, |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
        })
        .into_any()
}

/// A line of the outline.
fn heading(shell: &Rc<Shell>, places: &Rc<Places>, index: usize, hit: &Hit) -> impl IntoView + use<> {
    let (shell, places, chosen, depth) = (shell.clone(), places.clone(), places.chosen, hit.depth);
    Stack::horizontal()
        .children((
            Label::new(hit.excerpt.clone()).style(move |s| {
                let s = s.min_width(0.0).text_ellipsis().font_size(13.0);
                if depth == 0 { s.semibold() } else { s }
            }),
            Label::new(hit.note.clone()).style(|s| {
                let s = s.color(theme::muted()).font_family(theme::MONO.to_owned()).font_size(11.5);
                s.min_width(0.0).text_ellipsis()
            }),
            spacer(),
            Label::new(hit.file.clone())
                .style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0).max_width(230.0).text_ellipsis()),
        ))
        .on_event_stop(listener::Click, move |_, _| places.choose(&shell, index))
        .accessible_label(format!("{} {} {}", hit.excerpt, hit.note, hit.file))
        .style(move |s| {
            s.width_full()
                .height(HEADING)
                .gap(10.0)
                .padding_right(9.0)
                .padding_left(9.0 + 16.0 * depth as f64)
                .items_center()
                .border_radius(7.0)
                .apply_if(chosen.get() == index, |s| s.background(theme::active()))
                .hover(|s| s.background(theme::hover()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_is_the_line_and_of_a_long_one_the_part_around_the_name() {
        let text = format!("First.\n  See \\ref{{a}} here.\n{} \\ref{{b}} {}\n", "é".repeat(300), "x".repeat(300));
        let hit = |name: &str| {
            let start = text.find(name).unwrap() + "\\ref{".len();
            let line = text[..start].matches('\n').count() as u32;
            let span = Span { start: Position { line, character: 0 }, end: Position { line, character: 1 } };
            Hit::new(Place { file: "a.tex".into(), span }, &text, start..start + 1, "a.tex".into(), "")
        };
        let short = hit("\\ref{a}");
        assert_eq!(
            (short.excerpt.as_str(), short.file.as_str(), short.found.as_str()),
            ("See \\ref{a} here.", "a.tex:2", "a")
        );
        let long = hit("\\ref{b}").excerpt;
        assert!(long.starts_with('…') && long.ends_with('…') && long.contains("\\ref{b}"), "{long}");
        assert!(long.len() < EXCERPT + 10);
    }

    #[test]
    fn a_project_is_searched_as_it_is_on_the_screen_and_only_so_far() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.tex"), "old\n").unwrap();
        std::fs::write(folder.path().join("b.tex"), "new\n".repeat(600)).unwrap();
        let wanted = |text: &str| Search::of(&Wanted { text: text.into(), ..Wanted::default() }).unwrap().unwrap();
        let texts = [(folder.path().join("A.tex"), "one\r\n𝔽 new\r\n".to_owned())];
        let (hits, status) = search_in(folder.path(), &wanted("NEW"), &texts, || false);
        assert_eq!((hits.len(), status.as_str()), (MOST, "The first 500 places. There are more."));
        assert_eq!((hits[0].file.as_str(), hits[0].excerpt.as_str()), ("a.tex:2", "𝔽 new"));
        assert_eq!(hits[0].place.span.start, Position { line: 1, character: 3 });
        let (hits, status) = search_in(folder.path(), &wanted("old"), &texts, || false);
        assert_eq!((hits.len(), status.as_str()), (0, "Nothing found."));
    }

    #[test]
    fn a_line_is_one_of_the_file() {
        assert_eq!((line_number(" 3 ", 3), line_number("4", 3), line_number("0", 3)), (Some(3), None, None));
        assert_eq!((line_number("-1", 3), line_number("x", 3)), (None, None));
    }
}
