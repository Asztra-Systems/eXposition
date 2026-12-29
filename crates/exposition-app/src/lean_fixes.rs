//! What Lean would write instead: `exact?` and the like say what they found, and one of
//! those can be put in their place.
//!
//! What is offered is about one text. It goes with the next edit, and what is taken is
//! checked against the text once more. It is one edit, which one undo takes back.

use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::lean::edits::{Change, Refused};
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::lean::session::{Query, Reply};
use floem::prelude::*;

use crate::lean_editor::LeanView;
use crate::theme::{self, StyleExt};
use crate::widgets::text;

const WIDTH: f64 = 460.0;
const ROW: f64 = 26.0;
/// More than these are not read by anyone.
const ROWS: usize = 9;

#[derive(Clone, PartialEq)]
struct Fix {
    /// As it is offered, to be checked again.
    change: Change,
    edits: Vec<(Range<usize>, String)>,
    /// What is written, or what Lean calls it if that is nothing.
    label: String,
    /// What it replaces, and where that is.
    old: String,
    place: String,
}

#[derive(Clone, PartialEq)]
struct Offer {
    /// The letter that it stands below.
    at: usize,
    revision: u64,
    fixes: Vec<Fix>,
    selected: usize,
}

pub struct Fixes {
    offer: RwSignal<Option<Offer>>,
}

impl Fixes {
    pub fn new(scope: Scope) -> Self {
        Self { offer: scope.create_rw_signal(None) }
    }

    pub fn close(&self) {
        if self.offer.with_untracked(Option::is_some) {
            self.offer.set(None);
        }
    }

    /// The parts of the text that the one that is chosen would replace.
    pub fn marks(&self) -> Vec<Range<usize>> {
        self.offer.with(|offer| {
            let fix = offer.as_ref().and_then(|offer| offer.fixes.get(offer.selected));
            fix.map(|fix| fix.edits.iter().map(|(at, _)| at.clone()).collect()).unwrap_or_default()
        })
    }

    fn select(&self, step: impl FnOnce(usize, usize) -> usize) {
        self.offer.update(|offer| {
            if let Some(offer) = offer {
                offer.selected = step(offer.selected, offer.fixes.len());
            }
        });
    }
}

fn refusal(refused: Refused) -> &'static str {
    match refused {
        Refused::NotAnEdit => "What Lean offers here is more than an edit of this file, so it is not done.",
        Refused::Unversioned => "Lean does not say which text its suggestion is about, so it is not used.",
        Refused::Malformed => "Lean's suggestion cannot be read.",
        Refused::Stale => "The text has changed since. Ask again for what Lean suggests now.",
        Refused::Misplaced => "Lean's suggestion does not fit the text, so it is not used.",
    }
}

