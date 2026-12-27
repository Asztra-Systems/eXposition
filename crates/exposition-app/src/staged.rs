//! A conversation to look at: prepared questions and answers that go through the
//! same rows, bubbles and scrolling as Lemma's own. It exists only in builds for
//! development, and only a window started with `--conversation-demo` offers it.
//!
//! Nothing here is sent, recorded or computed. Lemma does not know of it.

mod roots;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::prelude::*;

use crate::conversation::{Conversation, Message};
use crate::lemma::incoming;
use crate::mascot::Mascot;
use crate::motion;
use crate::prose::{Ink, Level, Look, Span, live_prose, prose};
use crate::reply::{Code, Equation, Room, code, equation};
use crate::session::Session;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, press_button, spacer};
use roots::Roots;

thread_local!(static IS_ON: Cell<bool> = const { Cell::new(false) });

/// Offer the demonstration in this window.
pub fn turn_on() {
    IS_ON.set(true);
}

/// A part of an answer, in the order they arrive.
#[derive(Clone, Copy)]
enum Part {
    Text(&'static str),
    Sum,
    Figure,
    Python,
}

const QUESTION: &str = "Why does the sum in (7) vanish? Show me the geometry and a quick Python check.";
const ANSWER: [Part; 8] = [
    Part::Text(
        "Rotate all the roots by one step. You get the same set back, so the sum must stay fixed. The only vector \
         fixed by that rotation is **zero**.",
    ),
    Part::Text("Algebraically, take $ω = e^{2πi/n}$ with $n ≥ 2$. Since $ω^n = 1$ and $ω ≠ 1$,"),
    Part::Sum,
    Part::Text(
        "Here are the seven roots. Put the same arrows head to tail and the last one takes you back to the start.",
    ),
    Part::Figure,
    Part::Text("In Python, check the residual against a small tolerance to allow for rounding."),
    Part::Python,
    Part::Text("Here the residual is about $8.1 × 10^{−16}$. The geometric sum is exactly zero."),
];
const SHORT: [(&str, &[Part]); 2] = [
    (
        "Where does the extra r come from?",
        &[Part::Text("At radius $r$, a small angle $dθ$ sweeps out an arc of length $r dθ$.")],
    ),
    ("So if I double the radius…", &[Part::Text("Same angle, twice the arc length.")]),
];

const SUM: Equation = Equation {
    picture: include_str!("../assets/staged/equation.svg"),
    size: (157.28, 54.02),
    source: r"\sum_{k=0}^{n-1} \omega^k = \frac{1-\omega^n}{1-\omega} = 0.",
    spoken: "The sum for k from zero to n minus one of omega to the k equals one minus omega to the n over one minus \
             omega, which equals zero.",
};

/// How long the first words take to come, and each part after them.
const THOUGHT: Duration = Duration::from_millis(2600);
const PART: Duration = Duration::from_millis(550);

#[derive(Clone, Copy, PartialEq)]
enum Standing {
    Open,
    Done,
    Stopped,
}

/// One prepared answer and how much of it has arrived.
pub struct Reply {
    parts: &'static [Part],
    arrived: RwSignal<usize>,
    standing: RwSignal<Standing>,
    roots: Rc<Roots>,
}

impl Reply {
    fn new(scope: Scope, parts: &'static [Part], arrived: usize) -> Rc<Self> {
        let standing = if arrived < parts.len() { Standing::Open } else { Standing::Done };
        Rc::new(Self {
            parts,
            arrived: scope.create_rw_signal(arrived),
            standing: scope.create_rw_signal(standing),
            roots: Roots::new(scope),
        })
    }

    pub fn is_settled(&self) -> bool {
        self.standing.get_untracked() != Standing::Open
    }

    fn step(&self, conversation: &Conversation) {
        if self.is_settled() {
            return;
        }
        self.arrived.update(|arrived| *arrived += 1);
        if self.arrived.get_untracked() == self.parts.len() {
            self.standing.set(Standing::Done);
            conversation.count_open();
        }
    }

