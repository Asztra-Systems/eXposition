//! What a file declares and what a project does, as Lean lists it.

use std::path::PathBuf;

use serde_json::Value;

use super::positions::{Lines, Span};
use super::uri;

/// A declaration, a namespace or a section of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// As it is written there.
    pub name: String,
    /// With the namespaces around it.
    pub full: String,
    pub is_namespace: bool,
    /// How many namespaces and sections it stands in.
    pub depth: usize,
    /// All of it, with its proof.
    pub span: Span,
    /// Its name.
    pub place: Span,
}

/// Something of the project or of a package, found by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// With all its namespaces.
    pub name: String,
    pub file: PathBuf,
    pub place: Span,
}

/// A place in some file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub file: PathBuf,
    pub span: Span,
}

const NAMESPACE: u64 = 3;

fn span(value: &Value, field: &str) -> Option<Span> {
    serde_json::from_value(value.get(field)?.clone()).ok()
}

/// The symbols of a file from its beginning to its end. What cannot be read is
/// left out.
pub fn symbols(answer: &Value) -> Vec<Symbol> {
    let mut found = Vec::new();
    // Not by recursion: a file can open as many sections as it likes.
    let mut left: Vec<(&Value, String, usize)> = Vec::new();
    fn listed(value: &Value) -> impl Iterator<Item = &Value> {
        value.as_array().map(Vec::as_slice).unwrap_or_default().iter().rev()
    }
    left.extend(listed(answer).map(|symbol| (symbol, String::new(), 0)));
    while let Some((symbol, around, depth)) = left.pop() {
        let name = symbol.get("name").and_then(Value::as_str).unwrap_or_default();
        let is_namespace = symbol.get("kind").and_then(Value::as_u64) == Some(NAMESPACE);
        let full = match name.strip_prefix("_root_.") {
            Some(own) => own.to_owned(),
            None if around.is_empty() => name.to_owned(),
            None => format!("{around}.{name}"),
        };
        // Lean lists a section like a namespace, by a name in angle brackets.
        let is_section = is_namespace && (name.is_empty() || name.starts_with('<'));
        if let Some(parts) = symbol.get("children") {
            let around = if is_section { around.clone() } else { full.clone() };
            left.extend(listed(parts).map(|part| (part, around.clone(), depth + 1)));
        }
        let (Some(whole), Some(place)) = (span(symbol, "range"), span(symbol, "selectionRange")) else { continue };
        if !name.is_empty() {
            let full = if is_section { name.to_owned() } else { full };
            found.push(Symbol { name: name.to_owned(), full, is_namespace, depth, span: whole, place });
        }
    }
    found
}

/// Lean lists a section with a name just like a namespace. The text tells them
/// apart, so that nothing gets a section into its name.
pub fn without_sections(symbols: &mut [Symbol], text: &str) {
    let lines = Lines::of(text);
    // What is around, with whether it is part of a name.
    let mut around: Vec<Option<String>> = Vec::new();
    for symbol in symbols {
        around.truncate(symbol.depth);
        let start = lines.offset(symbol.span.start);
        let is_section = symbol.is_namespace
            && text[start..].split_whitespace().find(|word| !SECTION_WORDS.contains(word)) == Some("section");
        if !symbol.name.starts_with('<') {
            let own = symbol.name.strip_prefix("_root_.");
            symbol.full = match own {
                Some(own) => own.to_owned(),
                None => around
                    .iter()
                    .flatten()
                    .map(String::as_str)
                    .chain([symbol.name.as_str()])
                    .collect::<Vec<_>>()
                    .join("."),
            };
        }
        around.push((symbol.is_namespace && !is_section && !symbol.name.starts_with('<')).then(|| symbol.name.clone()));
    }
}

/// What may stand before the word `section`.
const SECTION_WORDS: [&str; 4] = ["public", "noncomputable", "meta", "@[expose]"];

/// What the whole project has by a name. Lean finds what is only similar, too.
pub fn found(answer: &Value) -> Vec<Found> {
    let read = |symbol: &Value| {
        let location = symbol.get("location")?;
        Some(Found {
            name: symbol.get("name")?.as_str()?.to_owned(),
            file: uri::uri_to_path(location.get("uri")?.as_str()?)?,
            place: span(location, "range")?,
        })
    };
    answer.as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(read).collect()
}

pub fn locations(answer: &Value) -> Vec<Location> {
    let read = |place: &Value| {
        Some(Location { file: uri::uri_to_path(place.get("uri")?.as_str()?)?, span: span(place, "range")? })
    };
    answer.as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(read).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn symbol(name: &str, kind: u8, line: u32, children: Value) -> Value {
        let range = json!({ "start": { "line": line, "character": 0 }, "end": { "line": line + 1, "character": 0 } });
        json!({ "name": name, "kind": kind, "range": range, "selectionRange": range, "children": children, "new": 1 })
    }

    #[test]
    fn a_declaration_has_the_namespaces_around_it_and_no_sections() {
        let inner = json!([
            symbol("pair", 6, 1, Value::Null),
            symbol("<section>", 3, 2, json!([symbol("Deep.lemma", 6, 3, json!([]))])),
            symbol("_root_.top", 6, 4, Value::Null),
            { "name": "no place", "kind": 6 },
        ]);
        let answer = json!([symbol("Paper", 3, 0, inner), symbol("last", 14, 6, Value::Null)]);
        let listed: Vec<_> = symbols(&answer).into_iter().map(|symbol| (symbol.full, symbol.depth)).collect();
        let expected =
            [("Paper", 0), ("Paper.pair", 1), ("<section>", 1), ("Paper.Deep.lemma", 2), ("top", 1), ("last", 0)];
        assert_eq!(listed, expected.map(|(name, depth)| (name.to_owned(), depth)));
        assert_eq!(symbols(&Value::Null), []);
    }

    #[test]
    fn a_section_with_a_name_is_told_from_a_namespace_by_the_text() {
        let text = "namespace A\nnoncomputable section Of.Names\ntheorem one\nend Of.Names\nnamespace B\ntheorem two\n";
        let inner = json!([
            symbol("Of.Names", 3, 1, json!([symbol("one", 6, 2, Value::Null)])),
            symbol("B", 3, 4, json!([symbol("two", 6, 5, Value::Null)])),
        ]);
        let mut listed = symbols(&json!([symbol("A", 3, 0, inner)]));
        assert_eq!(listed[2].full, "A.Of.Names.one");
        without_sections(&mut listed, text);
        let names: Vec<_> = listed.iter().filter(|symbol| !symbol.is_namespace).map(|s| s.full.as_str()).collect();
        assert_eq!(names, ["A.one", "A.B.two"]);
    }
}
