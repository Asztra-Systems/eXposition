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

    /// Like [`Self::translate`], for something that stays the same while it is worked
    /// on: what changed within the range belongs to it. Only an edit that reaches over
    /// its edge, or leaves nothing of it, is an overlap.
    pub fn follow(&self, range: Range<usize>, from: u64) -> Result<Range<usize>, Overlap> {
        self.between(from, self.revision()).try_fold(range, |range, splices| {
            let is_apart = |one: &Splice| one.range.end <= range.start || one.range.start >= range.end;
            let is_within = |one: &Splice| one.range.start >= range.start && one.range.end <= range.end;
            if !splices.iter().all(|one| is_apart(one) || is_within(one)) {
                return Err(Overlap);
            }
            let moved = splices.iter().filter(|one| one.range.end <= range.start).map(Splice::growth).sum::<isize>();
            let grown = splices.iter().filter(|one| !is_apart(one)).map(Splice::growth).sum::<isize>();
            let now = shifted(range.start, moved)..shifted(range.end, moved + grown);
            if now.is_empty() { Err(Overlap) } else { Ok(now) }
        })
    }

    /// Where a position of revision `from` is in the later revision `to`, or
    /// the place its surroundings were replaced at.
    pub fn translate_offset(&self, offset: usize, from: u64, to: u64) -> usize {
        self.between(from, to).fold(offset, |offset, splices| hull(&(offset..offset), splices).start)
    }

    /// What became of the text of revision `from`, as stretches in its own
    /// coordinates: in order, apart from each other, and without what only moved.
    /// `is_own` tells of a revision whether the edit that made it is an own one.
    pub fn since(&self, from: u64, is_own: impl Fn(u64) -> bool) -> Vec<Stretch> {
        let mut pieces = vec![Piece::Kept(0..usize::MAX / 2)];
        for (splices, made) in self.between(from, self.revision()).zip(from + 1..) {
            // From the last to the first, so that the earlier ones stay where they are.
            for splice in splices.iter().rev() {
                replace(&mut pieces, splice, is_own(made));
            }
        }
        let (mut stretches, mut reached) = (Vec::new(), 0);
        let mut new: Option<(usize, bool)> = None;
        for piece in pieces {
            match piece {
                Piece::New { length, own } => {
                    let (before, all_own) = new.unwrap_or((0, true));
                    new = Some((before + length, all_own && own));
                }
                Piece::Kept(kept) => {
                    if let Some((length, own)) = new.take() {
                        stretches.push(Stretch { range: reached..kept.start, length, own });
                    }
                    reached = kept.end;
                }
            }
        }
        stretches
    }

    fn between(&self, from: u64, to: u64) -> impl Iterator<Item = &[Splice]> {
        let to = to.min(self.revision()) as usize;
        self.edits[(from as usize).min(to)..to].iter().map(Vec::as_slice)
    }
}

/// Part of an earlier text that was replaced since, by any number of edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub range: Range<usize>,
    /// How long what stands there now is.
    pub length: usize,
    /// Whether all of it comes from own edits.
    pub own: bool,
}

/// A text by where it comes from: kept from the earlier one, or put in since.
/// What was only deleted leaves something new without a length.
#[derive(Clone, Debug)]
enum Piece {
    Kept(Range<usize>),
    New { length: usize, own: bool },
}

impl Piece {
    fn len(&self) -> usize {
        match self {
            Self::Kept(range) => range.len(),
            Self::New { length, .. } => *length,
        }
    }
}

/// The number of the first piece that begins at `offset`, which is cut there if
/// it has to be.
fn cut(pieces: &mut Vec<Piece>, offset: usize) -> usize {
    let mut start = 0;
    for index in 0..pieces.len() {
        if start >= offset {
            return index;
        }
        let length = pieces[index].len();
        if offset < start + length {
            let first = offset - start;
            let rest = match &mut pieces[index] {
                Piece::Kept(range) => {
                    let rest = range.start + first..range.end;
                    range.end = rest.start;
                    Piece::Kept(rest)
                }
                Piece::New { length, own } => {
                    let rest = Piece::New { length: *length - first, own: *own };
                    *length = first;
                    rest
                }
            };
            pieces.insert(index + 1, rest);
            return index + 1;
        }
        start += length;
    }
    pieces.len()
}