    fn stop(&self, conversation: &Conversation) {
        if !self.is_settled() {
            self.standing.set(Standing::Stopped);
            conversation.count_open();
        }
    }
}

/// Let the rest arrive by itself.
fn run(reply: Rc<Reply>, conversation: Rc<Conversation>, first: Duration, each: Duration) {
    Timer::after(first, move || {
        if !reply.is_settled() {
            reply.step(&conversation);
            run(reply, conversation, each, each);
        }
    });
}

fn ask(session: &Session, prompt: &str, parts: &'static [Part], arrived: usize) -> Rc<Reply> {
    let reply = Reply::new(session.paper.scope, parts, arrived);
    let question = Message::Question { prompt: prompt.into(), passage: None };
    session.conversation.exchange(question, Message::Staged(reply.clone()));
    session.conversation.count_open();
    reply
}

/// The row of controls above the conversation, if it is offered.
pub fn controls(session: &Rc<Session>) -> Option<impl IntoView + use<>> {
    if !IS_ON.get() {
        return None;
    }
    for (prompt, parts) in SHORT {
        ask(session, prompt, parts, parts.len());
    }
    let conversation = session.conversation.clone();
    let busy = conversation.busy;
    // Whether the parts wait for a press of Next.
    let by_hand = RwSignal::new(false);
    let start = {
        let session = session.clone();
        Rc::new(move |prompt: &str, parts: &'static [Part]| {
            let reply = ask(&session, prompt, parts, 0);
            if !by_hand.get_untracked() {
                run(reply, session.conversation.clone(), THOUGHT, PART);
            }
        })
    };
    let open = {
        let conversation = conversation.clone();
        move || {
            conversation.messages.with_untracked(|messages| {
                messages.iter().rev().find_map(|(_, message)| match message {
                    Message::Staged(reply) if !reply.is_settled() => Some(reply.clone()),
                    _ => None,
                })
            })
        }
    };
    let quick = |label: &'static str, enabled: fn(bool) -> bool, action: Box<dyn Fn()>| {
        press_button()
            .children(Label::new(label))
            .on_click(move |_| {
                if enabled(busy.get_untracked()) {
                    action();
                }
            })
            .semantics(move |node| {
                node.set_label(label);
                if !enabled(busy.get()) {
                    node.set_disabled();
                }
            })
            .style(move |s| {
                let is_on = enabled(busy.get());
                s.height(24.0)
                    .flex_shrink(0.0)
                    .padding_horiz(7.0)
                    .items_center()
                    .border_radius(6.0)
                    .font_size(12.0)
                    .medium()
                    .color(if is_on { theme::muted() } else { theme::disabled() })
                    .apply_if(is_on, |s| s.hover(|s| s.background(theme::hover())))
                    .focus_ring()
            })
    };
    let (short, long, rapid) = (start.clone(), start, session.clone());
    let next = Cell::new(0);
    let (step, stop) = (open.clone(), open);
    let (stepped, stopped) = (conversation.clone(), conversation);
    let is_calm = Memo::new(|_| motion::is_calm());
    let row = Stack::horizontal()
        .children((
            Label::new("Demo").style(|s| s.color(theme::warning().text).font_size(12.0).medium().margin_right(4.0)),
            quick(
                "Short",
                |busy| !busy,
                Box::new(move || {
                    let (prompt, parts) = SHORT[next.replace(1 - next.get())];
                    short(prompt, parts);
                }),
            ),
            quick("Long", |busy| !busy, Box::new(move || long(QUESTION, &ANSWER))),
            quick("Rapid", |busy| !busy, Box::new(move || rapidly(rapid.clone(), 6))),
            quick(
                "Next part",
                |busy| busy,
                Box::new(move || {
                    if let Some(reply) = step() {
                        reply.step(&stepped);
                    }
                }),
            ),
            quick(
                "Interrupt",
                |busy| busy,
                Box::new(move || {
                    if let Some(reply) = stop() {
                        reply.stop(&stopped);
                    }
                }),
            ),
            switch("By hand", move || by_hand.get(), move || by_hand.update(|by_hand| *by_hand = !*by_hand)),
            switch("Reduced motion", move || is_calm.get(), move || motion::choose_calm(!is_calm.get_untracked())),
        ))
        .style(|s| s.items_center().padding_horiz(10.0).height(30.0).gap(1.0));
    Some(Scroll::new(row).scroll_style(|s| s.hide_bars(true)).style(|s| s.width_full().height(30.0).flex_shrink(0.0)))
}

fn switch(label: &'static str, is_on: impl Fn() -> bool + 'static, action: impl Fn() + 'static) -> impl IntoView {
    let is_on = Memo::new(move |_| is_on());
    press_button()
        .children(Label::new(label))
        .on_click(move |_| action())
        .semantics(move |node| node.set_label(format!("{label}, {}", if is_on.get() { "on" } else { "off" })))
        .style(move |s| {
            s.height(24.0)
                .flex_shrink(0.0)
                .padding_horiz(7.0)
                .items_center()
                .border_radius(6.0)
                .font_size(12.0)
                .medium()
                .color(if is_on.get() { theme::accent_text() } else { theme::subtle() })
                .apply_if(is_on.get(), |s| s.background(theme::accent_subtle()))
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        })
}

/// Exchanges that follow each other faster than a hop takes. Every second one
/// is stopped before it says anything.
fn rapidly(session: Rc<Session>, left: usize) {
    if left == 0 {
        return;
    }
    let (prompt, parts) = SHORT[left % 2];
    let reply = ask(&session, prompt, parts, 0);
    Timer::after(Duration::from_millis(120), move || {
        if left.is_multiple_of(2) {
            reply.step(&session.conversation)
        } else {
            reply.stop(&session.conversation)
        }
        Timer::after(Duration::from_millis(60), move || rapidly(session, left - 1));
    });
}

