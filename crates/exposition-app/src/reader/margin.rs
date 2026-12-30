//! How marks are drawn on the pages, the note beside one, and the list of all.

use std::rc::Rc;

use exposition_workspace::files::ContentHash;
use exposition_workspace::research::library::{Mark, MarkKind};
use exposition_workspace::tex::PageRect;
use floem::AnyView;
use floem::context::PaintCx;
use floem::event::{EventCallbackConfig, EventPropagation, Phases};
use floem::kurbo::{BezPath, Point, Rect, Size};
use floem::prelude::*;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{SimpleStyling, WrapMethod};

use super::anchor::Places;
use super::bar::{floating, on_pages};
use super::marks::{Card, Drawn, Marks, Saving};
use super::placement::apart;
use super::view::pixels_per_unit;
use super::{Panel, Reader};
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, keep_caret, maybe, press_button, quiet_scroll, spacer, text,
};

/// Apart from the yellow of what was found and the blue of what is selected.
const HIGHLIGHT: Color = Color::from_rgba8(0x37, 0xb8, 0x7c, 78);
/// While its note is open.
const OPEN: Color = Color::from_rgba8(0x37, 0xb8, 0x7c, 128);
const NOTE: Color = Color::from_rgba8(0x24, 0x86, 0x58, 235);
const BOOKMARK: Color = Color::from_rgba8(0x3d, 0x6f, 0xc4, 235);

/// The note and what is around it.
const WIDTH: f64 = 320.0;
const HEAD: f64 = 34.0;
const FOOT: f64 = 32.0;
const LINE: f64 = 20.0;
const GAP: f64 = 8.0;
const EDGE: f64 = 12.0;
/// The same in a pane that is low, where every line counts.
const LOW_EDGE: f64 = 4.0;
/// Two lines of the text and the room around them. The head and the foot are there where more than that fits.
const LEAST: f64 = 2.0 * LINE + 12.0;

/// The signs of a mark in the pane: that a page is bookmarked, and that there is a note.
/// They keep their size when the page is made larger.
pub fn signs(mark: &Drawn, sheet: Rect, scale: f64) -> impl Iterator<Item = Rect> + use<> {
    let size = scale.clamp(0.65, 1.1);
    let is_page = mark.kind == MarkKind::Page;
    let top = mark.rects.first().map_or(0.0, |rect| rect.y0);
    let y = (sheet.y0 + top * scale).min(sheet.y1 - 20.0 * size);
    let at = move |x: f64, y: f64, width: f64, height: f64| {
        Rect::from_origin_size(Point::new(sheet.x1 - x * size, y), Size::new(width * size, height * size))
    };
    let ribbon = (mark.is_first && is_page).then(|| at(28.0, y, 13.0, 19.0));
    let note = (mark.is_first && mark.has_note).then(|| at(if is_page { 47.0 } else { 28.0 }, y + size, 15.0, 13.0));
    [ribbon, note].into_iter().flatten()
}

/// The marks of a page, over its text and below what is chosen.
pub fn paint(
    cx: &mut PaintCx,
    reader: &Reader,
    page: usize,
    sheet: Rect,
    scale: f64,
    place: &dyn Fn(&PageRect) -> Rect,
) {
    let Some(marks) = reader.marks() else { return };
    let cover = |rects: &[PageRect]| apart(rects.iter().map(|rect| place(rect).inflate(1.0, 0.5)), pixels_per_unit());
    let open = marks.card.with(|card| card.as_ref().map(|card| card.number));
    let offered = marks.offered.get().filter(|_| reader.panel.get() == Some(Panel::Marks));
    if let (Some(span), Some(shown)) = (offered, reader.shown.get()) {
        for rect in cover(&shown.document.span_rects(&span, page)) {
            cx.fill(&rect, theme::accent().with_alpha(0.28), 0.0);
        }
    }
    let drawn = marks.drawn.get();
    for mark in drawn.get(&page).into_iter().flatten() {
        if mark.kind == MarkKind::Passage {
            let color = if open == Some(mark.number) { OPEN } else { HIGHLIGHT };
            for rect in cover(&mark.rects) {
                cx.fill(&rect, color, 0.0);
            }
        }
        for sign in signs(mark, sheet, scale) {
            if sign.height() > sign.width() { ribbon(cx, sign) } else { slip(cx, sign) }
        }
    }
}

