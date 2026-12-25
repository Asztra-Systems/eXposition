//! Source ranges through edits, proposed edits, and the record of applied ones.
//!
//! A proposal is made against one revision of a document and applied to a later
//! one. [`ChangeLog`] carries its ranges forward through what was typed in
//! between, and refuses when an edit reached into a target. Once applied, a
//! [`ChangeSet`] keeps following each change, so the response that made it can
//! tell at any time whether the change still stands, was undone, or was edited
//! further, and can reverse exactly what still stands.

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// Text that can be read in pieces, such as a string or an editor's rope.
pub trait TextSource {
    fn len(&self) -> usize;
    /// The text of `range`, or `None` when it is out of bounds or would split
    /// a character.
    fn slice(&self, range: Range<usize>) -> Option<String>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl TextSource for str {
    fn len(&self) -> usize {
        str::len(self)
    }

    fn slice(&self, range: Range<usize>) -> Option<String> {
        self.get(range).map(str::to_owned)
    }
}

/// One replacement: `range` of the text before it became `new_len` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub range: Range<usize>,
    pub new_len: usize,
}

impl Splice {
    pub fn new(range: Range<usize>, new_len: usize) -> Self {
        Self { range, new_len }
    }

    fn growth(&self) -> isize {
        self.new_len as isize - self.range.len() as isize
    }

    fn is_insertion(&self) -> bool {
        self.range.is_empty()
    }
}

fn shifted(offset: usize, by: isize) -> usize {
    offset.saturating_add_signed(by)
}

/// An edit reached into the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlap;

/// Every edit of a document since it was opened. Edit `n` made revision
/// `n + 1` out of revision `n`; its splices are in the coordinates of the text
/// before it, in order, and do not touch.
#[derive(Clone, Debug, Default)]
pub struct ChangeLog {
    edits: Vec<Vec<Splice>>,
}

impl ChangeLog {
    pub fn revision(&self) -> u64 {
        self.edits.len() as u64
    }

    pub fn record(&mut self, splices: Vec<Splice>) -> u64 {
        self.edits.push(splices);
        self.revision()
    }

    /// Where `range` of revision `from` is now. Text put in right before or
    /// right after the range stays outside it.
    pub fn translate(&self, range: Range<usize>, from: u64) -> Result<Range<usize>, Overlap> {
        self.translate_between(range, from, self.revision())
    }

    /// Where `range` of revision `from` is in the later revision `to`.
    pub fn translate_between(&self, range: Range<usize>, from: u64, to: u64) -> Result<Range<usize>, Overlap> {
        self.between(from, to).try_fold(range, |range, splices| carry(&range, splices))
    }

    /// Where a position of revision `from` is in the later revision `to`, or
    /// the place its surroundings were replaced at.
    pub fn translate_offset(&self, offset: usize, from: u64, to: u64) -> usize {
        self.between(from, to).fold(offset, |offset, splices| hull(&(offset..offset), splices).start)
    }

    fn between(&self, from: u64, to: u64) -> impl Iterator<Item = &[Splice]> {
        let to = to.min(self.revision()) as usize;
        self.edits[(from as usize).min(to)..to].iter().map(Vec::as_slice)
    }
}

/// `range` after an edit that left it alone.
fn carry(range: &Range<usize>, splices: &[Splice]) -> Result<Range<usize>, Overlap> {
    let mut by = 0;
    for splice in splices {
        if splice.range.end <= range.start {
            by += splice.growth();
        } else if splice.range.start < range.end {
            return Err(Overlap);
        }
    }
    Ok(shifted(range.start, by)..shifted(range.end, by))
}

/// `range` after any edit: what is left of it, with whatever was put in the
/// place of the parts that were replaced.
fn hull(range: &Range<usize>, splices: &[Splice]) -> Range<usize> {
    let (mut start, mut end) = (range.start as isize, range.end as isize);
    let (old_start, old_end) = (range.start, range.end);
    let mut before = 0;
    for splice in splices {
        let Range { start: from, end: to } = splice.range;
        if to <= old_start && !(splice.is_insertion() && from == old_start && range.is_empty()) {
            start += splice.growth();
            end += splice.growth();
        } else if from < old_end || (range.is_empty() && from <= old_start) {
            if from <= old_start {
                start = from as isize + before;
            }
            end = if to <= old_end { end + splice.growth() } else { from as isize + before + splice.new_len as isize };
        }
        before += splice.growth();
    }
    let start = start.max(0) as usize;
    start..(end.max(0) as usize).max(start)
}

