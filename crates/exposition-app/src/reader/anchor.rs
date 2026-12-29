//! What is written where something was marked, and where that is in another version.
//!
//! Capitals count here, and so do accents and the alphabets of mathematics: `x` is not
//! `X`. Only what a typesetter may do otherwise from one version to the next is let go:
//! where a line ends, how a word is divided, ligatures and the spaces of a formula. What
//! is found this way is offered. Nothing here says that it is what was meant.

use exposition_workspace::research::library::{Anchor, Part};
use exposition_workspace::tex::normalize::spacing_accent_to_combining;
use exposition_workspace::tex::pdf::PageGlyph;
use exposition_workspace::tex::{PagePoint, PageSpan};
use unicode_normalization::UnicodeNormalization;

use super::document::Document;
use super::text::{Gap, gap, is_hyphen};

/// So many letters before and after a passage tell it from another like it.
const AROUND: usize = 60;
/// What a bookmark takes to be found by.
const BEGINNING: usize = 80;
/// Fewer letters than this around a passage tell nothing.
const FEWEST: usize = 12;
/// So many letters at either end tell a passage in which something was changed, such as
/// the number of a theorem.
const END: usize = 30;
/// More places than these are no help.
const MOST: usize = 8;
/// A hyphen at the end of a line, which may not belong to its word.
const SOFT: char = '\u{ad}';

/// The letters of pages, one page after the other.
#[derive(Default)]
struct Letters {
    chars: Vec<char>,
    glyphs: Vec<u32>,
    /// Where the letters of each page begin.
    pages: Vec<usize>,
    space: bool,
    accent: Option<char>,
}

impl Letters {
    fn of(glyphs: &[PageGlyph]) -> Self {
        let mut letters = Self::default();
        letters.add_page(glyphs);
        letters
    }

    fn add_page(&mut self, glyphs: &[PageGlyph]) {
        self.pages.push(self.chars.len());
        self.space = true;
        for (index, glyph) in glyphs.iter().enumerate() {
            let text = glyph.text.as_deref().unwrap_or("");
            if let Some(last) = index.checked_sub(1).map(|last| &glyphs[last]) {
                match gap(last, glyph) {
                    Gap::Line | Gap::Paragraph if is_hyphen(last) && text.starts_with(char::is_alphabetic) => {
                        if let Some(hyphen) = self.chars.last_mut() {
                            *hyphen = SOFT;
                        }
                    }
                    Gap::None => {}
                    _ => self.space = true,
                }
            }
            self.add(text, index);
        }
    }

    fn add(&mut self, text: &str, glyph: usize) {
        for char in text.chars() {
            if matches!(char, '\u{fb00}'..='\u{fb06}') {
                char.nfkd().for_each(|char| self.push(char, glyph));
            } else if !char.is_ascii()
                && let Some(accent) = spacing_accent_to_combining(char)
            {
                // TeX's older fonts draw it before its letter.
                self.accent = Some(accent);
            } else {
                char.nfd().for_each(|char| self.push(char, glyph));
            }
        }
    }

    fn push(&mut self, char: char, glyph: usize) {
        let char = match char {
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' => return,
            char => char,
        };
        if char.is_whitespace() {
            self.space = true;
            return;
        }
        let between_words = self.chars.last().is_some_and(|last| last.is_alphanumeric()) && char.is_alphanumeric();
        if std::mem::take(&mut self.space) && between_words {
            self.chars.push(' ');
            self.glyphs.push(glyph as u32);
        }
        self.chars.push(char);
        self.glyphs.push(glyph as u32);
        if let Some(accent) = self.accent.take() {
            self.chars.push(accent);
            self.glyphs.push(glyph as u32);
        }
    }

    fn point(&self, at: usize) -> PagePoint {
        let page = self.pages.partition_point(|start| *start <= at).saturating_sub(1);
        PagePoint { page, slot: self.glyphs[at] as usize }
    }

    /// Where the wanted letters end if they begin at `start`.
    fn end_of(&self, wanted: &[char], start: usize) -> Option<usize> {
        let end = along(wanted.iter().copied(), self.chars[start..].iter().copied());
        (end.wanted == wanted.len() && end.wanted > 0).then_some(start + end.passed)
    }
}