fn ribbon(cx: &mut PaintCx, at: Rect) {
    let mut path = BezPath::new();
    path.move_to((at.x0, at.y0));
    path.line_to((at.x1, at.y0));
    path.line_to((at.x1, at.y1));
    path.line_to((at.center().x, at.y1 - 0.34 * at.width()));
    path.line_to((at.x0, at.y1));
    path.close_path();
    cx.fill(&path, BOOKMARK, 0.0);
}

/// A slip of paper with two lines on it.
fn slip(cx: &mut PaintCx, at: Rect) {
    cx.fill(&at.to_rounded_rect(2.5), NOTE, 0.0);
    let line = |share: f64, width: f64| {
        let y = at.y0 + share * at.height();
        Rect::new(at.x0 + 3.0, y - 0.7, at.x0 + 3.0 + width * (at.width() - 6.0), y + 0.7)
    };
    cx.fill(&line(0.37, 1.0), Color::WHITE, 0.0);
    cx.fill(&line(0.66, 0.6), Color::WHITE, 0.0);
}

/// Where a note of this height goes: below what it is about, above it, or at its side.
fn beside(around: Rect, height: f64, edge: f64, pane: Size) -> Point {
    let x = (around.x0 - EDGE).min(pane.width - EDGE - WIDTH).max(EDGE);
    let (below, above) = (around.y1 + GAP, around.y0 - GAP - height);
    let lowest = pane.height - edge - height;
    if below <= lowest {
        return Point::new(x, below);
    }
    // The pane can have become lower since.
    if (EDGE..=lowest).contains(&above) {
        return Point::new(x, above);
    }
    Point::new((pane.width - EDGE - WIDTH).max(EDGE), lowest)
}

/// What there is of a note.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    height: f64,
    /// How far it stays from the borders above and below.
    edge: f64,
    has_head: bool,
    has_foot: bool,
}

impl Shape {
    /// Of one that wants to be this high. Where the pane is low, it also lies over what is `above` the pages.
    fn of(wanted: f64, pane: f64, above: f64, is_trouble: bool) -> Self {
        let is_low = pane - 2.0 * EDGE < HEAD + LEAST + FOOT;
        let (room, edge) = if is_low { (pane + above, LOW_EDGE) } else { (pane, EDGE) };
        let height = wanted.min(room - 2.0 * edge).max(0.0);
        let left = height - LEAST;
        // That it is not saved is said in any case.
        let has_foot = is_trouble || left >= HEAD + FOOT;
        let has_head = left >= if has_foot { HEAD + FOOT } else { HEAD };
        Self { height, edge, has_head, has_foot }
    }
}

// The note

/// The note that is open, over the pages. It stays where it is when they move, so that
/// one can read on while writing.
pub fn note(reader: &Rc<Reader>, is_full: bool) -> AnyView {
    let Some(marks) = reader.marks().cloned() else { return Empty::new().into_any() };
    let card = marks.card;
    let live = reader.clone();
    // Only another note makes another field.
    let number =
        Memo::new(move |_| card.with(|card| card.as_ref().map(|card| (card.number, Rc::as_ptr(&card.text) as usize))));
    let rows = RwSignal::new(0usize);
    let (pane, saving) = (reader.pane, marks.saving);
    // The controls above the pages, which are not there on the whole screen.
    let above = if is_full { 0.0 } else { theme::PANE_HEADER };
    let shape = Memo::new(move |_| {
        let wanted = HEAD + FOOT + 16.0 + LINE * rows.get().clamp(3, 9) as f64;
        Shape::of(wanted, pane.get().height, above, saving.with(Saving::is_trouble))
    });
    let (shown, built) = (reader.clone(), marks.clone());
    let content = Stack::vertical()
        .children(move || {
            let is_live = live.is_full() == is_full;
            let card = number.get().and_then(|_| card.get_untracked()).filter(|_| is_live);
            card.map(|card| Effect::untrack(|| content(&shown, &built, &card, rows, shape))).unwrap_or_default()
        })
        .style(|s| s.size_full());
    let pressed = reader.clone();
    Stack::new()
        .children(content)
        .on_event_stop(listener::PointerDown, move |_, _| pressed.keep_keyboard())
        .on_event_stop(listener::PointerWheel, |_, _| {})
        .style(move |s| {
            let Some(around) = card.with(|card| card.as_ref().map(|card| card.around)) else { return s.hide() };
            let (pane, Shape { height, edge, .. }) = (pane.get(), shape.get());
            let at = beside(around, height, edge, pane);
            s.absolute()
                .inset_left(at.x)
                .inset_top(at.y)
                .size(WIDTH.min(pane.width - 2.0 * EDGE), height)
                .border_radius(9.0)
                .background(theme::raised())
                .ring(theme::border_strong().with_alpha(0.45))
                .floating()
        })
        .into_any()
}

