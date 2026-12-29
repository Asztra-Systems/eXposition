//! The public number of a work: a DOI, or the number of a preprint at arXiv.
//!
//! What a researcher pastes may be an address or have a label before it. That is taken
//! apart here, on this computer. Only what is left of it is ever sent anywhere.

use std::fmt::{self, Display};
use std::sync::LazyLock;

use regex::Regex;

/// A DOI is at most this long here. None that is in use comes near it.
const LONGEST: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Identifier {
    /// As it was written. Capitals do not count in it.
    Doi(String),
    Arxiv(Arxiv),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arxiv {
    /// Without its version, like `1706.03762` or `math/0211159`.
    pub id: String,
    pub version: Option<u32>,
}

impl Display for Arxiv {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.version {
            Some(version) => write!(f, "{}v{version}", self.id),
            None => f.write_str(&self.id),
        }
    }
}

impl Display for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Doi(doi) => write!(f, "DOI {doi}"),
            Self::Arxiv(arxiv) => write!(f, "arXiv {arxiv}"),
        }
    }
}

static NEW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{2}(?:0[1-9]|1[0-2])\.\d{4,5})(?:v([1-9]\d{0,3}))?$").expect("a pattern"));
/// Until 2007 they had the name of an archive.
static OLD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-z]+(?:-[a-z]+)?(?:\.[A-Z]{2})?/\d{2}(?:0[1-9]|1[0-2])\d{3})(?:v([1-9]\d{0,3}))?$")
        .expect("a pattern")
});
static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^10\.\d{4,9}(?:\.\d+)*/\S+$").expect("a pattern"));

/// The rest of a text after this, whatever its capitals are.
fn after<'a>(text: &'a str, before: &str) -> Option<&'a str> {
    let head = text.get(..before.len())?;
    head.eq_ignore_ascii_case(before).then(|| &text[before.len()..])
}

/// What the escapes of an address stand for.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digits = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

/// Without the end of the sentence it was copied from.
fn bare(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        let shorter = match text.chars().next_back() {
            Some('.' | ',' | ';' | '"' | '\'' | '\u{201d}') => {
                &text[..text.len() - text.chars().next_back().map_or(0, char::len_utf8)]
            }
            // These can belong to a DOI, if they were opened in it.
            Some(')') if text.matches(')').count() > text.matches('(').count() => &text[..text.len() - 1],
            Some('>') if text.matches('>').count() > text.matches('<').count() => &text[..text.len() - 1],
            Some(']') if text.matches(']').count() > text.matches('[').count() => &text[..text.len() - 1],
            _ => return text,
        };
        text = shorter;
    }
}

impl Arxiv {
    fn parse(text: &str) -> Option<Self> {
        let found = NEW.captures(text).or_else(|| OLD.captures(text))?;
        let version = found.get(2).and_then(|version| version.as_str().parse().ok());
        Some(Self { id: found[1].to_owned(), version })
    }

    /// The number, without the section that an old one may be written with, as in
    /// `math.DG/0211159`.
    fn bare_id(&self) -> String {
        let (archive, number) = self.id.split_once('/').unwrap_or(("", &self.id));
        format!("{}/{number}", archive.split('.').next().unwrap_or_default()).to_lowercase()
    }

    /// Whether both are the same preprint, in whatever version.
    pub fn is_same_work(&self, other: &Self) -> bool {
        self.bare_id() == other.bare_id()
    }

    /// The number in a text that has it with a label or an address, such as
    /// `arXiv preprint arXiv:1706.03762`.
    pub fn within(text: &str) -> Option<Self> {
        let small = text.to_ascii_lowercase();
        let labels = ["arxiv:", "arxiv.org/abs/", "arxiv.org/pdf/"];
        let after = labels.iter().find_map(|label| Some(&text[small.find(label)? + label.len()..]))?;
        let number =
            after.trim_start().split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ')' | ']')).next()?;
        Self::parse(number.trim_end_matches('.').trim_end_matches(".pdf"))
    }

    /// As a bibliography has it, with or without a label, or the class behind it.
    pub fn of(text: &str) -> Option<Self> {
        let text = after(text.trim(), "arXiv:").unwrap_or(text.trim()).trim();
        let number = text.split_once(' ').filter(|(_, class)| class.trim().starts_with('[')).map_or(text, |(id, _)| id);
        Self::parse(number)
    }
}