/// One edit of a proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedEdit {
    /// What the edit concerns, for messages (`the theorem statement`).
    pub label: String,
    /// The text to replace, in the coordinates of the proposal's revision.
    pub target: Range<usize>,
    pub before: String,
    pub after: String,
}

/// Edits that belong together, made against one revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub revision: u64,
    pub edits: Vec<ProposedEdit>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Rejection {
    #[error("{0} changed")]
    TargetChanged(String),
    #[error("two edits of the proposal overlap")]
    EditsOverlap,
}

impl Proposal {
    /// Where each edit applies in the current text. Every target is checked
    /// before any is returned: one that changed rejects the whole proposal.
    pub fn locate(&self, log: &ChangeLog, text: &(impl TextSource + ?Sized)) -> Result<Vec<Range<usize>>, Rejection> {
        let mut located = Vec::with_capacity(self.edits.len());
        for edit in &self.edits {
            let range = log
                .translate(edit.target.clone(), self.revision)
                .ok()
                .filter(|range| text.slice(range.clone()).as_ref() == Some(&edit.before))
                .ok_or_else(|| Rejection::TargetChanged(edit.label.clone()))?;
            located.push(range);
        }
        apart(located)
    }

    /// Where each edit applies in a text whose history is not known, such as a
    /// file: a target counts only if it is there exactly once, and not as part
    /// of its own replacement, which means that the edit was made already.
    pub fn find(&self, text: &str) -> Result<Vec<Range<usize>>, Rejection> {
        let place = |edit: &ProposedEdit| {
            let made = |range: &Range<usize>| {
                let mut replacements = text.match_indices(&edit.after).filter(|_| edit.after.contains(&edit.before));
                replacements.any(|(at, _)| at <= range.start && range.end <= at + edit.after.len())
            };
            let target = only(text, &edit.before).filter(|range| !made(range));
            target.ok_or_else(|| Rejection::TargetChanged(edit.label.clone()))
        };
        apart(self.edits.iter().map(place).collect::<Result<_, _>>()?)
    }

    /// The text with every edit made at the place found for it.
    pub fn apply_to(&self, text: &str, located: &[Range<usize>]) -> (String, ChangeSet) {
        let mut order: Vec<_> = self.edits.iter().zip(located).collect();
        order.sort_by_key(|(_, range)| range.start);
        let (mut result, mut from) = (String::with_capacity(text.len()), 0);
        let mut places = Vec::new();
        for (edit, range) in order {
            result.push_str(&text[from..range.start]);
            places.push((range.start, result.len()));
            result.push_str(&edit.after);
            from = range.end;
        }
        result.push_str(&text[from..]);
        let mut set = ChangeSet::default();
        for (edit, range) in self.edits.iter().zip(located) {
            let start = places.iter().find(|(old, _)| *old == range.start).map_or(0, |(_, new)| *new);
            set.applied(edit, start..start + edit.after.len());
        }
        (result, set)
    }
}

fn apart(located: Vec<Range<usize>>) -> Result<Vec<Range<usize>>, Rejection> {
    let mut sorted = located.clone();
    sorted.sort_by_key(|range| range.start);
    if sorted.windows(2).any(|pair| pair[1].start < pair[0].end) {
        return Err(Rejection::EditsOverlap);
    }
    Ok(located)
}

/// The only occurrence of `needle`.
pub fn only(text: &str, needle: &str) -> Option<Range<usize>> {
    let mut found = text.match_indices(needle).filter(|_| !needle.is_empty());
    let (at, _) = found.next()?;
    found.next().is_none().then(|| at..at + needle.len())
}

/// What became of an applied change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeState {
    /// The text reads as the change left it.
    Applied,
    /// The text reads as it did before the change.
    Undone,
    /// The passage was edited further.
    Edited,
}

/// An applied edit, followed through later ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChange {
    pub label: String,
    pub before: String,
    pub after: String,
    pub range: Range<usize>,
    pub state: ChangeState,
}

/// The changes one response made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    changes: Vec<AppliedChange>,
}

impl ChangeSet {
    /// Add an edit that was just made; `range` is where its new text is.
    pub fn applied(&mut self, edit: &ProposedEdit, range: Range<usize>) {
        self.changes.push(AppliedChange {
            label: edit.label.clone(),
            before: edit.before.clone(),
            after: edit.after.clone(),
            range,
            state: ChangeState::Applied,
        });
    }

