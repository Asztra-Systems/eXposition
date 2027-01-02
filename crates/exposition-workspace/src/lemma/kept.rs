//! The content of files that Lemma keeps, as it comes and goes: in pieces, as text.

use crate::files::ContentHash;

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The most that `read_kept` gives at once, and that `import_data` takes.
pub const MOST_READ: usize = 196_608;
pub const MOST_SENT: usize = 524_288;

/// Base64 with its padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let all = three.iter().fold(0_u32, |all, byte| all << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for at in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * at) & 63) as usize];
            text.push(if at <= three.len() { char::from(letter) } else { '=' });
        }
    }
    text
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let plain = text.strip_suffix("==").or_else(|| text.strip_suffix('=')).unwrap_or(text);
    let mut bytes = Vec::with_capacity(plain.len() * 3 / 4);
    for four in plain.as_bytes().chunks(4) {
        let mut all = 0_u32;
        for letter in four {
            all = all << 6 | LETTERS.iter().position(|one| one == letter)? as u32;
        }
        all <<= 6 * (4 - four.len());
        bytes.extend_from_slice(&all.to_be_bytes()[1..four.len()]);
    }
    Some(bytes)
}

/// A file that comes in pieces.
#[derive(Debug, Default)]
pub struct Coming {
    bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Came {
    /// The next piece begins here.
    More(usize),
    Whole(Vec<u8>),
    /// It is not what was announced.
    Wrong,
}

impl Coming {
    /// Take a piece in. The whole has to have this size and this hash in the end.
    pub fn take(&mut self, piece: &serde_json::Value, bytes: u64, sha256: &str) -> Came {
        let data = piece["data"].as_str().and_then(decode);
        let (Some(data), Some(offset)) = (data, piece["offset"].as_u64()) else { return Came::Wrong };
        let is_last = piece["end"] == true;
        if offset != self.bytes.len() as u64 || (self.bytes.len() + data.len()) as u64 > bytes {
            return Came::Wrong;
        }
        let has_grown = !data.is_empty();
        self.bytes.extend(data);
        match is_last {
            false if has_grown => Came::More(self.bytes.len()),
            false => Came::Wrong,
            true if self.bytes.len() as u64 == bytes && ContentHash::of(&self.bytes).to_string() == sha256 => {
                Came::Whole(std::mem::take(&mut self.bytes))
            }
            true => Came::Wrong,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn bytes_come_back_as_they_were() {
        for (bytes, text) in [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foob", "Zm9vYg==")]
        {
            assert_eq!(encode(bytes), text);
            assert_eq!(decode(text).as_deref(), Some(bytes));
        }
        let all: Vec<u8> = (0..=255).cycle().take(1000).collect();
        assert_eq!(decode(&encode(&all)), Some(all));
        for wrong in ["Zg", "Zg=", "Z!==", "Zg==Zg=="] {
            assert_eq!(decode(wrong), None, "{wrong}");
        }
        assert_eq!(decode("MSw0LDksMTYK").as_deref(), Some(&b"1,4,9,16\n"[..]));
    }

    #[test]
    fn a_file_is_whole_only_with_its_hash() {
        let hash = ContentHash::of(b"1,4,9,16\n").to_string();
        let piece =
            |offset: usize, data: &[u8], end: bool| json!({ "offset": offset, "data": encode(data), "end": end });
        let mut coming = Coming::default();
        assert_eq!(coming.take(&piece(0, b"1,4,", false), 9, &hash), Came::More(4));
        assert_eq!(coming.take(&piece(4, b"9,16\n", true), 9, &hash), Came::Whole(b"1,4,9,16\n".to_vec()));
        // Another content, another size, a gap, and nothing that would go on for ever.
        assert_eq!(Coming::default().take(&piece(0, b"1,4,9,17\n", true), 9, &hash), Came::Wrong);
        assert_eq!(Coming::default().take(&piece(0, b"1,4,9,16\n\n", false), 9, &hash), Came::Wrong);
        assert_eq!(Coming::default().take(&piece(4, b"9,16\n", true), 9, &hash), Came::Wrong);
        assert_eq!(Coming::default().take(&piece(0, b"", false), 9, &hash), Came::Wrong);
    }
}