impl Identifier {
    /// The number in what was pasted, if that is one and nothing else.
    pub fn parse(text: &str) -> Option<Self> {
        let text = bare(text.trim().trim_start_matches(['<', '"', '\'', '\u{201c}', '(', '[']));
        if text.is_empty() || text.len() > LONGEST || text.contains(char::is_control) {
            return None;
        }
        let address = after(text, "https://").or_else(|| after(text, "http://"));
        let (is_address, rest) = (address.is_some(), address.unwrap_or(text));
        let host = |rest: &'_ str, names: &[&str]| names.iter().find_map(|name| after(rest, name).map(str::to_owned));
        if let Some(path) = host(rest, &["doi.org/", "dx.doi.org/", "www.doi.org/"]) {
            let path = path.split(['?', '#']).next().unwrap_or_default();
            return Self::doi(bare(&decoded(path)?));
        }
        if let Some(path) = host(rest, &["arxiv.org/", "www.arxiv.org/", "export.arxiv.org/"]) {
            let path = path.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
            let id =
                ["abs/", "pdf/", "html/", "format/", "e-print/", "src/"].iter().find_map(|kind| after(path, kind))?;
            let id = id.strip_suffix(".pdf").unwrap_or(id);
            return Arxiv::parse(id).map(Self::Arxiv);
        }
        if is_address {
            return None;
        }
        if let Some(rest) = after(text, "arXiv:") {
            // An old listing puts its section after it.
            return Arxiv::parse(rest.split_whitespace().next()?).map(Self::Arxiv);
        }
        if let Some(rest) = after(text, "doi:").or_else(|| after(text, "doi ")) {
            return Self::doi(rest.trim());
        }
        Arxiv::parse(text).map(Self::Arxiv).or_else(|| Self::doi(text))
    }

    fn doi(text: &str) -> Option<Self> {
        DOI.is_match(text).then(|| Self::Doi(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<String> {
        Identifier::parse(text).map(|one| one.to_string())
    }

    #[test]
    fn a_number_is_found_in_the_ways_it_is_pasted() {
        for text in [
            "1706.03762v1",
            "arXiv:1706.03762v1",
            "ARXIV: 1706.03762v1",
            "https://arxiv.org/abs/1706.03762v1",
            "http://www.arxiv.org/pdf/1706.03762v1.pdf",
            "arxiv.org/abs/1706.03762v1?context=cs",
            " <https://export.arxiv.org/abs/1706.03762v1>. ",
        ] {
            assert_eq!(read(text).as_deref(), Some("arXiv 1706.03762v1"), "{text}");
        }
        assert_eq!(read("1706.03762").as_deref(), Some("arXiv 1706.03762"));
        assert_eq!(read("math/0211159v1").as_deref(), Some("arXiv math/0211159v1"));
        assert_eq!(read("https://arxiv.org/abs/math.DG/0211159").as_deref(), Some("arXiv math.DG/0211159"));
        for text in [
            "10.1073/pnas.36.1.48",
            "doi:10.1073/pnas.36.1.48",
            "DOI 10.1073/pnas.36.1.48.",
            "https://doi.org/10.1073/pnas.36.1.48",
            "https://dx.doi.org/10.1073%2Fpnas.36.1.48",
            "(doi.org/10.1073/pnas.36.1.48)",
        ] {
            assert_eq!(read(text).as_deref(), Some("DOI 10.1073/pnas.36.1.48"), "{text}");
        }
    }

    #[test]
    fn the_brackets_of_a_doi_belong_to_it() {
        let doi = "10.1002/(SICI)1097-0312(199607)49:7<637::AID-CPA1>3.0.CO;2-M";
        assert_eq!(read(doi), Some(format!("DOI {doi}")));
        assert_eq!(read(&format!("({doi})")), Some(format!("DOI {doi}")));
        assert_eq!(read("10.1016/0022-1236(82)90072-5").as_deref(), Some("DOI 10.1016/0022-1236(82)90072-5"));
    }

    #[test]
    fn what_is_no_number_is_none() {
        for text in [
            "",
            "Nash",
            "equilibrium 1950",
            "1713.03762",
            "1706.03762v0",
            "math/9999999",
            "10.12/x",
            "10.1073/",
            "https://example.org/10.1073/pnas.36.1.48",
            "https://doi.org.example.org/10.1073/x",
            "https://arxiv.org/list/math/new",
            "https://doi.org/10.1073%2",
            "10.1073/a b",
            "10.1073/a\u{0}b",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(read(&format!("10.1073/{}", "x".repeat(LONGEST))), None);
    }

    #[test]
    fn two_versions_are_one_work() {
        let one = Arxiv::of("arXiv:1706.03762v1").unwrap();
        assert!(one.is_same_work(&Arxiv::of("1706.03762v7").unwrap()));
        assert!(!one.is_same_work(&Arxiv::of("1706.03763").unwrap()));
    }
}
