//! Finding and replacing in the source that was used last of those that can be
//! seen. The pages have their own, which the reader's keys open while the pages
//! have the keyboard.
//!
//! Matches are looked for anew with every edit, so what is replaced is always
//! what is there. All of them are replaced as one edit, which one undo takes
//! back, and nothing is written before a button or Enter says so.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::search::{Search, Wanted};
use floem::ViewId;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::prelude::*;
use floem::views::PlaceholderTextClass;

use crate::shell::Shell;
use crate::source::SourceView;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, begin_behind, button, icon, icon_button, icon_button_of, press_button, text, with_tip};

/// The matches in one source.
#[derive(Default)]
pub struct Found {
    document: String,
    pub ranges: Vec<Range<usize>>,
}

impl Found {
    pub fn is_of(&self, source: &SourceView) -> bool {
        self.document == source.file.document_id
    }
}

pub struct Finder {
    pub is_open: RwSignal<bool>,
    replaces: RwSignal<bool>,
    query: RwSignal<String>,
    with: RwSignal<String>,
    is_case_sensitive: RwSignal<bool>,
    is_whole_word: RwSignal<bool>,
    is_pattern: RwSignal<bool>,
    pub found: RwSignal<Rc<Found>>,
    /// Why nothing can be found or replaced, or what was replaced.
    said: RwSignal<Option<String>>,
    search: RefCell<Option<Search>>,
    /// Where looking began, so that more letters do not lead further on.
    from: Cell<usize>,
    /// The way back to there is kept once.
    has_left: Cell<bool>,
    /// Those of the bar that is there now.
    fields: Rc<RefCell<[Option<ViewId>; 2]>>,
}

impl Finder {
    pub fn new(scope: Scope) -> Rc<Self> {
        Rc::new(Self {
            is_open: scope.create_rw_signal(false),
            replaces: scope.create_rw_signal(false),
            query: scope.create_rw_signal(String::new()),
            with: scope.create_rw_signal(String::new()),
            is_case_sensitive: scope.create_rw_signal(false),
            is_whole_word: scope.create_rw_signal(false),
            is_pattern: scope.create_rw_signal(false),
            found: scope.create_rw_signal(Rc::default()),
            said: scope.create_rw_signal(None),
            search: RefCell::default(),
            from: Cell::default(),
            has_left: Cell::default(),
            fields: Rc::default(),
        })
    }

    fn wanted(&self) -> Wanted {
        Wanted {
            text: self.query.get(),
            is_case_sensitive: self.is_case_sensitive.get(),
            is_whole_word: self.is_whole_word.get(),
            is_pattern: self.is_pattern.get(),
        }
    }

    /// Which of the fields this view is.
    pub fn field_with(&self, view: Option<ViewId>) -> Option<usize> {
        view.and_then(|view| self.fields.borrow().iter().position(|field| *field == Some(view)))
    }

    pub fn focus(&self, field: usize) {
        let fields = self.fields.clone();
        // The bar may only be made now. What was looked for before is in it.
        Timer::next_frame(move || fields.borrow()[field].into_iter().for_each(begin_behind));
    }
}

/// The match after what is selected, or before it, going round at the ends.
fn beside(ranges: &[Range<usize>], selected: &Range<usize>, forward: bool) -> Option<usize> {
    let last = ranges.len().checked_sub(1)?;
    let is_after =
        |range: &Range<usize>| range.start > selected.start || (range.start == selected.start && range != selected);
    Some(match forward {
        true => ranges.iter().position(is_after).unwrap_or(0),
        false => ranges.iter().rposition(|range| range.start < selected.start).unwrap_or(last),
    })
}