fn content(
    reader: &Rc<Reader>,
    marks: &Rc<Marks>,
    card: &Card,
    rows: RwSignal<usize>,
    shape: Memo<Shape>,
) -> Vec<AnyView> {
    let number = card.number;
    let Some(mark) = marks.mark(number) else { return Vec::new() };
    let (is_page, page) = (mark.kind == MarkKind::Page, marks.page_of(&mark));
    let title = match (is_page, page) {
        (true, Some(page)) => format!("Page {}", page + 1),
        (false, Some(page)) => format!("Highlight on page {}", page + 1),
        (_, None) => "From an earlier version".into(),
    };
    let (closed, removed) = (reader.clone(), marks.clone());
    let sign = if is_page { icon::NOTE } else { icon::HIGHLIGHTER };
    let head = Stack::horizontal()
        .children((
            icon(sign, 14.0, theme::muted),
            Label::new(title).style(|s| s.semibold().font_size(12.5).min_width(0.0).text_ellipsis()),
            spacer(),
            icon_button(icon::TRASH, if is_page { "Remove this note" } else { "Remove this highlight" }, move || {
                removed.remove(number);
            }),
            icon_button(icon::X, "Close (Escape)", move || closed.close_note()),
        ))
        .style(move |s| {
            let s = s.width_full().height(HEAD).flex_shrink(0.0).gap(7.0).padding_left(12.0).padding_right(4.0);
            s.items_center().apply_if(!shape.get().has_head, |s| s.hide())
        });
    let foot = foot(marks).style(move |s| s.apply_if(!shape.get().has_foot, |s| s.hide()));
    vec![head.into_any(), field(reader, card, rows), foot.into_any()]
}

fn field(reader: &Rc<Reader>, card: &Card, rows: RwSignal<usize>) -> AnyView {
    let keys = KeypressMap::default();
    let left = reader.clone();
    let mut styling = SimpleStyling::builder();
    styling.font_family(theme::families(theme::SANS)).font_size(13).line_height((LINE / 13.0) as f32);
    let editor = TextEditor::with_key_handler("", move |editor, pressed: &KeypressKey| {
        if pressed.key == Key::Named(NamedKey::Escape) {
            left.close_note();
            return CommandExecuted::Yes;
        }
        keys.handle_keypress(editor, pressed)
    })
    .use_doc(card.text.clone())
    .styling(styling.build())
    .placeholder("Write a note…")
    .editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(theme::text())
            .selection_color(theme::selection())
            .placeholder_color(theme::subtle())
            .current_line_color(Color::TRANSPARENT)
            .scroll_beyond_last_line(false)
    });
    let ed = editor.editor().clone();
    xvc_core::undo_by_place(&ed);
    let (revision, measured) = (card.revision(), ed.clone());
    Effect::new(move |_| {
        revision.track();
        measured.viewport.track();
        rows.set(measured.last_vline().get() + 1);
    });
    let end = Effect::untrack(|| card.length());
    ed.cursor.update(|cursor| {
        cursor.set_insert(floem::views::editor::core::selection::Selection::caret(
            end,
            floem::views::editor::core::cursor::CursorAffinity::Backward,
        ))
    });
    let (view, typing, asked) = (ed.editor_view_id, reader.typing, reader.marks().map(|marks| marks.card));
    Effect::new(move |_| {
        if asked.is_some_and(|card| card.with(|card| card.as_ref().is_some_and(|card| card.is_asked))) {
            Timer::next_frame(move || {
                if let Some(view) = view.try_get_untracked().flatten() {
                    view.request_focus();
                }
            });
        }
    });
    let field = keep_caret(editor)
        .accessible_label("Note")
        .on_event_cont(listener::FocusGained, move |_, _| typing.set(view.get_untracked()))
        .on_event_cont(listener::FocusLost, move |_, _| {
            if typing.get_untracked() == view.try_get_untracked().flatten() {
                typing.set(None);
            }
        })
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).height_full().color(theme::text()));
    // The field breaks its lines at its own width, so the room at the sides is not part of it.
    Stack::horizontal()
        .children((field,))
        .style(|s| s.width_full().flex_grow(1.0).flex_basis(0.0).min_height(0.0).padding_horiz(12.0).padding_vert(6.0))
        .into_any()
}