/// How far two rows of letters are the same.
#[derive(Clone, Copy, Default)]
struct Along {
    wanted: usize,
    passed: usize,
}

fn along(wanted: impl Iterator<Item = char>, passed: impl Iterator<Item = char>) -> Along {
    let (mut wanted, mut passed, mut done) = (wanted.peekable(), passed.peekable(), Along::default());
    while let Some(one) = wanted.peek().copied() {
        match passed.peek().copied() {
            Some(other) if one == other || (one == SOFT && other == '-') || (one == '-' && other == SOFT) => {
                wanted.next();
                passed.next();
                done = Along { wanted: done.wanted + 1, passed: done.passed + 1 };
            }
            Some(SOFT) => {
                passed.next();
                done.passed += 1;
            }
            _ if one == SOFT => {
                wanted.next();
                done.wanted += 1;
            }
            _ => break,
        }
    }
    done
}

/// What is written in a passage, and where that is. Its pages have been read.
pub fn of_passage(document: &Document, span: &PageSpan) -> Option<Anchor> {
    let mut parts = Vec::new();
    let mut letters = Letters::default();
    for page in span.start.page..=span.end.page {
        document.load(page);
        let slots = document.slots(span, page);
        if slots.is_empty() {
            continue;
        }
        let rects = document.span_rects(span, page).iter().map(|r| [r.x0, r.y0, r.x1, r.y1]).collect();
        letters.add_page(&document.view(page)?.glyphs()[slots.clone()]);
        parts.push(Part { page, from: slots.start, to: slots.end, rects });
    }
    let (first, last) = (parts.first()?, parts.last()?);
    let before = Letters::of(&document.view(first.page)?.glyphs()[..first.from]).chars;
    let after = Letters::of(&document.view(last.page)?.glyphs()[last.to..]).chars;
    Some(Anchor {
        quote: document.span_text(span),
        letters: letters.chars.into_iter().collect(),
        before: before[before.len().saturating_sub(AROUND)..].iter().collect(),
        after: after[..after.len().min(AROUND)].iter().collect(),
        parts,
    })
}

/// A height on a page, with the words that begin there if it has any.
pub fn of_page(document: &Document, page: usize, y: f64) -> Anchor {
    document.load(page);
    let mut anchor = Anchor::of_page(page, y);
    let Some(view) = document.view(page) else { return anchor };
    let glyphs = view.glyphs();
    let Some(first) = glyphs.iter().position(|glyph| glyph.bbox.center().1 >= y) else { return anchor };
    let letters = Letters::of(&glyphs[first..]);
    let count = letters.chars.len().min(BEGINNING);
    if count > 0 {
        let end = letters.glyphs[count - 1] as usize + first + 1;
        let span = PageSpan { start: PagePoint { page, slot: first }, end: PagePoint { page, slot: end } };
        anchor.quote = document.span_text(&span);
        anchor.letters = letters.chars[..count].iter().collect();
    }
    anchor
}

/// Something that was marked in another version.
pub struct Sought {
    pub number: i64,
    letters: Vec<char>,
    before: Vec<char>,
    after: Vec<char>,
}

impl Sought {
    pub fn new(number: i64, anchor: &Anchor) -> Self {
        let chars = |text: &str| text.chars().collect();
        let (before, after) = (chars(&anchor.before), chars(&anchor.after));
        Self { number, letters: chars(&anchor.letters), before, after }
    }
}

/// A place with the same words, or with nearly the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub span: PageSpan,
    /// So are those before and after it, as far as they were kept.
    pub is_same_around: bool,
    /// Only how it begins and ends is the same.
    pub is_altered: bool,
}

/// The places for what is sought, the likeliest first, and how many there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub best: Vec<Found>,
    pub count: usize,
}

