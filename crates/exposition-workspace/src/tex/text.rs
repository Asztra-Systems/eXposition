//! The text of a page as a reader sees it: for finding a phrase and for copying.
//!
//! A phrase is compared without regard to case, accents, ligatures and the
//! alphabets of mathematics. Space counts only between two words, because the
//! spacing of a formula is the typesetter's choice.

use std::ops::Range;

use super::normalize::{display_text, spacing_accent_to_combining};
use super::pdf::PageGlyph;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Letter {
    char: char,
    glyph: usize,
    /// A hyphen at the end of a line, which may not belong to the word.
    is_soft: bool,
}

#[derive(Default)]
pub struct PageText {
    letters: Vec<Letter>,
}

/// A phrase to look for.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase(Vec<char>);

impl Phrase {
    /// `None` when there is nothing to look for.
    pub fn of(text: &str) -> Option<Self> {
        let mut folded = Folded::default();
        folded.add(text, 0);
        (!folded.letters.is_empty()).then(|| Self(folded.letters.iter().map(|letter| letter.char).collect()))
    }
}

#[derive(Default)]
struct Folded {
    letters: Vec<Letter>,
    space: bool,
}

impl Folded {
    fn add(&mut self, text: &str, glyph: usize) {
        let is_accent = |c: char| !c.is_ascii() && spacing_accent_to_combining(c).is_some();
        let plain = text.chars().filter(|c| !is_accent(*c)).nfkd().filter(|c| !is_combining_mark(*c));
        for char in plain.flat_map(char::to_lowercase) {
            let char = match char {
                '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
                '\u{2018}' | '\u{2019}' | '\u{2032}' => '\'',
                '\u{201c}' | '\u{201d}' => '"',
                '\u{2217}' => '*',
                '\u{22c5}' | '\u{2219}' => '\u{b7}',
                '\u{131}' => 'i',
                '\u{237}' => 'j',
                '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' => continue,
                char => char,
            };
            if char.is_whitespace() {
                self.space = true;
                continue;
            }
            let between_words = self.letters.last().is_some_and(|last| last.char.is_alphanumeric());
            if std::mem::take(&mut self.space) && between_words && char.is_alphanumeric() {
                self.letters.push(Letter { char: ' ', glyph, is_soft: false });
            }
            self.letters.push(Letter { char, glyph, is_soft: false });
        }
    }
}

impl PageText {
    /// The same for a text that was taken from a page before. What is found in it are
    /// ranges of its bytes.
    pub fn of_text(text: &str) -> Self {
        let mut folded = Folded::default();
        let mut ends = [0; 4];
        text.char_indices().for_each(|(at, char)| folded.add(char.encode_utf8(&mut ends), at));
        Self { letters: folded.letters }
    }

    pub fn of(glyphs: &[PageGlyph]) -> Self {
        let mut folded = Folded::default();
        for (index, glyph) in glyphs.iter().enumerate() {
            let text = glyph.text.as_deref().unwrap_or("");
            if let Some(last) = index.checked_sub(1).map(|last| &glyphs[last]) {
                match gap(last, glyph) {
                    Gap::Line | Gap::Paragraph if is_hyphen(last) && text.starts_with(char::is_alphabetic) => {
                        if let Some(hyphen) = folded.letters.last_mut() {
                            hyphen.is_soft = true;
                        }
                    }
                    Gap::None => {}
                    _ => folded.space = true,
                }
            }
            folded.add(text, index);
        }
        Self { letters: folded.letters }
    }