/// Whether the note is written down, and what to do if it is not.
fn foot(marks: &Rc<Marks>) -> Stack {
    let saving = marks.saving;
    let said = text(move || match saving.get() {
        Saving::Done => "Saved".into(),
        Saving::Soon => "Saving…".into(),
        Saving::Failed(reason) => format!("Not saved. {reason}"),
        Saving::Changed => "Not saved. Another window changed this note.".into(),
    });
    let said = said.style(move |s| {
        let is_trouble = saving.with(Saving::is_trouble);
        s.font_size(12.0).min_width(0.0).flex_shrink(1.0).text_ellipsis().color(if is_trouble {
            theme::danger().text
        } else {
            theme::subtle()
        })
    });
    let (again, both) = (marks.clone(), marks.clone());
    let when = move |view: AnyView, is_so: fn(&Saving) -> bool| {
        Stack::new().children(view).style(move |s| s.flex_shrink(0.0).apply_if(!saving.with(is_so), |s| s.hide()))
    };
    let again = button(None, || "Try again".into(), Emphasis::Quiet, || true, move || _ = again.save()).into_any();
    let both = button(None, || "Keep both".into(), Emphasis::Quiet, || true, move || both.keep_both()).into_any();
    Stack::horizontal()
        .children((
            said,
            spacer(),
            when(again, |saving| matches!(saving, Saving::Failed(_))),
            when(both, |saving| *saving == Saving::Changed),
        ))
        .style(|s| {
            s.width_full()
                .height(FOOT)
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_left(12.0)
                .padding_right(4.0)
                .items_center()
                .border_top(1.0)
                .border_color(theme::border_subtle())
        })
}

// What has to be said about the marks

