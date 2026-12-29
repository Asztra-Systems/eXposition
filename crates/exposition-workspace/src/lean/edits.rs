//! What Lean would write in place of something, and whether it may.
//!
//! Lean's suggestions arrive as edits of a text that it names by its version.
//! Finding a place to look at may be off by a letter, writing may not. So
//! nothing here is rounded: a place that does not exist in the text exactly as
//! Lean counts it makes the whole suggestion void.

use std::ops::Range;

use serde_json::Value;

use super::positions::{Lines, Position, Span};

/// A change that Lean offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    /// As Lean calls it.
    pub title: String,
    pub change: Result<Change, Refused>,
}

/// Edits of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub uri: String,
    pub version: i64,
    pub edits: Vec<(Span, String)>,
}

/// Why something that Lean offers is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It wants a command run, files made or moved, or another file changed.
    NotAnEdit,
    /// It does not say which text it is about.
    Unversioned,
    /// It cannot be read.
    Malformed,
    /// It is about another text than the one there is.
    Stale,
    /// Places that are not in the text, or that overlap.
    Misplaced,
}

impl Action {
    /// Read one of Lean's code actions. `None` for what is none.
    pub fn of(action: &Value) -> Option<Self> {
        let title = action.get("title")?.as_str()?.to_owned();
        let is_there = |field: &str| action.get(field).is_some_and(|value| !value.is_null());
        let change = match action.get("edit").filter(|edit| !edit.is_null()) {
            _ if is_there("command") || is_there("disabled") => Err(Refused::NotAnEdit),
            None => Err(Refused::NotAnEdit),
            Some(edit) => change(edit),
        };
        Some(Self { title, change })
    }
}

fn change(edit: &Value) -> Result<Change, Refused> {
    // The older form names no versions.
    if edit.get("changes").and_then(Value::as_object).is_some_and(|changes| !changes.is_empty()) {
        return Err(Refused::Unversioned);
    }
    let documents = edit.get("documentChanges").and_then(Value::as_array).ok_or(Refused::NotAnEdit)?;
    // Making, renaming and deleting files stands in the same list.
    let [document] = &documents[..] else { return Err(Refused::NotAnEdit) };
    if document.get("kind").is_some_and(|kind| !kind.is_null()) {
        return Err(Refused::NotAnEdit);
    }
    let about = document.get("textDocument").ok_or(Refused::Malformed)?;
    let uri = about.get("uri").and_then(Value::as_str).ok_or(Refused::Malformed)?.to_owned();
    let version = about.get("version").and_then(Value::as_i64).ok_or(Refused::Unversioned)?;
    let edits = document.get("edits").and_then(Value::as_array).ok_or(Refused::Malformed)?;
    let read = |edit: &Value| {
        let span = edit.get("range").and_then(|range| serde_json::from_value::<Span>(range.clone()).ok());
        Some((span?, edit.get("newText")?.as_str()?.to_owned()))
    };
    let edits: Vec<_> = edits.iter().map(read).collect::<Option<_>>().ok_or(Refused::Malformed)?;
    if edits.is_empty() { Err(Refused::Malformed) } else { Ok(Change { uri, version, edits }) }
}

/// The offset of a place that is in the text exactly: on a line there is, not
/// past its end and not inside a letter.
fn exact(lines: &Lines, position: Position) -> Option<usize> {
    let offset = lines.offset(position);
    (lines.position(offset) == position).then_some(offset)
}