/// Look for what was marked in all of a document. This may take seconds, so it is for
/// a thread of its own, and ends without a result once it `is_unwanted`.
pub fn find(document: &Document, sought: &[Sought], is_unwanted: &dyn Fn() -> bool) -> Option<Vec<(i64, Places)>> {
    let mut letters = Letters::default();
    for page in 0..document.sizes.len() {
        if is_unwanted() {
            return None;
        }
        document.passing(page, |glyphs| letters.add_page(glyphs));
    }
    let mut found = Vec::new();
    for sought in sought {
        if is_unwanted() {
            return None;
        }
        found.push((sought.number, places(&letters, sought)));
    }
    Some(found)
}

fn places(letters: &Letters, sought: &Sought) -> Places {
    let Some(first) = sought.letters.iter().find(|char| **char != SOFT).copied() else { return Places::default() };
    let mut found = Vec::new();
    let mut count = 0;
    for start in (0..letters.chars.len()).filter(|at| letters.chars[*at] == first) {
        let Some(end) = letters.end_of(&sought.letters, start) else { continue };
        count += 1;
        let before = along(sought.before.iter().rev().copied(), letters.chars[..start].iter().rev().copied()).wanted;
        let after = along(sought.after.iter().copied(), letters.chars[end..].iter().copied()).wanted;
        let is_same_around = before == sought.before.len()
            && after == sought.after.len()
            && before + after + sought.letters.len() >= FEWEST;
        let last = letters.point(end - 1);
        let span = PageSpan { start: letters.point(start), end: PagePoint { slot: last.slot + 1, ..last } };
        found.push((before + after, Found { span, is_same_around, is_altered: false }));
        // A single letter can be in thousands of places.
        if found.len() > 64 * MOST {
            found.sort_by_key(|(around, _)| std::cmp::Reverse(*around));
            found.truncate(MOST);
        }
    }
    if count == 0 {
        return altered(letters, sought);
    }
    found.sort_by_key(|(around, _)| std::cmp::Reverse(*around));
    Places { best: found.into_iter().take(MOST).map(|(_, found)| found).collect(), count }
}

/// Places where a passage begins and ends as it did, and is about as long.
fn altered(letters: &Letters, sought: &Sought) -> Places {
    let long = sought.letters.len();
    if long < 3 * END {
        return Places::default();
    }
    let (begins, ends) = (&sought.letters[..END], &sought.letters[long - END..]);
    let mut found = Vec::new();
    for start in (0..letters.chars.len()).filter(|at| letters.end_of(begins, *at).is_some()) {
        let within = start + long * 3 / 4 - END..(start + long * 5 / 4).min(letters.chars.len());
        let likely = start + long - END;
        let near = within.filter_map(|at| letters.end_of(ends, at).map(|end| (at.abs_diff(likely), end)));
        if let Some((off, end)) = near.min() {
            let last = letters.point(end - 1);
            let span = PageSpan { start: letters.point(start), end: PagePoint { slot: last.slot + 1, ..last } };
            found.push((off, Found { span, is_same_around: false, is_altered: true }));
        }
    }
    found.sort_by_key(|(off, _)| *off);
    Places { count: found.len(), best: found.into_iter().take(MOST).map(|(_, found)| found).collect() }
}

#[cfg(test)]
mod tests {
    use super::super::text::tests::typeset;
    use super::*;

    fn letters(pages: &[&[&str]]) -> Letters {
        let mut letters = Letters::default();
        pages.iter().for_each(|lines| letters.add_page(&typeset(lines)));
        letters
    }

    /// What `quote` is on the first page of the old version, looked for in the new one.
    fn look(old: &[&str], quote: &str, new: &[&[&str]]) -> Places {
        let all = letters(&[old]);
        let wanted = letters(&[&[quote]]).chars;
        let start = (0..all.chars.len()).find(|at| all.end_of(&wanted, *at).is_some()).unwrap();
        let end = all.end_of(&wanted, start).unwrap();
        let (before, after) = (all.chars[..start].to_vec(), all.chars[end..].to_vec());
        let before = before[before.len().saturating_sub(AROUND)..].to_vec();
        let after = after[..after.len().min(AROUND)].to_vec();
        places(&letters(new), &Sought { number: 1, letters: wanted, before, after })
    }

    fn pages(places: &Places) -> Vec<(usize, bool)> {
        places.best.iter().map(|found| (found.span.start.page, found.is_same_around)).collect()
    }