impl Shell {
    /// Keep the matches those of this source as it is.
    pub fn follow_finder(self: &Rc<Self>) {
        let shell = Rc::downgrade(self);
        self.scope.create_effect(move |before: Option<Option<Wanted>>| {
            let before = before.flatten();
            let shell = shell.upgrade()?;
            let finder = &shell.finder;
            let wanted = finder.wanted();
            let source = shell.seen_source().filter(|_| finder.is_open.get());
            let Some(source) = source else {
                finder.found.set(Rc::default());
                return Some(wanted);
            };
            source.file.revision.track();
            let is_new = before.as_ref() != Some(&wanted);
            Effect::untrack(|| {
                shell.look_for(&wanted, &source);
                if is_new && before.is_some() {
                    shell.go_to_first(&source);
                }
            });
            Some(wanted)
        });
    }

    fn look_for(&self, wanted: &Wanted, source: &Rc<SourceView>) {
        let finder = &self.finder;
        let (search, said) = match Search::of(wanted) {
            Ok(search) => (search, None),
            Err(reason) => (None, Some(reason)),
        };
        finder.said.set(said);
        let text = source.file.text();
        let ranges = search.as_ref().map(|search| search.matches(&text).collect()).unwrap_or_default();
        finder.search.replace(search);
        finder.found.set(Rc::new(Found { document: source.file.document_id.clone(), ranges }));
    }

    fn go_to_first(self: &Rc<Self>, source: &Rc<SourceView>) {
        let found = self.finder.found.get_untracked();
        let from = self.finder.from.get();
        let first = found.ranges.iter().find(|range| range.start >= from).or(found.ranges.first());
        if let Some(range) = first {
            self.go_to_match(source, range.clone());
        }
    }

    fn go_to_match(&self, source: &Rc<SourceView>, range: Range<usize>) {
        if !self.finder.has_left.replace(true) {
            self.leave_spot();
        }
        source.select(range);
    }

    /// Open the bar with what is selected, or go to it.
    pub fn open_finder(self: &Rc<Self>, source: &Rc<SourceView>, replaces: bool) {
        let finder = &self.finder;
        let selected = source.selected();
        let text = source.file.text().get(selected.clone()).unwrap_or_default().to_owned();
        let is_seed = !text.is_empty() && !text.contains('\n') && !finder.is_open.get_untracked();
        finder.from.set(selected.start);
        finder.has_left.set(false);
        Effect::batch(|| {
            if is_seed {
                finder.query.set(text);
            }
            if replaces {
                finder.replaces.set(true);
            } else if !finder.is_open.get_untracked() {
                finder.replaces.set(false);
            }
            finder.is_open.set(true);
        });
        finder.focus(0);
    }

    /// Put the bar away. Returns whether it was there.
    pub fn close_finder(self: &Rc<Self>) -> bool {
        let was_open = self.finder.is_open.get_untracked();
        if was_open {
            self.finder.is_open.set(false);
            if let Some(source) = Effect::untrack(|| self.seen_source()) {
                source.focus();
            }
        }
        was_open
    }

    /// Go to the next match, or to the one before.
    pub fn find_next(self: &Rc<Self>, source: &Rc<SourceView>, forward: bool) {
        let finder = &self.finder;
        if finder.query.with_untracked(String::is_empty) {
            return self.open_finder(source, false);
        }
        if !finder.is_open.get_untracked() {
            finder.has_left.set(false);
            finder.is_open.set(true);
        }
        let found = finder.found.get_untracked();
        if let Some(at) = beside(&found.ranges, &source.selected(), forward) {
            let range = found.ranges[at].clone();
            finder.from.set(range.start);
            self.go_to_match(source, range);
        }
    }

    /// Replace the selected match and go to the next one. Without one selected,
    /// only go there, so that nothing changes unseen.
    fn replace_one(self: &Rc<Self>) {
        let Some(source) = Effect::untrack(|| self.seen_source()) else { return };
        let (found, selected) = (self.finder.found.get_untracked(), source.selected());
        if found.ranges.contains(&selected) {
            let end = selected.start;
            let Some(edits) = self.replacements(&source, vec![selected]) else { return };
            let to = end + edits.first().map_or(0, |(_, new)| new.len());
            source.writing.replace(&edits, Some(to));
        }
        // An empty match right behind what was put in is not another one yet.
        self.find_next(&source, true);
    }

