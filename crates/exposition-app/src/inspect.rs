//! The card about a part of a goal: what it is, what is written about it, and the ways
//! on from there.
//!
//! It begins with the innermost part at a place. From there it goes to the larger ones
//! around it, or deeper into its type. All of it is about one text. When that changes,
//! the card is gone, and nothing that was pressed in it does anything any more.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use exposition_workspace::lean::rich::{Details, Part, Rich};
use exposition_workspace::lean::session::{Asked, Asker, Query, Reply};
use floem::Clipboard;
use floem::kurbo::{Point, Size};
use floem::prelude::*;

use crate::hover;
use crate::lean::{Lean, LeanFile};
use crate::sheet::{self, Gesture, Sheet};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, quiet_scroll, spacer, text};

/// How long the pointer rests before it asks.
const REST: Duration = Duration::from_millis(350);
/// How long it may take from a part to the card about it.
const CROSSING: Duration = Duration::from_millis(220);
/// More rows of a type than this are scrolled through.
const TALLEST: f64 = 160.0;

#[derive(Clone)]
enum Answer {
    Waiting,
    Said(Rc<Details>),
    /// For this reason there is none.
    Nothing(String),
}

/// The parts around one place, the innermost first, and the one that is meant.
#[derive(Clone)]
struct Step {
    parts: Rc<Vec<Part>>,
    /// What they are parts of.
    of: Rc<Rich>,
    level: usize,
    answer: Answer,
}

/// What is being looked into.
#[derive(Clone)]
struct Looking {
    file: Weak<LeanFile>,
    /// The place in the file whose goals these are.
    offset: usize,
    sheet: Rc<Sheet>,
    /// The letter of the sheet that it began with.
    letter: usize,
    /// Each one deeper than the one before.
    steps: Vec<Step>,
    /// It was pressed, so it stays when the pointer goes elsewhere.
    is_held: bool,
    note: Option<String>,
}

impl Looking {
    fn step(&self) -> &Step {
        &self.steps[self.steps.len() - 1]
    }
}

pub struct Inspector {
    looking: RwSignal<Option<Looking>>,
    /// What is said about the part, which can be looked into in turn.
    signature: Rc<Sheet>,
    details: Cell<Option<i64>>,
    jump: Cell<Option<i64>>,
    /// Tells timers whether the pointer has moved on.
    pointing: Cell<u64>,
    is_on_card: Cell<bool>,
    watching: RefCell<Option<Scope>>,
    scope: Scope,
}

impl Inspector {
    pub fn new(scope: Scope) -> Self {
        Self {
            looking: scope.create_rw_signal(None),
            signature: Sheet::new(scope),
            details: Cell::default(),
            jump: Cell::default(),
            pointing: Cell::default(),
            is_on_card: Cell::default(),
            watching: RefCell::default(),
            scope,
        }
    }

    pub fn is_open(&self) -> bool {
        self.looking.with_untracked(Option::is_some)
    }

    pub fn close(&self) {
        self.pointing.set(self.pointing.get() + 1);
        self.details.set(None);
        self.jump.set(None);
        self.is_on_card.set(false);
        if let Some(looking) = self.looking.try_update(Option::take).flatten() {
            looking.sheet.marked.set(None);
        }
        self.signature.rich.set(Rc::default());
        if let Some(watching) = self.watching.take() {
            Timer::after(Duration::ZERO, move || watching.dispose());
        }
    }

    /// The pointer is over a letter of some goals, or over none.
    pub fn point(
        self: &Rc<Self>,
        lean: &Rc<Lean>,
        (file, offset): (&Rc<LeanFile>, usize),
        sheet: &Rc<Sheet>,
        letter: Option<usize>,
    ) {
        if self.looking.with_untracked(|looking| looking.as_ref().is_some_and(|looking| looking.is_held)) {
            return;
        }
        let turn = self.pointing.get() + 1;
        self.pointing.set(turn);
        let this = Rc::downgrade(self);
        let still = move || this.upgrade().filter(|this| this.pointing.get() == turn);
        let gone = still.clone();
        Timer::after(CROSSING, move || {
            if let Some(this) = gone().filter(|this| !this.is_on_card.get()) {
                let looking = this.looking.with_untracked(Option::is_some);
                if looking {
                    let turn = this.pointing.get();
                    this.close();
                    // What it rests on now is still to be asked about.
                    this.pointing.set(turn);
                }
            }
        });
        let Some(letter) = letter else { return };
        let (lean, file, sheet) = (Rc::downgrade(lean), Rc::downgrade(file), sheet.clone());
        Timer::after(REST, move || {
            if let (Some(this), Some(lean), Some(file)) = (still(), lean.upgrade(), file.upgrade()) {
                this.look_into(&lean, (&file, offset), &sheet, letter, false);
            }
        });
    }

