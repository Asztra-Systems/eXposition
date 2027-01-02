//! A file that the researcher hands to Lemma, so that its programs can read it.
//!
//! It is read once. What is shown, chosen and handed over is what was there then,
//! whatever becomes of the file. Of a table only those columns leave that were chosen.

use std::io::Read;
use std::path::Path;

use crate::files::ContentHash;

/// More than this is a matter for the command line.
pub const LARGEST: u64 = 256 << 20;
/// From here on the researcher is told that it is large, and says yes to that.
pub const LARGE: u64 = 32 << 20;
/// A table with more columns than this is handed over as a whole or not at all.
const MOST_COLUMNS: usize = 200;
/// Lemma takes names of at most this length.
const LONGEST_NAME: usize = 60;

#[derive(Debug, PartialEq, Eq)]
pub struct Brought {
    /// As the researcher knows it.
    pub name: String,
    bytes: Vec<u8>,
    /// What stands above the columns, if it is a table with the same number in each row.
    pub columns: Vec<String>,
    separator: u8,
}

impl Brought {
    pub fn read(path: &Path) -> Result<Self, String> {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let unreadable = |error: std::io::Error| format!("{name} cannot be read. {error}");
        let file = std::fs::File::open(path).map_err(unreadable)?;
        if !file.metadata().map_err(unreadable)?.is_file() {
            return Err(format!("{name} is no file."));
        }
        let mut bytes = Vec::new();
        file.take(LARGEST + 1).read_to_end(&mut bytes).map_err(unreadable)?;
        match bytes.len() as u64 {
            0 => Err(format!("{name} is empty.")),
            size if size > LARGEST => Err(format!("{name} is larger than 256 MB. Nothing of it was taken.")),
            _ => Ok(Self::new(name, bytes)),
        }
    }

    pub fn new(name: String, bytes: Vec<u8>) -> Self {
        let lower = name.to_lowercase();
        let separators: &[u8] = match lower.rsplit_once('.').map(|(_, end)| end) {
            Some("csv") => b",;\t",
            Some("tsv" | "tab") => b"\t",
            _ => b"",
        };
        let found = separators.iter().filter_map(|separator| Some((columns(&bytes, *separator)?, *separator)));
        // The one that splits it into the most columns is the one that was meant.
        let (columns, separator) = found.max_by_key(|(columns, _)| columns.len()).unwrap_or_default();
        Self { name, bytes, columns, separator }
    }

    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// The name that Lemma and its programs have for it.
    pub fn plain_name(&self) -> String {
        let plain = |one: char| if one.is_ascii_alphanumeric() || "._-".contains(one) { one } else { '_' };
        let name: String = self.name.chars().map(plain).collect();
        // The end says what it is, so it stays.
        let name = &name[name.len().saturating_sub(LONGEST_NAME)..];
        if name.starts_with(|first: char| first.is_ascii_alphanumeric()) { name.to_owned() } else { format!("f{name}") }
    }

    /// What is handed over, and its hash. With a choice of columns it has only those.
    pub fn taken(&self, chosen: &[usize]) -> (Vec<u8>, String) {
        let bytes = match self.columns.is_empty() || chosen.len() == self.columns.len() {
            true => self.bytes.clone(),
            false => {
                let mut all = Vec::new();
                for row in (Rows { rest: without_mark(&self.bytes), separator: self.separator }).flatten() {
                    for (at, column) in chosen.iter().enumerate() {
                        if at > 0 {
                            all.push(self.separator);
                        }
                        all.extend_from_slice(row[*column]);
                    }
                    // An empty line would be none of the rows.
                    if chosen.len() == 1 && row[chosen[0]].is_empty() {
                        all.extend_from_slice(b"\"\"");
                    }
                    all.push(b'\n');
                }
                all
            }
        };
        let hash = ContentHash::of(&bytes).to_string();
        (bytes, hash)
    }
}

fn without_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// The names of the columns, if every row has as many fields as there are names.
fn columns(bytes: &[u8], separator: u8) -> Option<Vec<String>> {
    if bytes.contains(&0) {
        return None;
    }
    let mut rows = Rows { rest: without_mark(bytes), separator };
    let first = rows.next()??;
    if !(2..=MOST_COLUMNS).contains(&first.len()) || !rows.all(|row| row.is_some_and(|row| row.len() == first.len())) {
        return None;
    }
    first.into_iter().map(name_of).collect()
}

fn name_of(field: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(field).ok()?.trim();
    let inner = text.strip_prefix('"').and_then(|text| text.strip_suffix('"'));
    Some(inner.map_or_else(|| text.to_owned(), |inner| inner.replace("\"\"", "\"")))
}

/// The rows of a table, each field as it stands in the file. `None` in the place of a
/// row says that this is no table.
struct Rows<'a> {
    rest: &'a [u8],
    separator: u8,
}