pub fn view(session: &Rc<Session>, reply: Rc<Reply>, room: Room) -> impl IntoView + use<> {
    let (arrived, standing) = (reply.arrived, reply.standing);
    let is_waiting = Memo::new(move |_| arrived.get() == 0 && standing.get() == Standing::Open);
    let mascot = Mascot::new();
    Effect::new(move |was: Option<bool>| {
        let waiting = is_waiting.get();
        if was == Some(true) && !waiting && arrived.get_untracked() > 0 {
            mascot.hop();
        }
        waiting
    });
    let conversation = session.conversation.clone();
    let shown = reply.clone();
    let is_text = reply.parts.iter().all(|part| matches!(part, Part::Text(_)));
    let count = reply.parts.len();
    let parts = Stack::vertical()
        .keyed_children(
            move || (0..arrived.get()).collect::<Vec<_>>(),
            |index| *index,
            move |index| match shown.parts[index] {
                Part::Text(text) => {
                    let (first, last) = (index == 0, index + 1 == count);
                    let after_text = index > 0 && matches!(shown.parts[index - 1], Part::Text(_));
                    prose(text, theme::chat_size, theme::reply_text)
                        .style(move |s| {
                            // A short answer has the margins of any bubble.
                            let (side, above, below) =
                                if is_text { (13.0, 9.0, 9.0) } else { (room.inset(), 11.0, 12.0) };
                            let above = if first {
                                above
                            } else if after_text {
                                0.0
                            } else {
                                11.0
                            };
                            let s = s.margin_horiz(side).margin_top(above);
                            s.margin_bottom(if last { below } else { 9.0 })
                        })
                        .into_any()
                }
                Part::Sum => Stack::new()
                    .children(equation(SUM))
                    .style(move |s| s.width_full().min_width(0.0).padding_horiz(room.inset()))
                    .into_any(),
                Part::Figure => roots::figure(shown.roots.clone(), conversation.enlarged, room).into_any(),
                Part::Python => code(python(), room).into_any(),
            },
        )
        .style(move |s| s.width_full().min_width(0.0).apply_if(arrived.get() == 0, |s| s.hide()));
    let note = Stack::vertical()
        .children(live_prose(
            move || if arrived.get() > 0 { "Stopped here." } else { "Stopped before an answer came." }.into(),
            theme::chat_size,
            theme::reply_faint,
        ))
        .style(move |s| {
            let has_text = arrived.get() > 0;
            s.margin_horiz(if is_text || !has_text { 13.0 } else { room.inset() })
                .margin_top(if has_text { 0.0 } else { 9.0 })
                .margin_bottom(if is_text { 9.0 } else { 12.0 })
                .apply_if(standing.get() != Standing::Stopped, |s| s.hide())
        });
    let conversation = session.conversation.clone();
    let stop =
        button(Some(icon::SQUARE), || "Stop".into(), Emphasis::Plain, || true, move || reply.stop(&conversation));
    let content = Stack::vertical().children((parts, note)).style(|s| s.width_full().min_width(0.0));
    let is_wide = Memo::new(move |_| !is_text && arrived.get() > 0);
    incoming(
        mascot,
        room,
        is_waiting,
        is_wide,
        content,
        Stack::horizontal().children((spacer(), stop)).style(|s| s.width_full()),
        None,
    )
}

fn python() -> Code {
    // As it is copied, with a mark after each word that has a colour.
    const LINES: &str = "from‹w› cmath import‹w› exp, tau
w = exp‹n›(1j‹d› * tau / 7‹d›)
s = sum‹n›(w**k for‹w› k in‹w› range‹n›(7‹d›))
print‹n›(abs‹n›(s) < 1e-12‹d›)";
    let mut spans = Vec::new();
    let mut add = |text: &str, ink| {
        if !text.is_empty() {
            spans.push(Span { text: text.into(), look: Look::Code(ink), level: Level::Line });
        }
    };
    let mut parts = LINES.split('‹');
    let mut rest = parts.next().unwrap_or_default();
    for part in parts {
        let (kind, after) = part.split_once('›').expect("a closed mark");
        let start = rest.rfind([' ', '(', '\n']).map_or(0, |at| at + 1);
        add(&rest[..start], Ink::Text);
        let ink = match kind {
            "w" => Ink::Word,
            "n" => Ink::Name,
            _ => Ink::Number,
        };
        add(&rest[start..], ink);
        rest = after;
    }
    add(rest, Ink::Text);
    Code { language: "Python", spans, output: Some("True") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_copied_without_its_marks() {
        let raw: String = python().spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(
            raw,
            "from cmath import exp, tau\nw = exp(1j * tau / 7)\ns = sum(w**k for k in range(7))\nprint(abs(s) < 1e-12)"
        );
    }
}
