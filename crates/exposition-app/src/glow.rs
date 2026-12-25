//! Passages pointed out for a moment. A visual cue only: it is never part of
//! the text, its history or the pages.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::prelude::*;

const HOLD: Duration = Duration::from_millis(1600);
const STEP: Duration = Duration::from_millis(30);
const STEPS: u32 = 14;

pub struct Glow<T: 'static> {
    marks: RwSignal<Vec<T>>,
    strength: RwSignal<f32>,
    /// Tells a timer whether something else was pointed out meanwhile.
    turn: Rc<Cell<u32>>,
}

impl<T: Clone + 'static> Glow<T> {
    pub fn new(scope: Scope) -> Self {
        Self { marks: scope.create_rw_signal(Vec::new()), strength: scope.create_rw_signal(0.0), turn: Rc::default() }
    }

    pub fn show(&self, marks: Vec<T>) {
        let turn = self.turn.get().wrapping_add(1);
        self.turn.set(turn);
        self.marks.set(marks);
        self.strength.set(1.0);
        let (marks, strength, current) = (self.marks, self.strength, self.turn.clone());
        Timer::after(HOLD, move || dim(marks, strength, current, turn, STEPS));
    }

    pub fn clear(&self) {
        self.turn.set(self.turn.get().wrapping_add(1));
        self.marks.set(Vec::new());
    }

    pub fn marks(&self) -> Vec<T> {
        self.marks.get()
    }

    pub fn strength(&self) -> f32 {
        self.strength.get()
    }
}

fn dim<T: 'static>(marks: RwSignal<Vec<T>>, strength: RwSignal<f32>, current: Rc<Cell<u32>>, turn: u32, left: u32) {
    if current.get() != turn {
        return;
    }
    if left == 0 {
        return marks.set(Vec::new());
    }
    strength.set((left - 1) as f32 / STEPS as f32);
    Timer::after(STEP, move || dim(marks, strength, current, turn, left - 1));
}