impl Change {
    /// What it means for the text of the file, from the beginning to the end,
    /// or why it may not be done. All of it or nothing.
    pub fn check(&self, uri: &str, version: i64, text: &str) -> Result<Vec<(Range<usize>, String)>, Refused> {
        if self.uri != uri {
            return Err(Refused::NotAnEdit);
        }
        if self.version != version {
            return Err(Refused::Stale);
        }
        let lines = Lines::of(text);
        // Lean writes a line end as one letter, whatever the file has.
        let is_crlf = text.contains("\r\n");
        let mut edits = Vec::with_capacity(self.edits.len());
        for (span, new) in &self.edits {
            let start = exact(&lines, span.start).ok_or(Refused::Misplaced)?;
            let end = exact(&lines, span.end).filter(|end| *end >= start).ok_or(Refused::Misplaced)?;
            let new = new.replace("\r\n", "\n");
            edits.push((start..end, if is_crlf { new.replace('\n', "\r\n") } else { new }));
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let clashes = |pair: &[(Range<usize>, String)]| {
            let (first, second) = (&pair[0].0, &pair[1].0);
            // Two that begin at one place have no order that Lean could mean.
            second.start < first.end || second.start == first.start
        };
        if edits.windows(2).any(clashes) { Err(Refused::Misplaced) } else { Ok(edits) }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const URI: &str = "file:///a.lean";

    fn at(line: u32, start: u32, end: u32) -> Value {
        json!({ "start": { "line": line, "character": start }, "end": { "line": line, "character": end } })
    }

    fn action(edits: Value) -> Action {
        let document = json!({ "textDocument": { "uri": URI, "version": 3 }, "edits": edits });
        let action =
            json!({ "title": "Try this: ring", "kind": "quickfix", "edit": { "documentChanges": [document] } });
        Action::of(&action).unwrap()
    }

    fn checked(edits: Value, text: &str) -> Result<Vec<(Range<usize>, String)>, Refused> {
        action(edits).change.unwrap().check(URI, 3, text)
    }

    #[test]
    fn an_edit_is_placed_by_utf16_units_and_written_with_the_files_line_ends() {
        let text = "theorem t (𝔽 : Type) : p := by\r\n  simp? -- 𝔽\r\n";
        let new = "simp only\n    [h]";
        assert_eq!(
            checked(json!([{ "range": at(1, 2, 7), "newText": new }]), text),
            Ok(vec![(37..42, "simp only\r\n    [h]".into())])
        );
        let unix = text.replace("\r\n", "\n");
        assert_eq!(checked(json!([{ "range": at(1, 2, 7), "newText": new }]), &unix), Ok(vec![(36..41, new.into())]));
        assert_eq!(&text[37..42], "simp?");
        // Behind the letter of two units.
        assert_eq!(checked(json!([{ "range": at(0, 11, 13), "newText": "K" }]), text), Ok(vec![(11..15, "K".into())]));
    }

    #[test]
    fn edits_side_by_side_are_two_and_edits_over_each_other_are_none() {
        let text = "exact a <;> exact b\n";
        let both = json!([{ "range": at(0, 6, 7), "newText": "y" }, { "range": at(0, 0, 6), "newText": "have " }]);
        assert_eq!(checked(both, text), Ok(vec![(0..6, "have ".into()), (6..7, "y".into())]));
        for edits in [
            json!([{ "range": at(0, 0, 6), "newText": "" }, { "range": at(0, 5, 7), "newText": "" }]),
            json!([{ "range": at(0, 3, 3), "newText": "a" }, { "range": at(0, 3, 3), "newText": "b" }]),
        ] {
            assert_eq!(checked(edits, text), Err(Refused::Misplaced));
        }
    }

    /// Going to a place rounds it into the text. Writing there would be wrong.
    #[test]
    fn places_that_are_not_in_the_text_exactly_are_refused() {
        let text = "𝔽 x\r\ny";
        for (what, range) in [
            ("inside a letter", at(0, 1, 2)),
            ("ends inside a letter", at(0, 0, 1)),
            ("past the end of the line", at(0, 0, 5)),
            ("past the last line", at(2, 0, 0)),
            ("past the end of the text", at(1, 0, 2)),
            ("backwards", at(0, 4, 2)),
        ] {
            assert_eq!(checked(json!([{ "range": range, "newText": "z" }]), text), Err(Refused::Misplaced), "{what}");
        }
        // One of them is wrong, so none is made.
        let one_wrong = json!([{ "range": at(1, 0, 1), "newText": "z" }, { "range": at(9, 0, 0), "newText": "z" }]);
        assert_eq!(checked(one_wrong, text), Err(Refused::Misplaced));
    }

    #[test]
    fn an_edit_of_another_text_or_another_file_is_refused() {
        let change = action(json!([{ "range": at(0, 0, 1), "newText": "" }])).change.unwrap();
        assert_eq!(change.check(URI, 4, "x"), Err(Refused::Stale));
        assert_eq!(change.check("file:///b.lean", 3, "x"), Err(Refused::NotAnEdit));
    }

    #[test]
    fn only_edits_of_one_file_that_names_its_version_are_read_as_edits() {
        let edit = json!([{ "range": at(0, 0, 1), "newText": "" }]);
        let versioned = |version: Value| json!({ "textDocument": { "uri": URI, "version": version }, "edits": edit });
        let read = |action: Value| Action::of(&action).unwrap().change.map(|_| ());
        let good = json!({ "documentChanges": [versioned(json!(3))] });
        assert_eq!(read(json!({ "title": "", "edit": good, "command": null, "data": {} })), Ok(()));
        for (what, action, refused) in [
            ("a command", json!({ "title": "", "edit": good, "command": { "command": "x" } }), Refused::NotAnEdit),
            ("nothing", json!({ "title": "" }), Refused::NotAnEdit),
            (
                "no version",
                json!({ "title": "", "edit": { "documentChanges": [versioned(Value::Null)] } }),
                Refused::Unversioned,
            ),
            ("the older form", json!({ "title": "", "edit": { "changes": { URI: edit } } }), Refused::Unversioned),
            (
                "two files",
                json!({ "title": "", "edit": { "documentChanges": [versioned(json!(3)), versioned(json!(3))] } }),
                Refused::NotAnEdit,
            ),
            (
                "a file to delete",
                json!({ "title": "", "edit": { "documentChanges": [{ "kind": "delete", "uri": URI }] } }),
                Refused::NotAnEdit,
            ),
            (
                "a place without an end",
                json!({ "title": "", "edit": { "documentChanges": [
                    { "textDocument": { "uri": URI, "version": 3 }, "edits": [{ "range": {}, "newText": "" }] }
                ] } }),
                Refused::Malformed,
            ),
        ] {
            assert_eq!(read(action), Err(refused), "{what}");
        }
        assert_eq!(Action::of(&json!({ "edit": {} })), None);
    }
}
