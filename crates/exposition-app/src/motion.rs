//! How Lemma's mark moves: the poses of its two hops, and the pulse of the dots
//! beside it while an answer is awaited.
//!
//! Nothing here knows of a window. A view asks for the pose at a time and paints
//! it, and it asks for another frame only while something moves.

use std::cell::Cell;
use std::f64::consts::PI;

use floem::prelude::*;

thread_local! {
    static CALM: RwSignal<bool> = Scope::new().create_rw_signal(false);
    static CHOSEN: Cell<bool> = const { Cell::new(false) };
}

/// Whether things should keep still, as Windows was told or as a test wants it.
pub fn is_calm() -> bool {
    CALM.with(|calm| calm.get())
}

/// Do as Windows was told, unless something was chosen here.
pub fn follow_system() {
    if !CHOSEN.get() {
        set_calm(exposition_workspace::os::reduces_motion());
    }
}

/// For the demonstration: keep still, or move, whatever Windows was told.
#[cfg(debug_assertions)]
pub fn choose_calm(calm: bool) {
    CHOSEN.set(true);
    set_calm(calm);
}

fn set_calm(calm: bool) {
    CALM.with(|now| {
        if now.get_untracked() != calm {
            now.set(calm);
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hop {
    /// Again and again while an answer is awaited.
    Waiting,
    /// Once, when the answer begins or when the mark is clicked.
    Answer,
}

/// From one hop of the waiting mark to the next, in milliseconds.
pub const PERIOD: f64 = 3600.0;

impl Hop {
    /// In milliseconds.
    pub const fn length(self) -> f64 {
        match self {
            Self::Waiting => 360.0,
            Self::Answer => 550.0,
        }
    }

    /// How high the mark goes, in logical pixels.
    const fn lift(self) -> f64 {
        match self {
            Self::Waiting => 4.95,
            Self::Answer => 11.0,
        }
    }
}

/// Where the parts of the mark are. Angles are in degrees, clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Of the whole mark, in logical pixels.
    pub dy: f64,
    pub angle: f64,
    pub scale: (f64, f64),
    /// Of the bar on top and of the one below, as parts of its own height.
    pub top: (f64, f64),
    pub base: (f64, f64),
    pub shadow_width: f64,
    pub shadow_alpha: f64,
}

#[derive(Clone, Copy)]
struct Ease(f64, f64, f64, f64);

const LINEAR: Ease = Ease(0.0, 0.0, 1.0, 1.0);
const IN_OUT: Ease = Ease(0.42, 0.0, 0.58, 1.0);
const OUT: Ease = Ease(0.0, 0.0, 0.58, 1.0);
const IN: Ease = Ease(0.42, 0.0, 1.0, 1.0);
const RISE: Ease = Ease(0.33, 0.66, 0.66, 1.0);
const FALL: Ease = Ease(0.33, 0.0, 0.66, 0.34);

impl Ease {
    /// The curve of CSS's `cubic-bezier`.
    fn at(self, x: f64) -> f64 {
        let Self(x1, y1, x2, y2) = self;
        let along = |a: f64, b: f64, t: f64| {
            let u = 1.0 - t;
            3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
        };
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            if along(x1, x2, middle) < x { low = middle } else { high = middle }
        }
        along(y1, y2, (low + high) / 2.0)
    }
}

/// When, what, and how it goes on from there to the next.
type Key<const N: usize> = (f64, [f64; N], Ease);

fn sample<const N: usize>(track: &[Key<N>], at: f64) -> [f64; N] {
    let next = track.iter().position(|(offset, ..)| *offset > at).unwrap_or(track.len() - 1).max(1);
    let ((from, a, ease), (to, b, _)) = (&track[next - 1], &track[next]);
    let part = ease.at(((at - from) / (to - from)).clamp(0.0, 1.0));
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

/// The pose `time` milliseconds into a hop. Before and after it the mark rests.
pub fn pose(hop: Hop, time: f64) -> Pose {
    let at = (time / hop.length()).clamp(0.0, 1.0);
    let lift = -hop.lift();
    let [dy, angle, sx, sy] = sample(
        &[
            (0.0, [0.0, 0.0, 1.0, 1.0], IN_OUT),
            (0.135, [0.0, 0.0, 1.09, 0.77], OUT),
            (0.22, [-1.0, 0.0, 0.96, 1.07], RISE),
            (0.48, [lift, -3.0, 1.0, 1.0], FALL),
            (0.76, [0.0, 1.0, 0.99, 1.02], OUT),
            (0.82, [0.0, 0.0, 1.07, 0.81], OUT),
            (0.924, [-1.0, 0.0, 0.99, 1.035], IN),
            (1.0, [0.0, 0.0, 1.0, 1.0], LINEAR),
        ],
        at,
    );
    let [top, top_angle] = sample(
        &[
            (0.0, [0.0, 0.0], LINEAR),
            (0.15, [0.1, 0.0], LINEAR),
            (0.48, [-0.42, -3.0], LINEAR),
            (0.825, [0.2, 0.0], LINEAR),
            (1.0, [0.0, 0.0], LINEAR),
        ],
        at,
    );
    let [base, base_angle] = sample(
        &[
            (0.0, [0.0, 0.0], LINEAR),
            (0.33, [0.27, 2.0], LINEAR),
            (0.73, [0.0, 0.0], LINEAR),
            (1.0, [0.0, 0.0], LINEAR),
        ],
        at,
    );
    let [shadow_width, shadow_alpha] = sample(
        &[
            (0.0, [1.0, 1.0], LINEAR),
            (0.15, [1.13, 1.0], RISE),
            (0.48, [0.53, 0.18], FALL),
            (0.79, [1.12, 0.95], LINEAR),
            (1.0, [1.0, 1.0], LINEAR),
        ],
        at,
    );
    Pose { dy, angle, scale: (sx, sy), top: (top, top_angle), base: (base, base_angle), shadow_width, shadow_alpha }
}

/// The dots go round in this time, each a little after the one before it.
pub const ROUND: f64 = 1200.0;
const PULSE: f64 = 560.0;
const LAG: f64 = 150.0;

/// How far dot `index` is raised, from 0 to 1, `time` milliseconds after the
/// dots appeared.
pub fn dot(index: usize, time: f64) -> f64 {
    let since = (time + ROUND - LAG * index as f64) % ROUND;
    (PI * (since / PULSE).clamp(0.0, 1.0)).sin().powi(2)
}

/// How long the dots now stay as they are, in milliseconds, or 0 while one moves.
pub fn dots_rest(time: f64) -> f64 {
    let into = time % ROUND;
    let last = PULSE + 2.0 * LAG;
    if into < last { 0.0 } else { ROUND - into }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pose-checks.csv` of the design reference.
    const POSES: &str = "\
thinking,0,0,0,1,1,0,0,0,0,1,1
thinking,48.6,0,0,1.09,0.77,0.09,0,0.11045,0.81818,1.117,1
thinking,54,-0.27459,0,1.0543,0.85238,0.1,0,0.12273,0.90909,1.13,1
thinking,79.2,-1,0,0.96,1.07,-0.0103,-0.63636,0.18,1.33333,0.90211,0.68855
thinking,118.8,-3.64005,-2.0051,0.98673,1.02321,-0.18364,-1.63636,0.27,2,0.65322,0.3484
thinking,172.8,-4.95,-3,1,1,-0.42,-3,0.16875,1.25,0.53,0.18
thinking,262.8,-0.97973,0.2083,0.99198,1.01604,0.02928,-0.82609,0,0,0.91785,0.68618
thinking,273.6,0,1,0.99,1.02,0.08319,-0.56522,0,0,1.014,0.81166
thinking,284.4,0,0.31536,1.04477,0.87623,0.1371,-0.30435,0,0,1.12,0.95
thinking,295.2,0,0,1.07,0.81,0.19101,-0.04348,0,0,1.10286,0.95714
thinking,297,-0.07916,0,1.06367,0.82781,0.2,0,0,0,1.1,0.95833
thinking,332.64,-1,0,0.99,1.035,0.08686,0,0,0,1.04343,0.9819
thinking,360,0,0,1,1,0,0,0,0,1,1
reply,0,0,0,1,1,0,0,0,0,1,1
reply,74.25,0,0,1.09,0.77,0.09,0,0.11045,0.81818,1.117,1
reply,82.5,-0.27459,0,1.0543,0.85238,0.1,0,0.12273,0.90909,1.13,1
reply,121,-1,0,0.96,1.07,-0.0103,-0.63636,0.18,1.33333,0.90211,0.68855
reply,181.5,-7.68367,-2.0051,0.98673,1.02321,-0.18364,-1.63636,0.27,2,0.65322,0.3484
reply,264,-11,-3,1,1,-0.42,-3,0.16875,1.25,0.53,0.18
reply,401.5,-2.17719,0.2083,0.99198,1.01604,0.02928,-0.82609,0,0,0.91785,0.68618
reply,418,0,1,0.99,1.02,0.08319,-0.56522,0,0,1.014,0.81166
reply,434.5,0,0.31536,1.04477,0.87623,0.1371,-0.30435,0,0,1.12,0.95
reply,451,0,0,1.07,0.81,0.19101,-0.04348,0,0,1.10286,0.95714
reply,453.75,-0.07916,0,1.06367,0.82781,0.2,0,0,0,1.1,0.95833
reply,508.2,-1,0,0.99,1.035,0.08686,0,0,0,1.04343,0.9819
reply,550,0,0,1,1,0,0,0,0,1,1";

    #[test]
    fn the_poses_are_those_of_the_reference() {
        for line in POSES.lines() {
            let (name, numbers) = line.split_once(',').unwrap();
            let hop = if name == "thinking" { Hop::Waiting } else { Hop::Answer };
            let n: Vec<f64> = numbers.split(',').map(|n| n.parse().unwrap()).collect();
            let p = pose(hop, n[0]);
            let ours = [
                p.dy,
                p.angle,
                p.scale.0,
                p.scale.1,
                p.top.0,
                p.top.1,
                p.base.0,
                p.base.1,
                p.shadow_width,
                p.shadow_alpha,
            ];
            for (ours, theirs) in ours.iter().zip(&n[1..]) {
                assert!((ours - theirs).abs() < 2e-4, "{line}\n{p:?}");
            }
        }
    }

    #[test]
    fn a_hop_begins_and_ends_at_rest() {
        for hop in [Hop::Waiting, Hop::Answer] {
            for time in [0.0, hop.length() + 100.0] {
                let pose = pose(hop, time);
                assert!(pose.dy.abs() + pose.angle.abs() + (pose.scale.0 - 1.0).abs() < 1e-9, "{pose:?}");
            }
        }
    }

    #[test]
    fn the_dots_rise_one_after_the_other_and_rest_together() {
        assert!((dot(0, 280.0) - 1.0).abs() < 1e-9);
        assert!((dot(1, 430.0) - 1.0).abs() < 1e-9);
        assert_eq!(dots_rest(500.0), 0.0);
        assert_eq!(dots_rest(1000.0), 200.0);
        assert!((0..3).all(|i| dot(i, 1000.0) < 1e-9));
    }
}