    /// Recognise recorded changes in a text that was read anew.
    pub fn restore(mut changes: Vec<AppliedChange>, text: &str) -> Self {
        for change in &mut changes {
            // The longer text first, as it may contain the shorter.
            let mut readings = [(&change.after, ChangeState::Applied), (&change.before, ChangeState::Undone)];
            readings.sort_by_key(|(reading, _)| std::cmp::Reverse(reading.len()));
            let here = |reading: &String| {
                let range = change.range.start..change.range.start + reading.len();
                if text.get(range.clone()) == Some(reading) { Some(range) } else { only(text, reading) }
            };
            let found = readings.into_iter().find_map(|(reading, state)| Some((here(reading)?, state)));
            (change.range, change.state) = found.unwrap_or_else(|| {
                let within = |at: usize| (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at));
                let start = within(change.range.start).unwrap_or(0);
                (start..within(change.range.end).unwrap_or(0).max(start), ChangeState::Edited)
            });
        }
        Self { changes }
    }

    pub fn changes(&self) -> &[AppliedChange] {
        &self.changes
    }

    pub fn count(&self, state: ChangeState) -> usize {
        self.changes.iter().filter(|change| change.state == state).count()
    }

    /// Follow an edit of the document, whoever made it. `text` is the text
    /// after it.
    pub fn follow(&mut self, splices: &[Splice], text: &(impl TextSource + ?Sized)) {
        for change in &mut self.changes {
            change.range = hull(&change.range, splices);
            change.recognise(text);
        }
    }

    /// The changes that still stand: where each is, and the text that reverses
    /// it. Checked against `text` once more, in document order.
    pub fn remaining(&self, text: &(impl TextSource + ?Sized)) -> Vec<(Range<usize>, String)> {
        let mut remaining: Vec<(Range<usize>, String)> = self
            .changes
            .iter()
            .filter(|change| change.state == ChangeState::Applied)
            .filter(|change| text.slice(change.range.clone()).as_ref() == Some(&change.after))
            .map(|change| (change.range.clone(), change.before.clone()))
            .collect();
        remaining.sort_by_key(|(range, _)| range.start);
        remaining
    }
}

impl AppliedChange {
    fn recognise(&mut self, text: &(impl TextSource + ?Sized)) {
        let current = text.slice(self.range.clone());
        self.state = if current.as_ref() == Some(&self.after) {
            ChangeState::Applied
        } else if current.as_ref() == Some(&self.before) {
            ChangeState::Undone
        } else {
            // An edit across the edge of the change, or its reversal, leaves a
            // range that is off by the overlap. The longer text is looked for
            // first, as it may contain the shorter.
            let mut readings = [(&self.after, ChangeState::Applied), (&self.before, ChangeState::Undone)];
            readings.sort_by_key(|(reading, _)| std::cmp::Reverse(reading.len()));
            match readings
                .into_iter()
                .find_map(|(reading, state)| Some((find_near(text, &self.range, reading)?, state)))
            {
                Some((range, state)) => {
                    self.range = range;
                    state
                }
                None => ChangeState::Edited,
            }
        };
    }
}