    /// Say what is at a letter of some goals. Returns whether anything is.
    pub fn look_into(
        self: &Rc<Self>,
        lean: &Rc<Lean>,
        (file, offset): (&Rc<LeanFile>, usize),
        sheet: &Rc<Sheet>,
        letter: usize,
        is_held: bool,
    ) -> bool {
        let of = sheet.rich.get_untracked();
        let parts: Vec<Part> = of.parts_at(letter).into_iter().cloned().collect();
        let path = file.file.path();
        // The text can have changed a moment ago.
        if !parts.first().is_some_and(|part| file.workspace.is_current(&part.handle, &path)) {
            return false;
        }
        let known = self.looking.with_untracked(|looking| {
            looking.as_ref().is_some_and(|looking| {
                let first = &looking.steps[0];
                Rc::ptr_eq(&looking.sheet, sheet) && looking.steps.len() == 1 && first.parts[first.level] == parts[0]
            })
        });
        if known {
            self.looking.update(|looking| {
                if let Some(looking) = looking {
                    looking.is_held |= is_held;
                }
            });
            return true;
        }
        self.close();
        let steps = vec![Step { parts: Rc::new(parts), of, level: 0, answer: Answer::Waiting }];
        let (sheet, note) = (sheet.clone(), None);
        self.looking.set(Some(Looking { file: Rc::downgrade(file), offset, sheet, letter, steps, is_held, note }));
        self.watch(file);
        self.ask(lean);
        true
    }

    /// Be gone as soon as the text is another, or what is shown.
    fn watch(self: &Rc<Self>, file: &Rc<LeanFile>) {
        let scope = self.scope.create_child();
        self.watching.replace(Some(scope));
        let Some(sheet) = self.looking.with_untracked(|looking| Some(looking.as_ref()?.sheet.clone())) else { return };
        let (this, revision, status) = (Rc::downgrade(self), file.file.revision, file.workspace.status);
        scope.create_effect(move |before: Option<()>| {
            revision.track();
            status.track();
            sheet.rich.track();
            if let Some(this) = this.upgrade().filter(|_| before.is_some()) {
                Effect::untrack(|| this.close());
            }
        });
    }

    /// Point out the part that is meant and ask what it is.
    fn ask(&self, lean: &Rc<Lean>) {
        let Some(looking) = self.looking.get_untracked() else { return };
        let (step, part) = (looking.step(), &looking.step().parts[looking.step().level]);
        if looking.steps.len() == 1 {
            looking.sheet.marked.set(Some(part.range.clone()));
        }
        self.jump.set(None);
        if let Answer::Said(details) = &step.answer {
            return self.signature.rich.set(Rc::new(details.signature()));
        }
        let Some(file) = looking.file.upgrade() else { return self.close() };
        let query = Query::Inspect(part.handle.clone());
        let id = lean.ask(&file.workspace, query, Asker::Card, &file.file.path(), looking.offset);
        self.details.set(id);
        if id.is_none() {
            self.close();
        }
    }

    pub fn answered(self: &Rc<Self>, lean: &Rc<Lean>, asked: &Asked, reply: Option<Reply>) {
        if self.details.get() == Some(asked.id) {
            self.details.set(None);
            let answer = match reply {
                Some(Reply::Details(details)) if details.kind.is_some() || details.expression.is_some() => {
                    Answer::Said(Rc::from(details))
                }
                Some(Reply::Refused(refusal)) => Answer::Nothing(refusal.message),
                Some(_) => Answer::Nothing("Lean says nothing about this part.".into()),
                None => return self.close(),
            };
            let said = match &answer {
                Answer::Said(details) => details.signature(),
                _ => Rich::default(),
            };
            Effect::batch(|| {
                self.signature.rich.set(Rc::new(said));
                self.change(|looking| {
                    if let Some(step) = looking.steps.last_mut() {
                        step.answer = answer;
                    }
                });
            });
        } else if self.jump.get() == Some(asked.id) {
            self.jump.set(None);
            match reply {
                Some(Reply::Definition(places)) if !places.is_empty() => {
                    self.close();
                    lean.go(&places[0]);
                }
                Some(Reply::Refused(refusal)) => self.change(|looking| looking.note = Some(refusal.message)),
                Some(_) => self.change(|looking| looking.note = Some("Lean knows no definition for this.".into())),
                None => self.close(),
            }
        }
    }

