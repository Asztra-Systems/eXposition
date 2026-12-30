//! A text from Lean whose parts can be looked into, in an editor that is only read.
//! So any of it can be selected and copied, too.
//!
//! What was pressed counts only if the same text is still there when the button is let
//! go of. Hovering over it moves neither the caret nor the keyboard.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::lean::rich::Rich;
use floem::kurbo::{Point, Size, Vec2};
use floem::prelude::*;
use floem::ui_events::pointer::PointerButton;
use floem::views::editor::Editor;
use floem::views::editor::command::CommandExecuted;
use floem::views::editor::core::cursor::CursorAffinity;
use floem::views::editor::keypress::{KeypressKey, KeypressMap};
use floem::views::editor::text::{Document, WrapMethod};
use floem::views::editor::text_document::TextDocument;
use floem::views::scroll::{ScrollClass, ScrollHandleClass};

use crate::lean_style::GoalStyle;
use crate::popup;
use crate::source::is_there;
use crate::theme;

/// The pointer may tremble so far between press and release.
const STILL: f64 = 4.0;

/// What is done to a sheet.
pub enum Gesture {
    /// The pointer is over this letter now, or over none.
    Over(Option<usize>),
    Press(usize),
    /// The same with the Control key.
    Follow(usize),
    /// The other button, over a letter or over none, at this place of the window.
    Menu(Option<usize>, Point),
}

pub struct Sheet {
    /// What is shown. Its parts are those of the text that Lean read last.
    pub rich: RwSignal<Rc<Rich>>,
    text: Memo<String>,
    editor: RefCell<Option<Editor>>,
    /// Its corner in the window.
    origin: RwSignal<Point>,
    /// The part that is pointed out.
    pub marked: RwSignal<Option<Range<usize>>>,
    /// How high all of it is.
    pub height: RwSignal<f64>,
    over: Cell<Option<usize>>,
    pressed: RefCell<Option<Pressed>>,
}

/// Where the button went down, and on what.
struct Pressed(Point, Rc<Rich>);

impl Pressed {
    /// Whether letting go of it here is a click on the same thing. A goal that has come
    /// since is another one, even if it reads the same.
    fn is_click(&self, now: Point, shown: &Rc<Rich>) -> bool {
        Rc::ptr_eq(&self.1, shown) && (now - self.0).hypot() < STILL
    }
}