impl LeanView {
    /// Ask what Lean would write at the caret, or for one of its messages.
    pub fn ask_for_fixes(self: &Rc<Self>, about: Option<Range<usize>>) {
        let (Some(file), Some(lean)) = (self.file(), self.lean()) else { return };
        if file.is_foreign() {
            return self.say("This file belongs to a package and is only read.");
        }
        self.dismiss();
        let (text, caret) = (file.file.text(), self.caret.get_untracked());
        // What stands in the line of the caret is offered, and the one at the caret first.
        let start = text[..caret].rfind('\n').map_or(0, |end| end + 1);
        let line = start..start + text[start..].lines().next().unwrap_or_default().len();
        let (lines, range) = (Lines::of(&text), about.clone().unwrap_or(line));
        let span = Span { start: lines.position(range.start), end: lines.position(range.end) };
        let (view, revision) = (Rc::downgrade(self), file.file.log().revision());
        let turn = lean.asking.get() + 1;
        lean.asking.set(turn);
        lean.ask_then(
            &file,
            Query::Actions(span),
            if about.is_some() { range.start } else { caret },
            move |lean, reply| {
                let (Some(view), Some(reply)) = (view.upgrade(), reply) else { return };
                // Who went on with something else does not wait for this, and it would take
                // the keyboard from there.
                if lean.asking.get() != turn || view.caret.get_untracked() != caret {
                    return;
                }
                let actions = match reply {
                    Reply::Actions(actions) => actions,
                    Reply::Refused(refusal) if !refusal.is_unsupported() => return view.say(&refusal.to_string()),
                    _ => return view.say("This Lean makes no suggestions."),
                };
                let Some(file) = view.file().filter(|file| file.file.log().revision() == revision) else { return };
                let (text, path) = (file.file.text(), file.file.path());
                let lines = Lines::of(&text);
                let mut refused = None;
                let mut fixes = Vec::new();
                for action in actions {
                    let edits = action.change.as_ref().map_err(|refused| *refused);
                    let edits =
                        edits.and_then(|change| Ok((change.clone(), file.workspace.may_change(change, &path)?)));
                    let (change, edits) = match edits {
                        Ok(edits) => edits,
                        Err(reason) => {
                            refused = Some(reason);
                            continue;
                        }
                    };
                    let touches = |(at, _): &(Range<usize>, String)| {
                        about.as_ref().is_none_or(|about| at.start <= about.end && about.start <= at.end)
                    };
                    if !edits.iter().all(touches) {
                        continue;
                    }
                    let first = &edits[0];
                    let start = lines.position(first.0.start);
                    let written = edits.iter().map(|(_, new)| new.trim()).collect::<Vec<_>>().join(" … ");
                    fixes.push(Fix {
                        label: if written.is_empty() { action.title } else { written },
                        old: text[first.0.clone()].trim().to_owned(),
                        place: format!("Ln {}, Col {}", start.line + 1, column(&text, first.0.start)),
                        change,
                        edits,
                    });
                }
                if fixes.is_empty() {
                    return view.say(refused.map_or("Lean suggests nothing here.", refusal));
                }
                // The one that the caret is in is meant, if it is in one.
                let holds = |fix: &Fix| fix.edits.iter().any(|(at, _)| at.start <= caret && caret <= at.end);
                let selected = fixes.iter().position(holds).unwrap_or(0);
                view.fixes.offer.set(Some(Offer { at: fixes[selected].edits[0].0.start, revision, fixes, selected }));
                view.take_keyboard();
            },
        );
    }

    /// Put what was chosen into the text, if that is still the one it was made for.
    fn take_fix(self: &Rc<Self>, at: usize) {
        let Some(offer) = self.fixes.offer.try_update(Option::take).flatten() else { return };
        let (Some(file), Some(fix)) = (self.file(), offer.fixes.get(at)) else { return };
        let path = file.file.path();
        let is_same = file.file.log().revision() == offer.revision && !file.is_foreign();
        let edits = match file.workspace.may_change(&fix.change, &path) {
            Ok(edits) if is_same && edits == fix.edits => edits,
            Ok(_) => return self.say(refusal(Refused::Stale)),
            Err(refused) => return self.say(refusal(refused)),
        };
        let first = &edits[0];
        let caret = first.0.start + first.1.len();
        file.file.write_in(&edits);
        self.put_caret(caret);
        self.take_keyboard();
    }

    /// Use a key for what is offered.
    pub fn fixes_key(self: &Rc<Self>, key: &Key) -> bool {
        let Some(selected) = self.fixes.offer.with_untracked(|offer| Some(offer.as_ref()?.selected)) else {
            return false;
        };
        match key {
            Key::Named(NamedKey::ArrowDown) => self.fixes.select(|at, count| (at + 1) % count),
            Key::Named(NamedKey::ArrowUp) => self.fixes.select(|at, count| (at + count - 1) % count),
            Key::Named(NamedKey::Enter | NamedKey::Tab) => self.take_fix(selected),
            Key::Named(NamedKey::Escape) => self.fixes.close(),
            _ => return false,
        }
        true
    }
}

fn column(text: &str, offset: usize) -> usize {
    let start = text[..offset].rfind('\n').map_or(0, |end| end + 1);
    text[start..offset].chars().count() + 1
}