    const PROOF: [&str; 3] = ["Proof. Let us take a point x", "of X. By compactness we", "conclude that f is bounded."];

    #[test]
    fn a_passage_is_found_after_a_page_was_put_before_it() {
        let found = look(&PROOF, "By compactness we conclude", &[&["A new page."], &PROOF]);
        assert_eq!((pages(&found), found.count), (vec![(1, true)], 1));
        assert_eq!(found.best[0].span.end.page, 1);
    }

    #[test]
    fn lines_may_end_elsewhere_and_words_be_divided() {
        let new = ["Proof. Let us take a point x of X. By com-", "pactness we conclude that f is bounded."];
        assert_eq!(pages(&look(&PROOF, "By compactness we conclude", &[&new])), [(0, true)]);
        // And the other way round.
        assert_eq!(pages(&look(&new, "By compactness we conclude", &[&PROOF])), [(0, true)]);
    }

    #[test]
    fn of_the_same_sentence_in_two_proofs_the_right_one_comes_first() {
        let first = ["Theorem 1. Proof of the first.", "This completes the proof. We go on."];
        let second = ["Theorem 2. Proof of the second.", "This completes the proof. We end."];
        let found = look(&second, "This completes the proof.", &[&first, &second]);
        assert_eq!((pages(&found), found.count), (vec![(1, true), (0, false)], 2));
    }

    #[test]
    fn what_is_the_same_in_every_way_is_offered_twice() {
        let found = look(&PROOF, "By compactness we", &[&PROOF, &PROOF]);
        assert_eq!(pages(&found), [(0, true), (1, true)]);
    }

    #[test]
    fn a_passage_in_which_a_number_changed_is_told_from_one_that_is_the_same() {
        let proof = |lemma: &str, n: &str| {
            let first = format!("Proof. Each of these sets is closed, and by Lemma {lemma} their union is all of it.");
            [first, format!("So one of them contains {n} a ball, which completes the proof of the theorem.")]
        };
        let text = |lines: &[String; 2]| lines.join(" ");
        let (old, new) = (proof("1.1", "x"), proof("2.1", "x"));
        let (old_lines, new_lines) = ([old[0].as_str(), &old[1]], [new[0].as_str(), &new[1]]);
        let found = look(&old_lines, &text(&old), &[&["A page."], &new_lines]);
        assert_eq!((pages(&found), found.count), (vec![(1, false)], 1));
        assert!(found.best[0].is_altered);
        // The same words are never called changed, and a short passage has no ends.
        assert!(!look(&old_lines, &text(&old), &[&old_lines]).best[0].is_altered);
        assert_eq!(look(&old_lines, "by Lemma 1.1 their", &[&new_lines]).count, 0);
    }

    #[test]
    fn capitals_and_the_letters_of_mathematics_count() {
        assert_eq!(look(&["Take x in it"], "x", &[&["Take X in it"]]).count, 0);
        assert_eq!(look(&["on \u{211d} we have"], "\u{211d}", &[&["on R we have"]]).count, 0);
        assert_eq!(look(&["the closure x\u{304} of"], "x\u{304}", &[&["the closure x of"]]).count, 0);
        // Ligatures and drawn accents are the typesetter's.
        let old = ["the \u{fb01}rst by Poincar\u{b4}e is"];
        assert_eq!(
            pages(&look(&old, "\u{fb01}rst by Poincar\u{b4}e", &[&["the first by Poincar\u{e9} is"]])),
            [(0, true)]
        );
    }

    #[test]
    fn what_was_taken_out_is_not_found() {
        assert_eq!(look(&PROOF, "By compactness we conclude", &[&["Another proof."], &[]]), Places::default());
    }

    #[test]
    fn a_single_letter_keeps_the_places_most_like_its_own() {
        let many = "x ".repeat(2000);
        let found = look(&["we say that x is fixed"], "x", &[&[&many], &["we say that x is fixed"]]);
        assert_eq!((found.count, found.best.len()), (2002, MOST));
        assert_eq!(pages(&found)[0], (1, true));
    }
}
