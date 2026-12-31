//! What the desktop and the program that typesets Typst say to each other.
//!
//! One question, one answer, over the pipes of that program. A question holds the
//! text of every file that is open, so an answer is about exactly that text, and
//! says which other files were read and what was in them. It is a language of
//! numbers, since the place of every glyph goes over with each edit.
//!
//! This file is part of both programs and needs nothing but the standard library.

use std::io::{self, Read, Write};

/// What to typeset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    pub number: u64,
    /// The folder that a path beginning with a slash counts from. Nothing outside
    /// of it is read, except packages and fonts.
    pub root: String,
    pub main: String,
    /// The files that are not to be read from the disk, by their whole paths.
    pub texts: Vec<(String, String)>,
    /// Minutes that the clock on the wall is ahead of UTC.
    pub ahead: i32,
    /// Look again which fonts the project has, and read large files again that seem to be the same.
    pub is_fresh: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub number: u64,
    /// The files of the project that were read or looked for.
    pub files: Vec<File>,
    /// The packages that were used or are missing, such as `@preview/cetz:0.3.1`.
    pub packages: Vec<String>,
    pub problems: Vec<Problem>,
    /// Without errors there are pages.
    pub pages: Option<Pages>,
    /// Milliseconds for the layout, the PDF and the places of the glyphs.
    pub spent: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// SHA-256 of what was on disk. Nothing for a text that was given, and for a
    /// file that is not there.
    pub hash: Option<[u8; 32]>,
    pub is_missing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Problem {
    pub is_error: bool,
    pub text: String,
    pub hints: Vec<String>,
    /// The number of a file, and the bytes it is about.
    pub place: Option<(u32, u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pages {
    pub pdf: Vec<u8>,
    pub sheets: Vec<Sheet>,
}

/// One page, with its glyphs as [`Glyphs`] reads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub width: f32,
    pub height: f32,
    /// Which bytes of which files something on the page came from: the first and
    /// the last of each.
    pub reach: Vec<(u32, u32, u32)>,
    pub glyphs: Vec<u8>,
}

/// A glyph, in points from the corner at the top left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyph {
    pub text: String,
    /// Where it stands on its line.
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub size: f32,
    pub origin: Option<Origin>,
    /// The hyphen of a word that was divided.
    pub is_hyphen: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub file: u32,
    pub start: u32,
    pub end: u32,
    /// The same text is somewhere else too, where it was written to be: this one is
    /// in a table of contents, in a header, or made by a function once more.
    pub is_echo: bool,
}

/// No answer is larger than this. What seems to be is no answer.
const LARGEST: usize = 1 << 31;

/// Read one message, or nothing at the end.
pub fn receive(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 8];
    match from.read_exact(&mut length) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        read => read?,
    }
    let length = usize::try_from(u64::from_le_bytes(length)).ok().filter(|length| *length <= LARGEST);
    let mut message = vec![0; length.ok_or_else(nonsense)?];
    from.read_exact(&mut message)?;
    Ok(Some(message))
}

pub fn send(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    to.write_all(&(message.len() as u64).to_le_bytes())?;
    to.write_all(message)?;
    to.flush()
}

fn nonsense() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "this is not in the language of the Typst program")
}

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn byte(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn flag(&mut self, value: bool) {
        self.0.push(u8::from(value));
    }

    pub fn short(&mut self, value: u16) {
        self.0.extend(value.to_le_bytes());
    }

    pub fn number(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }

    pub fn long(&mut self, value: u64) {
        self.0.extend(value.to_le_bytes());
    }

    pub fn real(&mut self, value: f32) {
        self.0.extend(value.to_le_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.long(value.len() as u64);
        self.0.extend(value);
    }

    pub fn text(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn list<T>(&mut self, all: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.number(all.len() as u32);
        all.iter().for_each(|one| each(self, one));
    }
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or_else(nonsense)?;
        self.0 = rest;
        Ok(taken)
    }

    fn fixed<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("that many were taken"))
    }

    pub fn byte(&mut self) -> io::Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    pub fn flag(&mut self) -> io::Result<bool> {
        Ok(self.byte()? != 0)
    }

    pub fn short(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.fixed()?))
    }

    pub fn number(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    pub fn long(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    pub fn real(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.fixed()?))
    }

    pub fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let length = usize::try_from(self.long()?).map_err(|_| nonsense())?;
        self.take(length)
    }

    pub fn text(&mut self) -> io::Result<String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| nonsense())
    }

    fn list<T>(&mut self, mut each: impl FnMut(&mut Self) -> io::Result<T>) -> io::Result<Vec<T>> {
        let count = self.number()?;
        (0..count).map(|_| each(self)).collect()
    }
}