/// The only occurrence of `needle` that touches `range`.
fn find_near(text: &(impl TextSource + ?Sized), range: &Range<usize>, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let from = (range.start.saturating_sub(needle.len())..=range.start).find_map(|at| {
        // The first character boundary: a slice from there exists.
        text.slice(at..at).map(|_| at)
    })?;
    let limit = (range.end + needle.len()).min(text.len());
    let to = (range.end.min(text.len())..=limit).rev().find(|at| text.slice(*at..*at).is_some())?;
    let window = text.slice(from..to)?;
    let mut found = window.match_indices(needle);
    let (at, _) = found.next()?;
    found.next().is_none().then(|| from + at..from + at + needle.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document in miniature: a text, its log and the changes that follow it.
    struct Doc {
        text: String,
        log: ChangeLog,
        set: ChangeSet,
    }

    impl Doc {
        fn new(text: &str) -> Self {
            Self { text: text.into(), log: ChangeLog::default(), set: ChangeSet::default() }
        }

        fn replace(&mut self, range: Range<usize>, with: &str) {
            self.text.replace_range(range.clone(), with);
            let splices = vec![Splice::new(range, with.len())];
            self.log.record(splices.clone());
            self.set.follow(&splices, self.text.as_str());
        }

        fn swap(&mut self, old: &str, new: &str) {
            let at = self.text.find(old).unwrap();
            self.replace(at..at + old.len(), new);
        }

        fn propose(&self, edits: &[(&str, &str)]) -> Proposal {
            let edits = edits.iter().map(|(before, after)| {
                let at = self.text.find(before).unwrap();
                ProposedEdit {
                    label: format!("“{before}”"),
                    target: at..at + before.len(),
                    before: (*before).into(),
                    after: (*after).into(),
                }
            });
            Proposal { revision: self.log.revision(), edits: edits.collect() }
        }

        fn apply(&mut self, proposal: &Proposal) -> Result<(), Rejection> {
            let located = proposal.locate(&self.log, self.text.as_str())?;
            let revision = self.log.revision();
            for (edit, range) in proposal.edits.iter().zip(located) {
                let range = self.log.translate(range, revision).unwrap();
                self.replace(range.clone(), &edit.after);
                self.set.applied(edit, range.start..range.start + edit.after.len());
            }
            Ok(())
        }

        fn states(&self) -> Vec<ChangeState> {
            self.set.changes().iter().map(|c| c.state).collect()
        }

        fn undo_remaining(&mut self) -> usize {
            let remaining = self.set.remaining(self.text.as_str());
            for (range, before) in remaining.iter().rev() {
                self.replace(range.clone(), before);
            }
            remaining.len()
        }
    }

    use ChangeState::{Applied, Edited, Undone};

    const PAPER: &str = "Intro é.\nTHM on a space.\nProof. Old proof.\nEnd.";
    const FIX: &[(&str, &str)] = &[("on a space", "on a compact space"), ("Old proof", "New, longer proof")];

    #[test]
    fn ranges_shift_with_edits_around_them_and_refuse_edits_inside() {
        let mut log = ChangeLog::default();
        log.record(vec![Splice::new(2..2, 5)]);
        log.record(vec![Splice::new(0..1, 0), Splice::new(40..42, 9)]);
        assert_eq!(log.translate(10..20, 0), Ok(14..24));
        assert_eq!(log.translate(10..20, 1), Ok(9..19));
        assert_eq!(log.translate(10..20, 2), Ok(10..20));
        // Right at the edges is outside.
        log.record(vec![Splice::new(14..14, 3)]);
        assert_eq!(log.translate(14..24, 2), Ok(17..27));
        log.record(vec![Splice::new(27..27, 3)]);
        assert_eq!(log.translate(14..24, 2), Ok(17..27));
        log.record(vec![Splice::new(26..28, 2)]);
        assert_eq!(log.translate(14..24, 2), Err(Overlap));
        assert_eq!(log.translate(14..24, 5), Ok(14..24));
    }

    #[test]
    fn a_proposal_lands_on_shifted_text_and_keeps_what_was_typed() {
        let mut doc = Doc::new(PAPER);
        let fix = doc.propose(FIX);
        doc.swap("Intro é.", "Intro é. My sentence — kept.");
        doc.apply(&fix).unwrap();
        assert_eq!(doc.text, "Intro é. My sentence — kept.\nTHM on a compact space.\nProof. New, longer proof.\nEnd.");
        assert_eq!(doc.states(), [Applied, Applied]);
    }

    #[test]
    fn an_edit_inside_one_target_rejects_the_whole_proposal() {
        let mut doc = Doc::new(PAPER);
        let fix = doc.propose(FIX);
        doc.swap("a space", "any space");
        let mine = doc.text.clone();
        assert_eq!(doc.apply(&fix), Err(Rejection::TargetChanged("“on a space”".into())));
        assert_eq!(doc.text, mine);
        // Also when the text reads the same again but passed through a change.
        doc.swap("any space", "a space");
        assert!(doc.apply(&fix).is_err());
    }

    #[test]
    fn undoing_one_change_leaves_the_other_to_the_response() {
        let mut doc = Doc::new(PAPER);
        let fix = doc.propose(FIX);
        doc.swap("Intro é.", "Intro é. Mine.");
        doc.apply(&fix).unwrap();
        doc.swap("New, longer proof", "Old proof"); // the editor's undo
        assert_eq!(doc.states(), [Applied, Undone]);
        assert_eq!(doc.undo_remaining(), 1);
        assert_eq!(doc.text, PAPER.replace("Intro é.", "Intro é. Mine."));
        assert_eq!(doc.states(), [Undone, Undone]);
        assert_eq!(doc.undo_remaining(), 0, "nothing is left to undo");
        doc.swap("Old proof", "New, longer proof"); // redo
        assert_eq!(doc.states(), [Undone, Applied]);
    }

    #[test]
    fn later_edits_to_a_change_are_kept() {
        let mut doc = Doc::new(PAPER);
        let fix = doc.propose(FIX);
        doc.apply(&fix).unwrap();
        doc.swap("longer proof", "longer and better proof");
        assert_eq!(doc.states(), [Applied, Edited]);
        assert_eq!(doc.undo_remaining(), 1);
        assert_eq!(doc.text, "Intro é.\nTHM on a space.\nProof. New, longer and better proof.\nEnd.");
        doc.swap("longer and better proof", "longer proof");
        assert_eq!(doc.states(), [Undone, Applied]);
    }

    #[test]
    fn a_change_deleted_with_its_surroundings_is_recognised_when_it_returns() {
        let mut doc = Doc::new(PAPER);
        let fix = doc.propose(FIX);
        doc.apply(&fix).unwrap();
        let gone = "é.\nTHM on a compact space.\nPro";
        let at = doc.text.find(gone).unwrap();
        doc.replace(at..at + gone.len(), "");
        assert_eq!(doc.states(), [Edited, Applied]);
        doc.replace(at..at, gone);
        assert_eq!(doc.states(), [Applied, Applied]);
        doc.undo_remaining();
        assert_eq!(doc.text, PAPER);
    }

    #[test]
    fn a_removed_text_that_contains_its_replacement_reads_as_undone() {
        let mut doc = Doc::new("keep short text here");
        let fix = doc.propose(&[("short text", "short")]);
        doc.apply(&fix).unwrap();
        assert_eq!(doc.text, "keep short here");
        doc.replace(4..15, "");
        assert_eq!(doc.states(), [Edited]);
        doc.replace(4..4, " short text here");
        assert_eq!(doc.states(), [Undone]);
    }

    #[test]
    fn a_proposal_is_found_in_a_file_by_its_wording_alone() {
        let fix = Doc::new(PAPER).propose(FIX);
        let file = PAPER.replace("Intro é.", "Intro é. Mine.");
        let located = fix.find(&file).unwrap();
        let (text, set) = fix.apply_to(&file, &located);
        assert_eq!(text, "Intro é. Mine.\nTHM on a compact space.\nProof. New, longer proof.\nEnd.");
        for change in set.changes() {
            assert_eq!(text[change.range.clone()], change.after);
        }
        // One target gone, or there twice: neither edit has a place.
        assert_eq!(fix.find(&file.replace("Old", "My")), Err(Rejection::TargetChanged("“Old proof”".into())));
        assert_eq!(fix.find(&format!("{file} on a space")), Err(Rejection::TargetChanged("“on a space”".into())));
        let grown = Doc::new("A claim.").propose(&[("claim", "true claim")]);
        assert_eq!(grown.find("Now a claim.").unwrap().first(), Some(&(6..11)));
        assert!(grown.find("A true claim.").is_err(), "it was made already");
    }

    #[test]
    fn recorded_changes_are_recognised_in_a_text_read_anew() {
        let fix = Doc::new(PAPER).propose(FIX);
        let (text, set) = fix.apply_to(PAPER, &fix.find(PAPER).unwrap());
        let restored = |text: &str| ChangeSet::restore(set.changes().to_vec(), text);
        assert_eq!(restored(&text), set);
        let edited = text.replace("Intro é.", "Intro é. Mine — later.").replace("New, longer proof", "Old proof");
        let set = restored(&edited);
        assert_eq!((set.changes()[0].state, set.changes()[1].state), (Applied, Undone));
        assert_eq!(edited[set.changes()[0].range.clone()], *"on a compact space");
        assert_eq!(set.remaining(edited.as_str()).len(), 1);
        assert_eq!(restored("é").count(Edited), 2);
    }

    #[test]
    fn an_edit_with_several_splices_moves_each_range_by_its_own_part() {
        let splices = [Splice::new(0..2, 0), Splice::new(10..12, 5), Splice::new(20..20, 4)];
        assert_eq!(hull(&(5..8), &splices), 3..6);
        assert_eq!(hull(&(9..15), &splices), 7..16);
        assert_eq!(hull(&(11..15), &splices), 8..16);
        assert_eq!(hull(&(20..25), &splices), 25..30);
        assert_eq!(carry(&(14..18), &splices), Ok(15..19));
    }
}
