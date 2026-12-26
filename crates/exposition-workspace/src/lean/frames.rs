//! The envelope of the language server protocol: a `Content-Length` header and
//! a JSON body. Sizes are bounded, so a server that goes wrong cannot exhaust
//! memory.

use std::io::{self, BufRead, Read};

use serde_json::Value;

/// Lean's longest answers are lists of completions, of up to some 15 MB.
const MAX_BODY: u64 = 64 << 20;
const MAX_HEADER: u64 = 8 << 10;

pub fn encode(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// The next message body. `None` at the end of the stream.
pub fn read(from: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what);
    let mut left = MAX_HEADER;
    let mut length = None;
    loop {
        let mut line = String::new();
        let read = from.take(left).read_line(&mut line)? as u64;
        left -= read;
        match line.strip_suffix("\r\n") {
            Some("") => break,
            Some(field) => {
                let (name, value) = field.split_once(':').ok_or_else(|| bad("a header line without a colon"))?;
                if name.eq_ignore_ascii_case("content-length") {
                    length = Some(value.trim().parse().map_err(|_| bad("a length that is not a number"))?);
                }
            }
            None if line.is_empty() && left == MAX_HEADER => return Ok(None),
            None => return Err(bad("a header that does not end")),
        }
    }
    let length: u64 = length.ok_or_else(|| bad("a message without its length"))?;
    if length > MAX_BODY {
        return Err(bad("a message that is too long"));
    }
    let mut body = vec![0; length as usize];
    from.read_exact(&mut body)?;
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Cursor};

    use serde_json::json;

    use super::*;

    /// Gives one byte at a time, as a slow pipe would.
    struct Trickle(Cursor<Vec<u8>>);

    impl Read for Trickle {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let one = buffer.len().min(1);
            self.0.read(&mut buffer[..one])
        }
    }

    #[test]
    fn split_and_batched_messages_are_read_whole() {
        let first = json!({"jsonrpc": "2.0", "method": "a", "params": {"x": "α𝔽"}});
        let second = json!({"jsonrpc": "2.0", "id": 3, "result": null});
        let mut bytes = encode(&first);
        bytes.extend(encode(&second));
        bytes.extend(b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: 2\r\n\r\n{}");
        let mut from = BufReader::new(Trickle(Cursor::new(bytes)));
        let mut next = || read(&mut from).unwrap().map(|body| serde_json::from_slice::<Value>(&body).unwrap());
        assert_eq!(next(), Some(first), "the length counts bytes, not characters");
        assert_eq!(next(), Some(second));
        assert_eq!(next(), Some(json!({})));
        assert_eq!(next(), None);
    }

    #[test]
    fn malformed_and_oversized_messages_are_refused() {
        let oversized = format!("Content-Length: {}\r\n\r\n", MAX_BODY + 1);
        let endless = "a".repeat(MAX_HEADER as usize + 1);
        for bad in
            ["Content-Length: abc\r\n\r\n", &oversized, "X-Other: 1\r\n\r\n{}", &endless, "Content-Length: 9\r\n\r\n{}"]
        {
            assert!(read(&mut bad.as_bytes()).is_err(), "{:?}", &bad[..bad.len().min(40)]);
        }
    }
}