    fn replace_all(self: &Rc<Self>) {
        let Some(source) = Effect::untrack(|| self.seen_source()) else { return };
        let ranges = self.finder.found.get_untracked().ranges.clone();
        let Some(edits) = self.replacements(&source, ranges) else { return };
        if !edits.is_empty() {
            let count = edits.len();
            source.writing.replace(&edits, None);
            self.finder.said.set(Some(format!("Replaced {count}")));
        }
    }

    fn replacements(&self, source: &Rc<SourceView>, ranges: Vec<Range<usize>>) -> Option<Vec<(Range<usize>, String)>> {
        let search = self.finder.search.borrow();
        let with = self.finder.with.get_untracked();
        match search.as_ref()?.replacements(&source.file.text(), ranges, &with) {
            Ok(edits) => Some(edits),
            Err(reason) => {
                self.finder.said.set(Some(reason));
                None
            }
        }
    }
}

fn field(value: RwSignal<String>, hint: &'static str) -> TextInput {
    TextInput::new_rw(value).placeholder(hint).accessible_label(hint).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(60.0)
            .height(28.0)
            .padding_horiz(9.0)
            .items_center()
            .font_family(theme::MONO.to_owned())
            .font_size(12.5)
            .color(theme::text())
            .background(theme::sunken())
            .border_radius(7.0)
            .ring(theme::border_subtle())
            .keyboard_navigable()
            .class(PlaceholderTextClass, |s| s.color(theme::subtle()).font_family(theme::SANS.to_owned()))
    })
}

/// A choice of how to look, with letters for its icon.
pub fn choice(sign: &'static str, name: &'static str, is_on: RwSignal<bool>) -> impl IntoView {
    let button = press_button()
        .children(Label::new(sign))
        .on_click(move |_| is_on.update(|is_on| *is_on = !*is_on))
        .semantics(move |node| node.set_label(format!("{name}, {}", if is_on.get() { "on" } else { "off" })))
        .style(move |s| {
            let s =
                s.height(26.0).min_width(26.0).padding_horiz(5.0).items_center().justify_center().border_radius(6.0);
            let s = s.font_family(theme::MONO.to_owned()).font_size(12.0).flex_shrink(0.0).focus_ring();
            match is_on.get() {
                true => s.background(theme::accent_subtle()).color(theme::accent_text()),
                false => s.color(theme::muted()).hover(|s| s.background(theme::hover())),
            }
        });
    with_tip(button, name)
}