/// One line below the pages, about what matters most of it.
#[derive(Clone, PartialEq)]
enum Notice {
    Trouble(String),
    Told(&'static str),
    Lost(String),
    Changed(usize),
}

pub fn notice(reader: &Rc<Reader>) -> AnyView {
    let Some(marks) = reader.marks().cloned() else { return Empty::new().into_any() };
    let (now, panel) = (marks.clone(), reader.panel);
    let notice = Memo::new(move |_| {
        if let Some(trouble) = now.trouble.get() {
            return Some(Notice::Trouble(trouble));
        }
        if let Some((told, _)) = now.told.get() {
            return Some(Notice::Told(told));
        }
        if now.is_dismissed() || panel.get() == Some(Panel::Marks) {
            return None;
        }
        if let Some(lost) = now.lost.get() {
            return Some(Notice::Lost(lost.path.to_string_lossy().into_owned()));
        }
        let earlier = now.earlier().len();
        (now.has_changed() || earlier > 0).then_some(Notice::Changed(earlier))
    });
    let reader = reader.clone();
    let content = move || {
        let Some(notice) = notice.get() else { return Vec::new() };
        let quiet = |label: &'static str, action: Box<dyn Fn()>| {
            button(
                None,
                move || label.into(),
                Emphasis::Quiet,
                || true,
                move || {
                    action();
                },
            )
            .into_any()
        };
        let act = |act: fn(&Rc<Reader>)| Box::new(on_pages(&reader, act)) as Box<dyn Fn()>;
        let (said, actions) = match notice {
            Notice::Trouble(trouble) => {
                (trouble, vec![quiet("Try again", act(|reader| _ = reader.marks().map(Marks::read)))])
            }
            Notice::Told(told) => {
                (told.into(), vec![quiet("Undo", act(|reader| _ = reader.marks().map(Marks::bring_back)))])
            }
            Notice::Lost(path) => (
                format!("There are marks for {path}. That file is gone, and this one has the same contents."),
                vec![quiet("Use them here", act(|reader| reader.take_over_marks()))],
            ),
            Notice::Changed(0) => (
                "This PDF is not the version that was linked.".into(),
                vec![quiet("It is the right paper", act(|reader| reader.confirm_paper()))],
            ),
            Notice::Changed(count) => {
                let marks = if count == 1 { "One mark is".into() } else { format!("{count} marks are") };
                let review = act(|reader| reader.panel.set(Some(Panel::Marks)));
                (format!("This PDF has changed. {marks} from an earlier version."), vec![quiet("Review", review)])
            }
        };
        let closed = marks.clone();
        let close = icon_button(icon::X, "Close", move || {
            Effect::batch(|| {
                closed.trouble.set(None);
                closed.told.set(None);
            });
            closed.dismiss();
        });
        let said =
            Label::new(said).style(|s| s.font_size(12.5).line_height(1.4).min_width(0.0).flex_shrink(1.0).text_wrap());
        vec![
            Stack::horizontal()
                .children((said,))
                .children(actions)
                .children((close,))
                .style(|s| {
                    s.gap(6.0).items_center().padding_left(14.0).padding_right(4.0).padding_vert(4.0).max_width_full()
                })
                .into_any(),
        ]
    };
    let bar = Stack::new().children(content).style(move |s| {
        s.max_width(620.0)
            .min_width(0.0)
            .border_radius(10.0)
            .background(theme::raised())
            .color(theme::text())
            .ring(theme::border_strong().with_alpha(0.45))
            .floating()
            .apply_if(notice.with(Option::is_none), |s| s.hide())
    });
    let bar = bar.on_event_stop(listener::PointerDown, |_, _| {});
    Stack::new()
        .children(bar)
        .style(move |s| {
            s.absolute()
                .inset_left(0.0)
                .inset_right(0.0)
                .inset_bottom(16.0)
                .justify_center()
                .padding_horiz(12.0)
                .apply_if(notice.with(Option::is_none), |s| s.hide())
        })
        .into_any()
}

// The list

/// What is on one line, whatever lines it had.
fn one_line(text: &str, most: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().take(most / 2).collect();
    words.join(" ").chars().take(most).collect()
}

/// The words that a mark is on in these bytes, or that it was on last.
fn name_of(mark: &Mark, hash: Option<ContentHash>) -> String {
    let here = hash.and_then(|hash| mark.anchor(hash));
    let Some(anchor) = here.or_else(|| mark.latest()) else { return String::new() };
    let quote = one_line(&anchor.quote, 120);
    match (quote.is_empty(), here.is_some()) {
        (false, _) => quote,
        (true, true) => format!("Page {}", anchor.page() + 1),
        (true, false) => format!("Page {}, without text", anchor.page() + 1),
    }
}