impl Sheet {
    pub fn new(scope: Scope) -> Rc<Self> {
        let rich = scope.create_rw_signal(Rc::new(Rich::default()));
        Rc::new(Self {
            rich,
            text: scope.create_memo(move |_| rich.with(|rich| rich.text.clone())),
            editor: RefCell::default(),
            origin: scope.create_rw_signal(Point::ZERO),
            marked: scope.create_rw_signal(None),
            height: scope.create_rw_signal(crate::lean_style::ROW.into()),
            over: Cell::default(),
            pressed: RefCell::default(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.text.with(String::is_empty)
    }

    pub fn copied(&self) -> String {
        self.rich.with_untracked(|rich| rich.text.clone())
    }

    fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone().filter(is_there)
    }

    pub fn focus(&self) {
        if let Some(id) = self.editor().and_then(|editor| editor.editor_view_id.get_untracked()) {
            id.request_focus();
        }
    }

    pub fn caret(&self) -> usize {
        self.editor().map_or(0, |editor| editor.cursor.with_untracked(|cursor| cursor.offset()))
    }

    /// What is selected, if anything is.
    pub fn selected(&self) -> Option<String> {
        let editor = self.editor()?;
        let (start, end) = editor.cursor.with_untracked(|cursor| cursor.get_selection())?;
        let range = start.min(end)..start.max(end);
        self.rich.with_untracked(|rich| rich.text.get(range).map(str::to_owned)).filter(|text| !text.is_empty())
    }

    /// Where something of this size goes for a letter, from this corner of the window.
    pub fn beside(&self, about: usize, origin: Point, window: Size, size: Size) -> Point {
        self.editor().map_or(Point::ZERO, |editor| popup::beside(&editor, about, origin, window, size))
    }

    /// The letter under a point. An offset is a place between two of them, and the
    /// nearest one can be on the far side of the letter that is pointed at.
    fn letter_at(&self, point: Point) -> Option<usize> {
        let editor = self.editor()?;
        let offset = popup::offset_at(&editor, self.origin.get_untracked(), point)?;
        let view = editor.viewport.get_untracked();
        let within = point + self.origin.get_untracked().to_vec2() - editor.window_origin.get_untracked().to_vec2();
        let (x, y) = (within.x + view.x0, within.y + view.y0);
        let (above, _) = editor.points_of_offset(offset, CursorAffinity::Forward);
        self.rich.with_untracked(|rich| {
            let is_before = x < above.x || y < above.y;
            let letter = if is_before { rich.text.get(..offset)?.char_indices().next_back()?.0 } else { offset };
            rich.text.get(letter..)?.starts_with(|c: char| c != '\n').then_some(letter)
        })
    }
}

/// `keys` gets those that the text itself has no use for, and says which it used.
pub fn view<G: Fn(Gesture) + 'static, K: Fn(&KeypressKey) -> bool + 'static>(
    sheet: &Rc<Sheet>,
    name: &'static str,
    on: G,
    keys: K,
) -> impl IntoView + use<G, K> {
    let usual = KeypressMap::default();
    let editor = TextEditor::with_key_handler("", move |editor, key: &KeypressKey| {
        if keys(key) { CommandExecuted::Yes } else { usual.handle_keypress(editor, key) }
    })
    .read_only()
    .editor_style(|s| {
        s.hide_gutter(true)
            .wrap_method(WrapMethod::EditorWidth)
            .cursor_color(theme::muted())
            .selection_color(theme::selection())
            .scroll_beyond_last_line(false)
    });
    let shown = editor.editor().clone();
    show(shown.clone(), sheet.text);
    let (measured, height, text) = (shown.clone(), sheet.height, sheet.text);
    Effect::new(move |_| {
        text.track();
        measured.screen_lines.track();
        let width = measured.viewport.get().width();
        // Before it has its place, every letter would be a line.
        if width > 40.0 {
            let rows = Effect::untrack(|| measured.last_vline().get()) + 1;
            let now = rows as f64 * f64::from(crate::lean_style::ROW);
            if height.get_untracked() != now {
                height.set(now);
            }
        }
    });
    sheet.editor.replace(Some(shown));
    let on = Rc::new(on);
    let (moved, moving) = (sheet.clone(), on.clone());
    let (left, leaving) = (sheet.clone(), on.clone());
    let (down, menu) = (sheet.clone(), on.clone());
    let (up, act) = (sheet.clone(), on);
    let editor = xvc_core::blink_with_keyboard(editor)
        .accessible_label(name)
        .on_event_cont(listener::PointerMove, move |_, e| {
            let over = moved.letter_at(e.current.logical_point()).filter(|_| e.current.buttons.is_empty());
            if moved.over.replace(over) != over {
                moving(Gesture::Over(over));
            }
        })
        .on_event_cont(listener::PointerLeave, move |_, _| {
            if left.over.take().is_some() {
                leaving(Gesture::Over(None));
            }
        })
        .on_event_cont(listener::PointerDown, move |_, e| {
            let point = e.state.logical_point();
            if e.button == Some(PointerButton::Secondary) {
                let at = down.origin.get_untracked() + point.to_vec2();
                menu(Gesture::Menu(down.letter_at(point), at));
            } else {
                down.pressed.replace(Some(Pressed(point, down.rich.get_untracked())));
            }
        })
        .on_event_cont(listener::PointerUp, move |_, e| {
            let Some(pressed) = up.pressed.take() else { return };
            let now = e.state.logical_point();
            let is_click = pressed.is_click(now, &up.rich.get_untracked()) && up.selected().is_none();
            if let Some(letter) = up.letter_at(now).filter(|_| is_click) {
                act(if e.state.modifiers.ctrl() { Gesture::Follow(letter) } else { Gesture::Press(letter) });
            }
        })
        .style(|s| {
            s.absolute()
                .size_full()
                .color(theme::text())
                .class(ScrollClass, |s| s.scrollbar_width(6.0))
                .class(ScrollHandleClass, |s| s.background(theme::scrollbar()).border_radius(3.0))
        });
    let (painted, origin) = (sheet.clone(), sheet.origin);
    Stack::new()
        .children((
            Canvas::new(move |cx, _| {
                let (Some(range), Some(editor)) = (painted.marked.get(), painted.editor()) else { return };
                popup::each_row(&editor, painted.origin.get(), |row| {
                    if let Some((from, to)) = row.span(&range) {
                        let mark = row.rect(from - 2.0, to + 2.0).inset(-1.0).to_rounded_rect(4.0);
                        cx.fill(&mark, theme::accent_strong(), 0.0);
                    }
                });
            })
            .style(|s| s.absolute().size_full()),
            editor,
        ))
        .on_event_cont(listener::VisualChanged, move |_, change| origin.set(change.visual_window_origin()))
}

/// Show a text in an editor, each time as a new document.
fn show(editor: Editor, text: Memo<String>) {
    let owner = Scope::current();
    // What still listens to a document ends with it, and the editor's own view
    // is among that until it has seen the next one. So the last few are kept.
    const KEPT: usize = 3;
    let shown = RefCell::new(VecDeque::<Scope>::new());
    Effect::new(move |_| {
        let text = text.get();
        // The colours belong to the document's style.
        theme::appearance();
        Effect::untrack(|| {
            let scope = owner.create_child();
            let document: Rc<dyn Document> = scope.enter(|| Rc::new(TextDocument::new(scope, text)));
            editor.update_doc(document.clone(), Some(Rc::new(GoalStyle::new(document))));
            editor.scroll_to.set(Some(Vec2::ZERO));
            let mut shown = shown.borrow_mut();
            shown.push_back(scope);
            if shown.len() > KEPT
                && let Some(old) = shown.pop_front()
            {
                old.dispose();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_does_not_act_on_what_came_before_the_release() {
        let goal = |text: &str| Rc::new(Rich::plain(text));
        let (point, old) = (Point::new(10.0, 10.0), goal("⊢ shift n = n + 1"));
        let pressed = Pressed(point, old.clone());
        assert!(pressed.is_click(point + Vec2::new(1.0, 1.0), &old));
        assert!(!pressed.is_click(point, &goal("⊢ shift n = n + 2")), "another goal");
        assert!(!pressed.is_click(point, &goal("⊢ shift n = n + 1")), "it reads the same and is another one");
        assert!(!pressed.is_click(point + Vec2::new(30.0, 0.0), &old), "that was a selection");
    }

    #[test]
    fn an_editor_goes_on_showing_a_text_that_changes() {
        Scope::new().enter(|| {
            let editor = TextEditor::new("").editor().clone();
            editor.viewport.set(floem::kurbo::Rect::new(0.0, 0.0, 500.0, 200.0));
            // As a view does, which paints itself again.
            let painted = RwSignal::new(0);
            let lines = editor.screen_lines;
            Effect::new(move |_| painted.set(lines.with(|lines| lines.iter_lines_y().count())));
            let sheet = RwSignal::new("⊢ z".to_owned());
            show(editor, Memo::new(move |_| sheet.get()));
            for (text, count) in [("x : y\n⊢ z", 2), ("", 1), ("a\nb\nc", 3), ("a", 1), ("a\nb", 2), ("⊢ z", 1)] {
                sheet.set(text.into());
                assert_eq!(painted.get_untracked(), count, "{text:?}");
            }
        });
    }
}