/// Put something new in the place of a part of the text. It is own only if
/// everything new that it takes the place of was, too.
fn replace(pieces: &mut Vec<Piece>, splice: &Splice, own: bool) {
    let first = cut(pieces, splice.range.start);
    let mut last = cut(pieces, splice.range.end);
    while pieces.get(last).is_some_and(|piece| piece.len() == 0) {
        last += 1;
    }
    let own = own && pieces[first..last].iter().all(|piece| !matches!(piece, Piece::New { own: false, .. }));
    pieces.splice(first..last, [Piece::New { length: splice.new_len, own }]);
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

/// Where `reading` stands between these two: where it was, or at the only place.
fn between(text: &str, was: usize, reading: &str, (left, right): (&str, &str)) -> Option<Range<usize>> {
    let range = was..was + reading.len();
    if left.is_empty() && reading.is_empty() && right.is_empty() {
        return text.is_empty().then_some(0..0);
    }
    let is_there = text.get(range.clone()) == Some(reading)
        && text[..range.start].ends_with(left)
        && text[range.end..].starts_with(right);
    if is_there {
        return Some(range);
    }
    let start = only(text, &format!("{left}{reading}{right}"))?.start + left.len();
    Some(start..start + reading.len())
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
    /// The text right before and right after it, when it was put on record. Without them
    /// nobody could say where something was taken out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<(String, String)>,
}

/// So many bytes of that are kept on each side.
const NEAR: usize = 48;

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
            near: None,
        });
    }

    /// The changes as they are put on record, with what is around each of them.
    pub fn noted(&self, text: &(impl TextSource + ?Sized)) -> Vec<AppliedChange> {
        let is_boundary = |at: &usize| text.slice(*at..*at).is_some();
        let near = |range: &Range<usize>| {
            let from = (range.start.saturating_sub(NEAR)..=range.start).find(is_boundary)?;
            let to = (range.end..=(range.end + NEAR).min(text.len())).rev().find(is_boundary)?;
            Some((text.slice(from..range.start)?, text.slice(range.end..to)?))
        };
        self.changes.iter().map(|one| AppliedChange { near: near(&one.range), ..one.clone() }).collect()
    }

    /// Recognise recorded changes in a text that was read anew.
    pub fn restore(mut changes: Vec<AppliedChange>, text: &str) -> Self {
        for change in &mut changes {
            // The longer text first, as it may contain the shorter.
            let mut readings = [(&change.after, ChangeState::Applied), (&change.before, ChangeState::Undone)];
            readings.sort_by_key(|(reading, _)| std::cmp::Reverse(reading.len()));
            let was = change.range.start;
            let at = |near: (&str, &str), is_sure: bool| {
                // Where nothing stands, both sides have to be as they were.
                let mut readings = readings.iter().filter(|(reading, _)| is_sure || !reading.is_empty());
                readings.find_map(|(reading, state)| Some((between(text, was, reading, near)?, *state)))
            };
            let found = change.near.as_ref().and_then(|(left, right)| {
                at((left, right), true)
                    .or_else(|| at((left, ""), false).filter(|_| !left.is_empty()))
                    .or_else(|| at(("", right), false).filter(|_| !right.is_empty()))
            });
            // What was taken out is not what says the same somewhere else.
            let found = found.or_else(|| at(("", ""), false).filter(|_| !change.after.is_empty()));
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
        self.turned(text, ChangeState::Applied, |change| (&change.after, &change.before))
    }

    /// The same for those that were undone, and the text that makes each again.
    pub fn undone(&self, text: &(impl TextSource + ?Sized)) -> Vec<(Range<usize>, String)> {
        self.turned(text, ChangeState::Undone, |change| (&change.before, &change.after))
    }

    fn turned(
        &self,
        text: &(impl TextSource + ?Sized),
        from: ChangeState,
        texts: impl Fn(&AppliedChange) -> (&String, &String),
    ) -> Vec<(Range<usize>, String)> {
        let mut turned: Vec<(Range<usize>, String)> = self
            .changes
            .iter()
            .filter(|change| change.state == from)
            .filter(|change| text.slice(change.range.clone()).as_ref() == Some(texts(change).0))
            .map(|change| (change.range.clone(), texts(change).1.clone()))
            .collect();
        turned.sort_by_key(|(range, _)| range.start);
        turned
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

    fn stretches(from: u64, log: &ChangeLog, own: &[u64]) -> Vec<(Range<usize>, usize, bool)> {
        log.since(from, |made| own.contains(&made)).into_iter().map(|s| (s.range, s.length, s.own)).collect()
    }

    #[test]
    fn what_changed_since_a_revision_is_in_its_own_coordinates() {
        let mut log = ChangeLog::default();
        assert_eq!(stretches(0, &log, &[]), []);
        // Two places at once, then text in between, then more in the first place.
        log.record(vec![Splice::new(10..12, 5), Splice::new(20..20, 3)]);
        log.record(vec![Splice::new(16..17, 0)]);
        log.record(vec![Splice::new(12..13, 4)]);
        assert_eq!(stretches(0, &log, &[1, 3]), [(10..12, 8, true), (13..14, 0, false), (20..20, 3, true)]);
        assert_eq!(stretches(1, &log, &[3]), [(12..13, 4, true), (16..17, 0, false)]);
        assert_eq!(stretches(3, &log, &[]), []);
    }

    #[test]
    fn what_touches_the_edit_of_somebody_else_is_not_own() {
        let mut log = ChangeLog::default();
        log.record(vec![Splice::new(4..8, 6)]);
        // Lemma replaces part of what the researcher wrote.
        log.record(vec![Splice::new(5..7, 1)]);
        assert_eq!(stretches(0, &log, &[2]), [(4..8, 5, false)]);
        // Everything that was put in is gone again. The place was touched all the same.
        log.record(vec![Splice::new(4..9, 0)]);
        assert_eq!(stretches(0, &log, &[2, 3]), [(4..8, 0, false)]);
        // Side by side they are one change.
        log.record(vec![Splice::new(4..4, 2)]);
        assert_eq!(stretches(0, &log, &[4]), [(4..8, 2, false)]);
    }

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
    fn what_is_worked_on_is_followed_through_changes_within_it() {
        let mut log = ChangeLog::default();
        log.record(vec![Splice::new(2..2, 5), Splice::new(12..14, 6), Splice::new(20..20, 9)]);
        assert_eq!(log.follow(10..20, 0), Ok(15..29));
        // All of it is written anew, and then a part of that is taken away.
        log.record(vec![Splice::new(15..29, 3)]);
        log.record(vec![Splice::new(16..18, 0)]);
        assert_eq!(log.follow(10..20, 0), Ok(15..16));
        log.record(vec![Splice::new(15..16, 0)]);
        assert_eq!(log.follow(10..20, 0), Err(Overlap));
        log.record(vec![Splice::new(8..12, 1)]);
        assert_eq!(log.follow(10..20, 4), Err(Overlap));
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
    fn what_was_taken_out_is_put_back_only_where_it_was() {
        let first = "One ℚ.\n\nGone for good.\n\nTwo.\n\nx + 1\n";
        let fix = Doc::new(first).propose(&[("Gone for good.\n\n", ""), ("x + 1", "x")]);
        let (text, set) = fix.apply_to(first, &fix.find(first).unwrap());
        let noted = set.noted(text.as_str());
        let back = |text: &str| {
            let set = ChangeSet::restore(noted.clone(), text);
            let mut turned = text.to_owned();
            for (range, before) in set.remaining(text).into_iter().rev() {
                turned.replace_range(range, &before);
            }
            (set.count(Edited), turned)
        };
        assert_eq!(back(&text), (0, first.to_owned()));
        // Something was written above while nobody followed it.
        let more = "Zero, and x as well.\n\n";
        assert_eq!(back(&format!("{more}{text}")), (0, format!("{more}{first}")));
        // Its place is another one by now, so it stays out.
        let other = text.replace("One ℚ.\n\nTwo.", "One ℚ.\n\nMine.\n\nTwo.");
        assert_eq!(back(&other), (1, other.replace("\nx\n", "\nx + 1\n")));
        // The same words somewhere else are not the ones that were taken out.
        let twice = other.clone() + "Gone for good.\n\n";
        assert_eq!(ChangeSet::restore(noted.clone(), &twice).count(Undone), 0);
        // A record of an earlier version has nothing around it.
        let old: Vec<_> = noted.iter().map(|one| AppliedChange { near: None, ..one.clone() }).collect();
        assert_eq!(ChangeSet::restore(old, &format!("{more}{text}")).changes()[0].state, Edited);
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