/// All marks of the paper, and those that are still from another version.
pub fn list(reader: &Rc<Reader>, is_full: bool) -> AnyView {
    let Some(marks) = reader.marks().cloned() else { return Empty::new().into_any() };
    let panel = reader.panel;
    let is_open = Memo::new(move |_| panel.get() == Some(Panel::Marks));
    let cursor = RwSignal::new(0usize);
    let count = {
        let marks = marks.clone();
        Memo::new(move |_| if is_open.get() { marks.here().len() } else { 0 })
    };
    let rows = {
        let (reader, marks) = (reader.clone(), marks.clone());
        move || {
            if !is_open.get() {
                return Vec::new();
            }
            let (here, earlier) = (marks.here(), marks.earlier());
            if here.is_empty() && earlier.is_empty() {
                let none = "Nothing is marked yet. Select a passage and press Ctrl+H to highlight it, or Ctrl+Shift+N to write about it. Ctrl+D bookmarks a page.";
                let none = Label::new(none);
                return vec![
                    none.style(|s| {
                        s.width_full().color(theme::muted()).font_size(12.5).line_height(1.5).padding(8.0).text_wrap()
                    })
                    .into_any(),
                ];
            }
            let mut rows: Vec<AnyView> = Vec::new();
            for (index, (mark, page)) in here.iter().enumerate() {
                rows.push(row(&reader, mark, *page, index, cursor));
            }
            if !earlier.is_empty() {
                let title = Label::new("From an earlier version");
                rows.push(
                    title
                        .style(|s| {
                            s.color(theme::subtle())
                                .font_size(12.0)
                                .padding_horiz(8.0)
                                .padding_top(10.0)
                                .padding_bottom(4.0)
                        })
                        .into_any(),
                );
                rows.extend(earlier.iter().map(|mark| earlier_row(&reader, &marks, mark)));
            }
            rows
        }
    };
    let rows =
        Stack::vertical().children(rows).style(|s| s.width_full().gap(1.0).padding_horiz(6.0).padding_bottom(6.0));
    let header = Stack::horizontal()
        .children((
            Label::new("Marks").style(|s| s.semibold().font_size(13.0)),
            spacer(),
            icon_button(icon::X, "Close (Escape)", on_pages(reader, |reader| reader.panel.set(None))),
        ))
        .style(|s| s.width_full().height(38.0).flex_shrink(0.0).padding_left(14.0).padding_right(5.0).items_center());
    let pane = reader.pane;
    let list = Stack::vertical()
        .children((header, quiet_scroll(Scroll::new(rows)).style(|s| s.width_full().min_height(0.0).flex_shrink(1.0))))
        .style(move |s| {
            let above = if is_full { theme::PANE_HEADER + 30.0 } else { 22.0 };
            s.width_full().max_height((pane.get().height - above).max(120.0))
        });
    let id = list.id();
    let live = reader.clone();
    Effect::new(move |_| {
        if is_open.get() && live.is_full() == is_full {
            cursor.set(0);
            Timer::next_frame(move || id.request_focus());
        }
    });
    let keys = reader.clone();
    let list = list
        .accessible_label("Marks")
        .on_event_with_config(listener::KeyDown, EventCallbackConfig { phases: Phases::TARGET }, move |cx, e| {
            let at = cursor.get_untracked();
            let last = count.get_untracked().saturating_sub(1);
            let here = || {
                Effect::untrack(|| keys.marks().map(|marks| marks.here()).unwrap_or_default())
                    .get(at)
                    .map(|(mark, _)| mark.number)
            };
            match e.event.key {
                Key::Named(NamedKey::ArrowDown) => cursor.set((at + 1).min(last)),
                Key::Named(NamedKey::ArrowUp) => cursor.set(at.saturating_sub(1)),
                Key::Named(NamedKey::Home) => cursor.set(0),
                Key::Named(NamedKey::End) => cursor.set(last),
                Key::Named(NamedKey::Enter) => {
                    if let Some(number) = here() {
                        choose(&keys, number);
                    }
                }
                Key::Named(NamedKey::Delete) => {
                    if let (Some(number), Some(marks)) = (here(), keys.marks()) {
                        marks.remove(number);
                        cursor.set(at.min(last.saturating_sub(1)));
                    }
                }
                _ => return EventPropagation::Continue,
            }
            cx.prevent_default();
            EventPropagation::Stop
        })
        .style(|s| s.keyboard_navigable().outline(0.0));
    floating(reader, list, is_full, move || is_open.get())
        .style(|s| s.inset_left(12.0).width(330.0).max_width(92.0.pct()))
        .into_any()
}

fn choose(reader: &Rc<Reader>, number: i64) {
    reader.panel.set(None);
    reader.go_to_mark(number);
    reader.focus();
}