    fn change(&self, change: impl FnOnce(&mut Looking)) {
        self.looking.update(|looking| {
            if let Some(looking) = looking {
                change(looking);
            }
        });
    }

    /// Go to the part around this one, or back to a smaller one.
    fn step_out(&self, lean: &Rc<Lean>, is_out: bool) {
        self.change(|looking| {
            looking.is_held = true;
            looking.note = None;
            if let Some(step) = looking.steps.last_mut() {
                let level = if is_out { step.level + 1 } else { step.level.wrapping_sub(1) };
                if level < step.parts.len() {
                    (step.level, step.answer) = (level, Answer::Waiting);
                }
            }
        });
        self.ask(lean);
    }

    /// Look into a part of what is said here.
    fn go_deeper(&self, lean: &Rc<Lean>, letter: usize) {
        let of = self.signature.rich.get_untracked();
        let parts: Vec<Part> = of.parts_at(letter).into_iter().cloned().collect();
        if parts.is_empty() {
            return;
        }
        self.change(|looking| {
            looking.is_held = true;
            looking.note = None;
            looking.steps.push(Step { parts: Rc::new(parts), of, level: 0, answer: Answer::Waiting });
        });
        self.ask(lean);
    }

    /// Undo the last step, or close the card after the first. Returns whether there
    /// was a card.
    pub fn back_out(&self, lean: &Rc<Lean>) -> bool {
        let depth = self.looking.with_untracked(|looking| looking.as_ref().map_or(0, |looking| looking.steps.len()));
        match depth {
            0 => return false,
            1 => self.close(),
            _ => {
                self.change(|looking| _ = looking.steps.pop());
                self.ask(lean);
            }
        }
        true
    }

    /// Go to where the part is defined.
    pub fn follow(&self, lean: &Rc<Lean>) {
        let Some(looking) = self.looking.get_untracked() else { return };
        let (step, file) = (looking.step(), looking.file.upgrade());
        let Some(file) = file else { return self.close() };
        let query = Query::Jump(step.parts[step.level].handle.clone());
        let id = lean.ask(&file.workspace, query, Asker::Card, &file.file.path(), looking.offset);
        self.jump.set(id);
        if id.is_none() {
            self.close();
        }
    }

    fn copy(&self) {
        if let Some(looking) = self.looking.get_untracked() {
            let step = looking.step();
            let _ = Clipboard::set_contents(step.of.text[step.parts[step.level].range.clone()].to_owned());
        }
    }

    /// Keys while a sheet of goals has the keyboard. Returns whether it was one.
    pub fn key(&self, lean: &Rc<Lean>, key: &Key) -> bool {
        if !self.is_open() {
            return false;
        }
        match key {
            Key::Named(NamedKey::ArrowUp) => self.step_out(lean, true),
            Key::Named(NamedKey::ArrowDown) => self.step_out(lean, false),
            Key::Named(NamedKey::F12) => self.follow(lean),
            Key::Named(NamedKey::Escape | NamedKey::Backspace) => _ = self.back_out(lean),
            _ => return false,
        }
        true
    }
}