    /// Whether the page has any text to find. A scanned one has none.
    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    /// Where the phrase is, as ranges of glyphs in the order of the page.
    pub fn find(&self, phrase: &Phrase) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut start = 0;
        while start < self.letters.len() {
            match self.end_of(phrase, start) {
                Some(end) => {
                    found.push(self.letters[start].glyph..self.letters[end - 1].glyph + 1);
                    start = end;
                }
                None => start += 1,
            }
        }
        found
    }

    fn end_of(&self, phrase: &Phrase, start: usize) -> Option<usize> {
        let mut wanted = phrase.0.iter().copied().peekable();
        for (index, letter) in self.letters.iter().enumerate().skip(start) {
            match wanted.peek() {
                Some(char) if *char == letter.char => {
                    wanted.next();
                }
                Some(_) if letter.is_soft && index > start => continue,
                _ => return None,
            }
            if wanted.peek().is_none() {
                return Some(index + 1);
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gap {
    None,
    Word,
    Line,
    Paragraph,
}

/// What lies between two glyphs that are drawn one after the other.
pub fn gap(a: &PageGlyph, b: &PageGlyph) -> Gap {
    let size = a.size.max(b.size);
    let down = b.origin_y - a.origin_y;
    // Scripts and fractions leave the baseline but overlap the line.
    let apart = b.bbox.y0 > a.bbox.y1 || a.bbox.y0 > b.bbox.y1;
    if apart || (b.origin_x < a.origin_x - 2.0 * size && down.abs() > 0.4 * size) {
        return if down > 1.9 * size { Gap::Paragraph } else { Gap::Line };
    }
    if b.origin_x - (a.origin_x + a.advance) > 0.16 * a.size.min(b.size) { Gap::Word } else { Gap::None }
}

pub fn is_hyphen(glyph: &PageGlyph) -> bool {
    matches!(glyph.text.as_deref(), Some("-" | "\u{2010}"))
}

/// The text of a stretch of glyphs, as it is copied. A word that was divided at
/// the end of a line is joined.
pub fn copied(glyphs: &[PageGlyph]) -> String {
    let mut text = String::new();
    for (index, glyph) in glyphs.iter().enumerate() {
        let next = glyph.text.as_deref().unwrap_or("");
        if let Some(last) = index.checked_sub(1).map(|last| &glyphs[last]) {
            match gap(last, glyph) {
                Gap::None => {}
                Gap::Line if is_hyphen(last) && next.starts_with(char::is_lowercase) => {
                    text.pop();
                }
                Gap::Paragraph => text.push('\n'),
                _ if text.ends_with(char::is_whitespace) => {}
                _ => text.push(' '),
            }
        }
        text.push_str(next);
    }
    text.split('\n').map(display_text).collect::<Vec<_>>().join("\n")
}

/// The glyphs of the word around one of them.
pub fn word_around(glyphs: &[PageGlyph], index: usize) -> Range<usize> {
    let is_letter =
        |glyph: &PageGlyph| glyph.text.as_deref().is_some_and(|text| text.chars().all(char::is_alphanumeric));
    if !glyphs.get(index).is_some_and(is_letter) {
        return index..(index + 1).min(glyphs.len());
    }
    let joined =
        |a: usize, b: usize| is_letter(&glyphs[a]) && is_letter(&glyphs[b]) && gap(&glyphs[a], &glyphs[b]) == Gap::None;
    let start = (1..=index).rev().find(|at| !joined(at - 1, *at)).unwrap_or(0);
    let end = (index + 1..glyphs.len()).find(|at| !joined(at - 1, *at)).unwrap_or(glyphs.len());
    start..end
}

/// Glyphs of ten points, six wide, set line by line. For tests.
#[cfg(any(test, feature = "disposable"))]
pub fn typeset(lines: &[&str]) -> Vec<PageGlyph> {
    let mut glyphs = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        for (column, char) in line.chars().enumerate().filter(|(_, char)| *char != ' ') {
            let (x, y) = (72.0 + 6.0 * column as f64, 100.0 + 12.0 * row as f64);
            glyphs.push(PageGlyph {
                index: glyphs.len() as u32,
                text: Some(char.to_string()),
                char_code: 0,
                font: 1,
                size: 10.0,
                origin_x: x,
                origin_y: y,
                advance: 6.0,
                bbox: super::PageRect::new(x, y - 7.5, x + 6.0, y + 2.5),
                ink: None,
            });
        }
    }
    glyphs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(lines: &[&str], phrase: &str) -> usize {
        PageText::of(&typeset(lines)).find(&Phrase::of(phrase).unwrap()).len()
    }

    #[test]
    fn a_phrase_is_found_over_the_end_of_a_line() {
        let page = ["we ask for the least", "period of the pair. The Least Period is"];
        assert_eq!(count(&page, "least period"), 2);
        assert_eq!(count(&page, "leastperiod"), 0);
        assert_eq!(count(&page, "least  period "), 2);
    }

    #[test]
    fn a_divided_word_is_found_with_and_without_its_hyphen() {
        let page = ["the greatest com-", "mon divisor of a well-", "known pair"];
        assert_eq!(count(&page, "common divisor"), 1);
        assert_eq!(count(&page, "well-known"), 1);
        assert_eq!(count(&page, "wellknown"), 1);
        assert_eq!(count(&page, "com mon"), 0);
        assert_eq!(copied(&typeset(&page[..2])), "the greatest common divisor of a well-");
    }

    #[test]
    fn letters_are_compared_by_what_they_mean() {
        assert_eq!(count(&["Poincar\u{e9} and Erd\u{151}s"], "poincare"), 1);
        assert_eq!(count(&["Erd\u{151}s"], "Erd\u{151}s"), 1);
        assert_eq!(count(&["the \u{fb01}rst coe\u{fb03}cient"], "first coefficient"), 1);
        assert_eq!(count(&["\u{1d465} \u{2212} \u{1d466}"], "x-y"), 1);
        assert_eq!(count(&["\u{3d5} and \u{3f5}"], "\u{3c6}"), 1);
        // How TeX draws an accent with its oldest fonts.
        assert_eq!(count(&["Poincar\u{b4}e"], "poincar\u{e9}"), 1);
    }

    #[test]
    fn the_spacing_of_a_formula_does_not_matter() {
        assert_eq!(count(&["T = 2 / gcd( m, n )."], "gcd(m,n)"), 1);
        assert_eq!(count(&["x+y=2"], "x + y = 2"), 1);
        assert_eq!(count(&["Theorem 3.7"], "theorem 3.7"), 1);
        assert_eq!(count(&["Theorem 3.7"], "theorem3.7"), 0);
    }

    #[test]
    fn a_match_covers_its_glyphs_and_no_others() {
        let glyphs = typeset(&["a least period."]);
        let found = PageText::of(&glyphs).find(&Phrase::of("least period").unwrap());
        assert_eq!((found.len(), found[0].clone()), (1, 1..12));
        assert_eq!(copied(&glyphs[found[0].clone()]), "least period");
    }

    #[test]
    fn nothing_is_not_a_phrase_and_an_image_has_no_text() {
        assert_eq!(Phrase::of("  "), None);
        assert_eq!(Phrase::of("\u{301}"), None);
        assert!(PageText::of(&[]).is_empty());
    }

    #[test]
    fn a_word_ends_at_a_space_a_sign_and_a_line() {
        let glyphs = typeset(&["the pair (abc) and", "then"]);
        let word = |index| copied(&glyphs[word_around(&glyphs, index)]);
        assert_eq!((word(0), word(4), word(9), word(7)), ("the".into(), "pair".into(), "abc".into(), "(".into()));
        assert_eq!(word(12), "and");
        assert_eq!(word(15), "then");
    }
}