/// Whether it only says that this is a page to come back to.
fn is_bookmark(mark: &Mark) -> bool {
    mark.kind == MarkKind::Page && mark.note.trim().is_empty()
}

/// As it is drawn on the page.
fn sign_of(mark: &Mark) -> &'static str {
    match mark.kind {
        MarkKind::Passage => icon::HIGHLIGHTER,
        MarkKind::Page if is_bookmark(mark) => icon::BOOKMARK,
        MarkKind::Page => icon::NOTE,
    }
}

fn sign_color(is_bookmark: bool) -> Color {
    match is_bookmark {
        true => theme::accent_text(),
        false => theme::pick(Color::from_rgb8(0x6c, 0xcf, 0x9f), Color::from_rgb8(0x24, 0x86, 0x58)),
    }
}

/// What a mark is on, and the note below it.
fn words(mark: &Mark, hash: Option<ContentHash>) -> impl IntoView + use<> {
    let note = one_line(&mark.note, 160);
    let note = (!note.is_empty()).then(|| {
        Label::new(note).style(|s| s.width_full().min_width(0.0).text_ellipsis().color(theme::muted()).font_size(12.0))
    });
    Stack::vertical()
        .children((Label::new(name_of(mark, hash)).style(|s| s.width_full().min_width(0.0).text_ellipsis()),))
        .children(maybe(note))
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).gap(2.0))
}

fn row(reader: &Rc<Reader>, mark: &Mark, page: usize, index: usize, cursor: RwSignal<usize>) -> AnyView {
    let (is_bookmark, number) = (is_bookmark(mark), mark.number);
    let hash = reader.marks().and_then(|marks| marks.hash.get_untracked());
    let label = format!("{}, page {}. {}", name_of(mark, hash), page + 1, one_line(&mark.note, 160));
    let chosen = reader.clone();
    let row = press_button()
        .children((
            icon(sign_of(mark), 14.0, move || sign_color(is_bookmark)),
            words(mark, hash),
            Label::new((page + 1).to_string()).style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0)),
        ))
        .on_click(move |_| choose(&chosen, number))
        .accessible_label(label);
    let id = row.id();
    Effect::new(move |was: Option<()>| {
        if cursor.get() == index && was.is_some() {
            id.scroll_to(None);
        }
    });
    let is_tall = !mark.note.trim().is_empty();
    row.style(move |s| {
        s.width_full()
            .height(if is_tall { 46.0 } else { 30.0 })
            .flex_shrink(0.0)
            .gap(9.0)
            .padding_horiz(8.0)
            .items_center()
            .justify_start()
            .border_radius(6.0)
            .font_size(12.5)
            .color(theme::text())
            .apply_if(cursor.get() == index, |s| s.background(theme::active()))
            .apply_if(cursor.get() != index, |s| s.hover(|s| s.background(theme::hover())))
            .focus_ring()
    })
    .into_any()
}

/// What is known of where a mark from before is now.
fn whereabouts(places: Option<&Places>, looked: Option<usize>) -> String {
    let Some(places) = places else { return "Looking for it…".into() };
    let page = |at: usize| places.best[at].span.start.page + 1;
    let around = |at: usize| {
        let place = &places.best[at];
        match (place.is_altered, place.is_same_around) {
            (true, _) => "some of the words changed",
            (false, true) => "the same text around it",
            (false, false) => "other text around it",
        }
    };
    match (places.best.len(), looked) {
        (0, _) => "These words are not in this version.".into(),
        (1, _) => format!("On page {}, with {}.", page(0), around(0)),
        (count, Some(at)) => format!("{} of {count}: page {}, with {}.", at + 1, page(at), around(at)),
        (count, None) if places.count > count => {
            format!("In {} places. The {count} most alike can be looked at.", places.count)
        }
        (count, None) => format!("In {count} places."),
    }
}