/// The bar, for as long as it is open above one source.
pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let finder = shell.finder.clone();
    let (replaces, found, said) = (finder.replaces, finder.found, finder.said);
    let (sought, with) = (field(finder.query, "Find in this file"), field(finder.with, "Replace with"));
    finder.fields.replace([Some(sought.id()), Some(with.id())]);
    let front = shell.clone();
    // The keys are left when there is no room for the arrows.
    let width = RwSignal::new(600.0);
    let has = move |least: f64| Memo::new(move |_| width.get() >= least);
    let (has_steps, has_status) = (has(440.0), has(310.0));
    let status = text(move || {
        if let Some(said) = said.get() {
            return said;
        }
        let source = front.seen_source();
        let selected = source.map(|source| {
            source.moves();
            Effect::untrack(|| source.selected())
        });
        found.with(|found| {
            let at = found.ranges.iter().position(|range| Some(range) == selected.as_ref());
            match (found.ranges.len(), at) {
                _ if finder.query.with(String::is_empty) => String::new(),
                (0, _) => "No matches".into(),
                (all, Some(at)) => format!("{} of {all}", at + 1),
                (all, None) => all.to_string(),
            }
        })
    })
    .style(move |s| {
        let s = s.color(theme::muted()).font_size(12.0).min_width(66.0).max_width(230.0);
        s.padding_horiz(5.0).text_ellipsis().apply_if(!has_status.get(), |s| s.hide())
    });
    let step = |forward: bool| {
        let shell = shell.clone();
        move || {
            if let Some(source) = Effect::untrack(|| shell.seen_source()) {
                shell.find_next(&source, forward);
            }
        }
    };
    let (closing, one, all) = (shell.clone(), shell.clone(), shell.clone());
    let unfold = icon_button_of(
        move || if replaces.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
        move || if replaces.get() { "Only find (Ctrl+F)" } else { "Replace too (Ctrl+H)" },
        move || replaces.update(|replaces| *replaces = !*replaces),
    );
    let finder = shell.finder.clone();
    let finding = Stack::horizontal()
        .children((
            unfold,
            sought,
            choice("Aa", "Match case", finder.is_case_sensitive),
            choice("ab|", "Whole words", finder.is_whole_word),
            choice(".*", "Regular expression", finder.is_pattern),
            status,
            Stack::horizontal()
                .children((
                    icon_button(icon::CHEVRON_UP, "Previous match (Shift+Enter)", step(false)),
                    icon_button(icon::CHEVRON_DOWN, "Next match (Enter)", step(true)),
                ))
                .style(move |s| s.gap(3.0).flex_shrink(0.0).apply_if(!has_steps.get(), |s| s.hide())),
            icon_button(icon::X, "Close (Escape)", move || _ = closing.close_finder()),
        ))
        .style(|s| s.width_full().gap(3.0).items_center());
    let some = move || found.with(|found| !found.ranges.is_empty());
    let replacing = Stack::horizontal()
        .children((
            Empty::new().style(move |s| s.width(28.0).flex_shrink(0.0).apply_if(!has_status.get(), |s| s.hide())),
            with,
            button(None, || "Replace".into(), Emphasis::Plain, some, move || one.replace_one()),
            button(None, || "Replace all".into(), Emphasis::Plain, some, move || all.replace_all()),
        ))
        .style(move |s| s.width_full().gap(3.0).items_center().apply_if(!replaces.get(), |s| s.hide()));
    let keys = shell.clone();
    let with_id = finder.fields.borrow()[1];
    Stack::vertical()
        .children((finding, replacing))
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::CAPTURE }, move |cx, e| {
            let is_replacing = cx.window_state.focused_view() == with_id;
            let is_typing = is_replacing || cx.window_state.focused_view() == keys.finder.fields.borrow()[0];
            match e.event.key {
                Key::Named(NamedKey::Escape) => _ = keys.close_finder(),
                // What it is replaced with comes next, not the choices between.
                Key::Named(NamedKey::Tab) if is_typing && keys.finder.replaces.get_untracked() => {
                    keys.finder.focus(usize::from(!is_replacing));
                }
                Key::Named(NamedKey::Enter) if is_replacing => keys.replace_one(),
                Key::Named(NamedKey::Enter) if is_typing => {
                    if let Some(source) = Effect::untrack(|| keys.seen_source()) {
                        keys.find_next(&source, !e.event.modifiers.shift());
                    }
                }
                _ => return EventPropagation::Continue,
            }
            cx.prevent_default();
            EventPropagation::Stop
        })
        .style(move |s| {
            s.width_full()
                .flex_shrink(0.0)
                .gap(5.0)
                .padding_horiz(6.0)
                .padding_vert(6.0)
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_match_is_never_the_one_that_is_selected() {
        let ranges = [2..4, 6..6, 9..12];
        assert_eq!(beside(&ranges, &(0..0), true), Some(0));
        // At the start of one, but it is not selected.
        assert_eq!(beside(&ranges, &(2..2), true), Some(0));
        assert_eq!(beside(&ranges, &(2..4), true), Some(1));
        assert_eq!(beside(&ranges, &(6..6), true), Some(2));
        assert_eq!(beside(&ranges, &(9..12), true), Some(0));
        assert_eq!(beside(&ranges, &(2..4), false), Some(2));
        assert_eq!(beside(&[], &(2..4), true), None);
    }
}