impl<'a> Rows<'a> {
    /// The next field, and whether the row goes on after it.
    fn field(&mut self) -> Option<(&'a [u8], bool)> {
        let all = self.rest;
        let mut end = 0;
        if all.first() == Some(&b'"') {
            end = 1;
            loop {
                end += all[end..].iter().position(|one| *one == b'"')? + 1;
                // Two of them stand for one that belongs to the text.
                if all.get(end) != Some(&b'"') {
                    break;
                }
                end += 1;
            }
            if !matches!(all.get(end), None | Some(b'\r' | b'\n')) && all.get(end) != Some(&self.separator) {
                return None;
            }
        }
        let ends = |one: &u8| *one == self.separator || *one == b'\n';
        let stop = all[end..].iter().position(ends).map_or(all.len(), |at| end + at);
        let goes_on = all.get(stop) == Some(&self.separator);
        self.rest = all.get(stop + 1..).unwrap_or_default();
        let field = &all[..stop];
        Some((if goes_on { field } else { field.strip_suffix(b"\r").unwrap_or(field) }, goes_on))
    }
}

impl<'a> Iterator for Rows<'a> {
    type Item = Option<Vec<&'a [u8]>>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.rest.is_empty() {
            let mut row = Vec::new();
            loop {
                let Some((field, goes_on)) = self.field() else {
                    self.rest = b"";
                    return Some(None);
                };
                row.push(field);
                if !goes_on {
                    break;
                }
            }
            // An empty line is no row.
            if row != [b""] {
                return Some(Some(row));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brought(name: &str, text: &str) -> Brought {
        Brought::new(name.into(), text.as_bytes().to_vec())
    }

    fn taken(one: &Brought, chosen: &[usize]) -> String {
        String::from_utf8(one.taken(chosen).0).unwrap()
    }

    #[test]
    fn of_a_table_only_the_chosen_columns_are_taken() {
        let text = "\u{feff}n,\"name, in full\",value\r\n1,\"Ada \"\"A.\"\" ℚ\",2.5\r\n\r\n2,\"two\nlines\",3\r\n";
        let one = brought("Values.CSV", text);
        assert_eq!(one.columns, ["n", "name, in full", "value"]);
        assert_eq!(taken(&one, &[0, 2]), "n,value\n1,2.5\n2,3\n");
        assert_eq!(taken(&one, &[1]), "\"name, in full\"\n\"Ada \"\"A.\"\" ℚ\"\n\"two\nlines\"\n");
        // All of it is the file itself.
        assert_eq!(taken(&one, &[0, 1, 2]), text);
        assert_eq!(one.taken(&[0]).1, ContentHash::of(b"n\n1\n2\n").to_string());
    }

    #[test]
    fn a_table_is_split_as_it_was_written() {
        assert_eq!(brought("a.csv", "x;y\n1,5;2,5\n").columns, ["x", "y"]);
        assert_eq!(brought("a.tsv", "x\ty, z\n1\t2").columns, ["x", "y, z"]);
        assert_eq!(taken(&brought("a.tsv", "x\ty\n1\t2"), &[1]), "y\n2\n");
        // The last field of a row can be empty.
        assert_eq!(taken(&brought("a.csv", "x,y\n1,\n"), &[1]), "y\n\"\"\n");
    }

    #[test]
    fn what_is_no_even_table_has_no_columns_to_choose() {
        for (name, text) in [
            ("a.txt", "x,y\n1,2\n"),
            ("a.csv", "only\n1\n"),
            ("a.csv", "x,y\n1,2,3\n"),
            ("a.csv", "x,y\n\"never closed,2\n"),
            ("a.csv", "x,y\n\"1\"2,3\n"),
            ("a.csv", "x\0,y\n1,2\n"),
        ] {
            let one = brought(name, text);
            assert_eq!(one.columns, [] as [String; 0], "{text}");
            assert_eq!(taken(&one, &[]), text, "as a whole it can be taken");
        }
    }

    #[test]
    fn a_name_is_one_that_lemma_takes() {
        assert_eq!(brought("Werte ℚ (1).csv", "x").plain_name(), "Werte____1_.csv");
        assert_eq!(brought(".hidden", "x").plain_name(), "f.hidden");
        let long = brought(&format!("{}.csv", "a".repeat(300)), "x").plain_name();
        assert!(long.len() <= LONGEST_NAME + 1 && long.ends_with(".csv"), "{long}");
    }

    #[test]
    fn a_file_counts_as_it_was_when_it_was_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.csv");
        std::fs::write(&path, "x,y\n1,2\n").unwrap();
        let one = Brought::read(&path).unwrap();
        std::fs::write(&path, "x,y\n9,9\n").unwrap();
        assert_eq!(taken(&one, &[1]), "y\n2\n");
        std::fs::write(&path, "").unwrap();
        assert!(Brought::read(&path).unwrap_err().contains("empty"));
        assert!(Brought::read(folder.path()).is_err());
    }
}