fn earlier_row(reader: &Rc<Reader>, marks: &Rc<Marks>, mark: &Mark) -> AnyView {
    let (number, kind) = (mark.number, mark.kind);
    let (places, looked) = (marks.places, marks.looked);
    let at = move || looked.with(|looked| looked.get(&number).copied());
    let said = text(move || places.with(|places| whereabouts(places.get(&number), at())));
    let found = Memo::new(move |_| places.with(|places| places.get(&number).map_or(0, |places| places.best.len())));
    // One of several is attached only after it was looked at.
    let is_clear = Memo::new(move |_| {
        places.with(|places| {
            places.get(&number).is_some_and(|places| places.best.len() == 1 && places.best[0].is_same_around)
        })
    });
    let act = |act: fn(&Rc<Reader>, i64)| {
        let reader = reader.clone();
        move || act(&reader, number)
    };
    let shown = move || if found.get() > 1 && at().is_some() { "Show the next".into() } else { "Show".into() };
    let look = button(
        None,
        shown,
        Emphasis::Quiet,
        move || found.get() > 0,
        act(|reader, number| reader.look_at_place(number)),
    );
    let attach = button(
        None,
        || "Attach here".into(),
        Emphasis::Quiet,
        move || found.get() > 0 && (is_clear.get() || at().is_some()),
        act(|reader, number| reader.attach_to_place(number)),
    );
    let selection = reader.selection;
    let by_hand = match kind {
        MarkKind::Passage => button(
            None,
            || "Attach to selection".into(),
            Emphasis::Quiet,
            move || selection.with(Option::is_some),
            act(|reader, number| reader.attach_to_selection(number)),
        )
        .into_any(),
        MarkKind::Page => {
            let act = act(|reader, number| reader.attach_to_page(number));
            button(None, || "Attach to this page".into(), Emphasis::Quiet, || true, act).into_any()
        }
    };
    let removed = marks.clone();
    let remove = icon_button(icon::TRASH, "Remove", move || removed.remove(number));
    let top = Stack::horizontal()
        .children((icon(sign_of(mark), 14.0, theme::subtle), words(mark, None), remove))
        .style(|s| s.width_full().gap(9.0).items_center());
    let actions = Stack::horizontal()
        .children((look, attach, by_hand))
        .style(|s| s.width_full().gap(0.0).items_center().margin_left(-10.0));
    Stack::vertical()
        .children((
            top,
            said.style(|s| s.width_full().color(theme::muted()).font_size(12.0).line_height(1.4).text_wrap()),
            actions,
        ))
        .style(|s| {
            s.width_full()
                .gap(3.0)
                .padding_left(8.0)
                .padding_right(2.0)
                .padding_vert(6.0)
                .border_radius(6.0)
                .font_size(12.5)
        })
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_beside_what_it_is_about_and_never_outside() {
        let pane = Size::new(600.0, 700.0);
        let below = beside(Rect::new(100.0, 100.0, 400.0, 140.0), 180.0, EDGE, pane);
        assert_eq!(below, Point::new(88.0, 148.0));
        let above = beside(Rect::new(500.0, 600.0, 590.0, 640.0), 180.0, EDGE, pane);
        assert_eq!(above, Point::new(600.0 - EDGE - WIDTH, 600.0 - GAP - 180.0));
        // What is about a whole page leaves room only over it.
        let over = beside(Rect::new(0.0, 0.0, 600.0, 700.0), 180.0, EDGE, pane);
        assert!(over.y + 180.0 <= 700.0 && over.x >= 0.0);
        // However low the pane became since it was opened.
        for height in (40..400).map(f64::from) {
            for is_trouble in [false, true] {
                let shape = Shape::of(180.0, height, theme::PANE_HEADER, is_trouble);
                let at =
                    beside(Rect::new(100.0, 300.0, 400.0, 340.0), shape.height, shape.edge, Size { height, ..pane });
                assert!(at.y > -theme::PANE_HEADER && at.y + shape.height < height, "{at} in {height}");
                let head = if shape.has_head { HEAD } else { 0.0 };
                let foot = if shape.has_foot { FOOT } else { 0.0 };
                let is_enough = shape.height - head - foot >= LEAST;
                assert!(is_enough || is_trouble && !shape.has_head, "no text is left in {height}");
                assert!(shape.has_foot || !is_trouble);
            }
        }
    }
}