/// The card, over the pane whose corner is at `origin`.
pub fn view(lean: &Rc<Lean>, origin: RwSignal<Point>) -> impl IntoView + use<> {
    let card = lean.card.clone();
    let looking = card.looking;
    let (signature, height) = (card.signature.clone(), RwSignal::new(120.0));
    let (deeper, of) = (card.clone(), Rc::downgrade(lean));
    let (keys, keyed) = (card.clone(), Rc::downgrade(lean));
    let said = sheet::view(
        &signature,
        "What this part is",
        move |gesture| {
            let Some(lean) = of.upgrade() else { return };
            match gesture {
                Gesture::Press(letter) => deeper.go_deeper(&lean, letter),
                Gesture::Follow(letter) => {
                    deeper.go_deeper(&lean, letter);
                    deeper.follow(&lean);
                }
                Gesture::Over(_) | Gesture::Menu(..) => {}
            }
        },
        move |key| keyed.upgrade().is_some_and(|lean| keys.key(&lean, &key.key)),
    );
    let signature = signature.height;
    let said = Stack::new().children(said.style(|s| s.absolute().size_full())).style(move |s| {
        let is_said = looking
            .with(|looking| looking.as_ref().is_some_and(|looking| matches!(looking.step().answer, Answer::Said(_))));
        s.width_full().height(signature.get().min(TALLEST)).flex_shrink(0.0).apply_if(!is_said, |s| s.hide())
    });
    let more = Stack::vertical()
        .children(move || {
            looking.with(|looking| {
                let Some(looking) = looking else { return Vec::new() };
                let mut parts = match &looking.step().answer {
                    Answer::Waiting => vec![quiet("Asking Lean…").into_any()],
                    Answer::Nothing(reason) => vec![quiet(reason).into_any()],
                    Answer::Said(details) => details.words.as_deref().map(hover::view).unwrap_or_default(),
                };
                parts.extend(looking.note.as_deref().map(|note| quiet(note).into_any()));
                parts
            })
        })
        .style(move |s| {
            let is_empty = looking.with(|looking| {
                looking.as_ref().is_none_or(|looking| {
                    let has_words = !matches!(&looking.step().answer, Answer::Said(details) if details.words.is_none());
                    looking.note.is_none() && !has_words
                })
            });
            s.width_full().gap(8.0).apply_if(is_empty, |s| s.hide())
        });
    let way = |label: &'static str, is_there: fn(&Looking) -> bool, act: fn(&Inspector, &Rc<Lean>)| {
        let (card, lean) = (card.clone(), Rc::downgrade(lean));
        let is_shown = Memo::new(move |_| looking.with(|looking| looking.as_ref().is_some_and(is_there)));
        button(
            None,
            move || label.into(),
            Emphasis::Quiet,
            || true,
            move || {
                if let Some(lean) = lean.upgrade() {
                    act(&card, &lean);
                }
            },
        )
        .style(move |s| s.apply_if(!is_shown.get(), |s| s.hide()))
    };
    let ways = Stack::horizontal()
        .children((
            way("Definition", |_| true, Inspector::follow),
            way(
                "Larger",
                |looking| looking.step().level + 1 < looking.step().parts.len(),
                |card, lean| {
                    card.step_out(lean, true);
                },
            ),
            way("Smaller", |looking| looking.step().level > 0, |card, lean| card.step_out(lean, false)),
            way("Back", |looking| looking.steps.len() > 1, |card, lean| _ = card.back_out(lean)),
            way("Copy", |_| true, |card, _| card.copy()),
            spacer(),
            text(move || {
                looking.with(|looking| {
                    let Some(step) = looking.as_ref().map(Looking::step).filter(|step| step.parts.len() > 1) else {
                        return String::new();
                    };
                    format!("Part {} of {}", step.level + 1, step.parts.len())
                })
            })
            .style(|s| s.color(theme::subtle()).font_size(12.0).flex_shrink(0.0)),
        ))
        .style(|s| s.width_full().gap(2.0).items_center().font_family(theme::SANS.to_owned()));
    let content = Stack::vertical()
        .children((said, more, ways))
        .on_event_cont(listener::LayoutChanged, move |_, e| height.set(e.new_box.height()))
        .style(|s| s.width_full().gap(8.0).padding_horiz(12.0).padding_top(10.0).padding_bottom(6.0));
    let (entered, left, window) = (card.clone(), card.clone(), lean.window);
    let framed = quiet_scroll(Scroll::new(content))
        .on_event_cont(listener::PointerEnter, move |_, _| entered.is_on_card.set(true))
        .on_event_cont(listener::PointerLeave, move |_, _| {
            left.is_on_card.set(false);
            let is_held = left.looking.with_untracked(|looking| looking.as_ref().is_none_or(|looking| looking.is_held));
            if !is_held {
                left.close();
            }
        })
        .style(move |s| {
            let width = hover::WIDTH.min(window.get().width - 24.0);
            let s = s.absolute().width(width).max_height(hover::HEIGHT).border_radius(9.0);
            let s = s.background(theme::raised()).ring(theme::border_strong().with_alpha(0.45)).floating();
            let Some((sheet, letter)) = looking.with(|now| now.as_ref().map(|now| (now.sheet.clone(), now.letter)))
            else {
                return s.hide();
            };
            let size = Size::new(width, height.get().min(hover::HEIGHT));
            let at = sheet.beside(letter, origin.get(), window.get(), size);
            s.inset_left(at.x).inset_top(at.y)
        });
    // Its place is told from the corner of the pane.
    Overlay::new().children(framed).style(|s| s.absolute().inset_left(0.0).inset_top(0.0))
}

fn quiet(said: &str) -> impl IntoView + use<> {
    Label::new(said.to_owned()).style(|s| {
        s.width_full()
            .min_width(0.0)
            .text_wrap()
            .font_family(theme::SANS.to_owned())
            .font_size(12.5)
            .line_height(1.45)
            .color(theme::muted())
    })
}