impl Question {
    pub fn encode(&self) -> Vec<u8> {
        let mut to = Writer::default();
        to.long(self.number);
        to.text(&self.root);
        to.text(&self.main);
        to.list(&self.texts, |to, (path, text)| {
            to.text(path);
            to.text(text);
        });
        to.number(self.ahead.cast_unsigned());
        to.flag(self.is_fresh);
        to.0
    }

    pub fn decode(message: &[u8]) -> io::Result<Self> {
        let mut from = Reader(message);
        Ok(Self {
            number: from.long()?,
            root: from.text()?,
            main: from.text()?,
            texts: from.list(|from| Ok((from.text()?, from.text()?)))?,
            ahead: from.number()?.cast_signed(),
            is_fresh: from.flag()?,
        })
    }
}

impl Answer {
    pub fn encode(&self) -> Vec<u8> {
        let mut to = Writer::default();
        to.long(self.number);
        to.list(&self.files, |to, file| {
            to.text(&file.path);
            to.flag(file.is_missing);
            to.bytes(file.hash.as_ref().map_or(&[], |hash| &hash[..]));
        });
        to.list(&self.packages, |to, package| to.text(package));
        to.list(&self.problems, |to, problem| {
            to.flag(problem.is_error);
            to.text(&problem.text);
            to.list(&problem.hints, |to, hint| to.text(hint));
            to.flag(problem.place.is_some());
            let (file, start, end) = problem.place.unwrap_or_default();
            [file, start, end].into_iter().for_each(|number| to.number(number));
        });
        self.spent.iter().for_each(|spent| to.real(*spent));
        to.flag(self.pages.is_some());
        if let Some(pages) = &self.pages {
            to.bytes(&pages.pdf);
            to.list(&pages.sheets, |to, sheet| {
                to.real(sheet.width);
                to.real(sheet.height);
                to.list(&sheet.reach, |to, (file, start, end)| {
                    [*file, *start, *end].into_iter().for_each(|number| to.number(number));
                });
                to.bytes(&sheet.glyphs);
            });
        }
        to.0
    }

    pub fn decode(message: &[u8]) -> io::Result<Self> {
        let mut from = Reader(message);
        let three = |from: &mut Reader| Ok((from.number()?, from.number()?, from.number()?));
        Ok(Self {
            number: from.long()?,
            files: from.list(|from| {
                let (path, is_missing) = (from.text()?, from.flag()?);
                Ok(File { path, is_missing, hash: from.bytes()?.try_into().ok() })
            })?,
            packages: from.list(Reader::text)?,
            problems: from.list(|from| {
                let (is_error, text, hints) = (from.flag()?, from.text()?, from.list(Reader::text)?);
                let has_place = from.flag()?;
                let place = three(from)?;
                Ok(Problem { is_error, text, hints, place: has_place.then_some(place) })
            })?,
            spent: [from.real()?, from.real()?, from.real()?],
            pages: match from.flag()? {
                false => None,
                true => Some(Pages {
                    pdf: from.bytes()?.to_vec(),
                    sheets: from.list(|from| {
                        Ok(Sheet {
                            width: from.real()?,
                            height: from.real()?,
                            reach: from.list(three)?,
                            glyphs: from.bytes()?.to_vec(),
                        })
                    })?,
                }),
            },
        })
    }
}

const HAS_ORIGIN: u8 = 1;
const IS_ECHO: u8 = 2;
const IS_HYPHEN: u8 = 4;