pub fn view(view: &Rc<LeanView>) -> impl IntoView + use<> {
    let offer = view.fixes.offer;
    // Only as many as fit, around the one that is chosen.
    let shown = Memo::new(move |_| {
        offer.with(|offer| {
            let Some(offer) = offer else { return Vec::new() };
            let first = (offer.selected + 1).saturating_sub(ROWS.div_ceil(2) + 1);
            let first = first.min(offer.fixes.len().saturating_sub(ROWS));
            let rows = offer.fixes.iter().enumerate().skip(first).take(ROWS);
            // Where it goes is said when that is not the same for all.
            let is_one = offer.fixes.iter().all(|fix| fix.place == offer.fixes[0].place);
            let place = |fix: &Fix| if is_one { String::new() } else { format!("{} · {}", fix.old, fix.place) };
            rows.map(|(at, fix)| (at, fix.label.clone(), place(fix), at == offer.selected)).collect::<Vec<_>>()
        })
    });
    let taken = view.clone();
    let rows = Stack::vertical()
        .children(move || {
            let row = |(at, label, place, is_selected): (usize, String, String, bool)| {
                let view = taken.clone();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                Stack::horizontal()
                    .children((
                        Label::new(label).style(|s| {
                            s.font_family(theme::MONO.to_owned())
                                .font_size(12.5)
                                .color(theme::text())
                                .flex_grow(1.0)
                                .flex_basis(0.0)
                                .min_width(0.0)
                                .text_ellipsis()
                        }),
                        Label::new(place).style(|s| s.color(theme::subtle()).font_size(11.5).flex_shrink(0.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| view.take_fix(at))
                    .style(move |s| {
                        s.width_full()
                            .height(ROW)
                            .gap(10.0)
                            .padding_horiz(8.0)
                            .items_center()
                            .border_radius(5.0)
                            .apply_if(is_selected, |s| s.background(theme::accent_strong()))
                            .apply_if(!is_selected, |s| s.hover(|s| s.background(theme::hover())))
                    })
            };
            shown.get().into_iter().map(row).collect::<Vec<_>>()
        })
        .style(|s| s.width_full());
    // All of the one that is chosen, since a row is cut off.
    let whole = Memo::new(move |_| {
        offer.with(|offer| {
            let Some(fix) = offer.as_ref().and_then(|offer| offer.fixes.get(offer.selected)) else {
                return (String::new(), String::new());
            };
            (
                fix.label.clone(),
                format!("In place of {} at {}", if fix.old.is_empty() { "nothing" } else { &fix.old }, fix.place),
            )
        })
    });
    let height = RwSignal::new(ROW);
    let is_long = move || whole.with(|(label, _)| label.contains('\n') || label.chars().count() > 50);
    let about = Stack::vertical()
        .children((
            text(move || whole.get().0).style(move |s| {
                s.width_full()
                    .text_wrap()
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.5)
                    .line_height(1.5)
                    .max_height(150.0)
                    .apply_if(!is_long(), |s| s.hide())
            }),
            text(move || whole.get().1)
                .style(|s| s.width_full().min_width(0.0).text_ellipsis().color(theme::subtle()).font_size(12.0)),
        ))
        .style(|s| s.width_full().gap(4.0).padding_horiz(8.0).padding_top(6.0).padding_bottom(4.0));
    let place = view.clone();
    let all = Stack::vertical()
        .children((rows, about))
        .on_event_cont(listener::LayoutChanged, move |_, e| height.set(e.new_box.height()))
        .on_event_stop(listener::PointerDown, |_, _| {});
    Overlay::new().children(all.style(move |s| {
        let s = s.absolute().width(WIDTH).padding(4.0).border_radius(9.0).background(theme::raised());
        let s = s.ring(theme::border_strong().with_alpha(0.45)).floating().font_family(theme::SANS.to_owned());
        let Some(at) = offer.with(|offer| offer.as_ref().map(|offer| offer.at)) else { return s.hide() };
        let at = place.beside(at, WIDTH, height.get());
        s.inset_left(at.x - 12.0).inset_top(at.y)
    }))
}