impl Glyph {
    pub fn encode(&self, to: &mut Writer) {
        let origin = self.origin.unwrap_or_default();
        let flags = [(HAS_ORIGIN, self.origin.is_some()), (IS_ECHO, origin.is_echo), (IS_HYPHEN, self.is_hyphen)];
        to.byte(flags.iter().filter(|(_, is_set)| *is_set).map(|(flag, _)| flag).sum());
        [self.x, self.y, self.advance, self.size].into_iter().for_each(|real| to.real(real));
        if self.origin.is_some() {
            [origin.file, origin.start, origin.end].into_iter().for_each(|number| to.number(number));
        }
        // What one glyph stands for is short.
        let text = &self.text[..self.text.floor_char_boundary(usize::from(u8::MAX))];
        to.byte(text.len() as u8);
        to.0.extend(text.as_bytes());
    }
}

/// The glyphs of a page, in the order they are drawn.
pub struct Glyphs<'a>(pub Reader<'a>);

impl Iterator for Glyphs<'_> {
    type Item = Glyph;

    fn next(&mut self) -> Option<Glyph> {
        let from = &mut self.0;
        let flags = from.byte().ok()?;
        let mut real = || from.real().ok();
        let (x, y, advance, size) = (real()?, real()?, real()?, real()?);
        let origin = match flags & HAS_ORIGIN {
            0 => None,
            _ => {
                let mut number = || from.number().ok();
                let (file, start, end) = (number()?, number()?, number()?);
                Some(Origin { file, start, end, is_echo: flags & IS_ECHO != 0 })
            }
        };
        let length = from.byte().ok()?;
        let text = String::from_utf8_lossy(from.take(usize::from(length)).ok()?).into_owned();
        Some(Glyph { text, x, y, advance, size, origin, is_hyphen: flags & IS_HYPHEN != 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sent_is_what_arrives() {
        let question = Question {
            number: 7,
            root: "C:/a".into(),
            main: "C:/a/main.typ".into(),
            texts: vec![("C:/a/main.typ".into(), "= 𝕏\r\n".into()), ("C:/a/b.typ".into(), String::new())],
            ahead: -300,
            is_fresh: true,
        };
        assert_eq!(Question::decode(&question.encode()).unwrap(), question);
        let glyph = Glyph {
            text: "ffi".into(),
            x: 1.5,
            origin: Some(Origin { file: 1, start: 3, end: 6, is_echo: true }),
            ..Glyph::default()
        };
        let plain = Glyph { text: "-".into(), is_hyphen: true, ..Glyph::default() };
        let mut glyphs = Writer::default();
        glyph.encode(&mut glyphs);
        plain.encode(&mut glyphs);
        let sheet = Sheet { width: 595.0, height: 842.0, reach: vec![(1, 3, 6)], glyphs: glyphs.0 };
        let answer = Answer {
            number: 7,
            files: vec![
                File { path: "b.typ".into(), hash: Some([3; 32]), is_missing: false },
                File { path: "c.typ".into(), hash: None, is_missing: true },
            ],
            packages: vec!["@preview/a:1.0.0".into()],
            problems: vec![Problem {
                is_error: true,
                text: "no".into(),
                hints: vec!["so".into()],
                place: Some((0, 1, 2)),
            }],
            pages: Some(Pages { pdf: vec![1, 2, 3], sheets: vec![sheet] }),
            spent: [1.0, 2.0, 3.0],
        };
        let there = Answer::decode(&answer.encode()).unwrap();
        assert_eq!(there, answer);
        let sheets = there.pages.unwrap().sheets;
        assert_eq!(Glyphs(Reader(&sheets[0].glyphs)).collect::<Vec<_>>(), [glyph, plain]);
    }

    #[test]
    fn half_a_message_is_an_error_and_none_is_the_end() {
        let mut pipe = Vec::new();
        send(&mut pipe, b"one").unwrap();
        assert_eq!(receive(&mut pipe.as_slice()).unwrap().as_deref(), Some(&b"one"[..]));
        assert_eq!(receive(&mut &[][..]).unwrap(), None);
        assert!(receive(&mut &pipe[..9]).is_err());
        assert!(receive(&mut &[255; 8][..]).is_err());
        let whole = Question::default().encode();
        assert!(Question::decode(&whole[..whole.len() - 1]).is_err());
    }
}
