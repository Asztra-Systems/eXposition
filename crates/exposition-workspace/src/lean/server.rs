//! How Lean's language server is started, and the reading of what it writes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use super::names;
use super::positions::Span;
use super::project::Project;
use super::session::{Completion, INITIALIZE, Incoming, Place, Query, Reply, Severity};
use super::uri;
use crate::server::{Said, Server, hold};

/// What was asked under each number, which tells how to read the answer.
#[derive(Clone, Default)]
pub struct Expected(Arc<Mutex<HashMap<i64, Query>>>);

impl Expected {
    pub fn add(&self, id: i64, query: Query) {
        hold(&self.0).insert(id, query);
    }

    pub fn take(&self, id: i64) -> Option<Query> {
        hold(&self.0).remove(&id)
    }
}

pub type Inbox = crate::server::Inbox<Incoming>;

impl Said for Incoming {
    /// Lean reports its progress hundreds of times in a moment. A report that
    /// nobody read yet is replaced by the next one of the same file.
    fn replaces(&self, earlier: &Self) -> bool {
        match (self, earlier) {
            (Self::Progress { uri, .. }, Self::Progress { uri: of, .. })
            | (Self::Messages { uri, .. }, Self::Messages { uri: of, .. }) => uri == of,
            _ => false,
        }
    }

    fn ended(last_words: String) -> Self {
        Self::Ended(last_words)
    }
}

/// Read one message. `None` for those that matter to nobody here.
fn decode(body: &[u8], expected: &Expected) -> serde_json::Result<Option<Incoming>> {
    let envelope: Envelope = serde_json::from_slice(body)?;
    let params = envelope.params.map_or("null", RawValue::get);
    match (envelope.method.as_deref(), envelope.id.and_then(|id| id.as_i64())) {
        (Some("$/lean/fileProgress"), _) => {
            let Progress { text_document, processing } = serde_json::from_str(params)?;
            let (stopped, checked): (Vec<_>, Vec<_>) = processing.iter().partition(|part| part.kind == Some(2));
            let lines = checked.iter().map(|part| part.range.start.line..part.range.end.line + 1).collect();
            let (uri, version) = (text_document.uri, text_document.version);
            Ok(Some(Incoming::Progress { uri, version, lines, stopped: !stopped.is_empty() }))
        }
        (Some("textDocument/publishDiagnostics"), _) => {
            let Published { uri, version, diagnostics } = serde_json::from_str(params)?;
            let read = |found: Diagnostic| {
                let severity = match found.severity {
                    Some(2) => Severity::Warning,
                    Some(3 | 4) => Severity::Note,
                    _ => Severity::Error,
                };
                (severity, found.range, found.message.trim().to_owned())
            };
            Ok(Some(Incoming::Messages { uri, version, messages: diagnostics.into_iter().map(read).collect() }))
        }
        (Some(_), _) | (None, None) => Ok(None),
        (None, Some(INITIALIZE)) => Ok(Some(Incoming::Ready)),
        (None, Some(id)) => {
            let Some(query) = expected.take(id) else { return Ok(None) };
            let result = envelope.result.map_or("null", RawValue::get);
            Ok(Some(match envelope.error {
                Some(Refusal { code: -32800 | -32801, .. }) => Incoming::Dropped { id },
                Some(refusal) => Incoming::Reply { id, reply: Reply::Refused(refusal.message) },
                None => Incoming::Reply { id, reply: answer(query, result)? },
            }))
        }
    }
}

fn answer(query: Query, result: &str) -> serde_json::Result<Reply> {
    Ok(match query {
        Query::Settled => Reply::Settled,
        Query::Goals => Reply::Goals(serde_json::from_str::<Option<Goals>>(result)?.map(|found| found.goals)),
        Query::Term => Reply::Term(serde_json::from_str::<Option<TermGoal>>(result)?.map(|found| found.goal)),
        Query::Hover => Reply::Hover(serde_json::from_str::<Option<Hover>>(result)?.map(|found| found.contents.value)),
        Query::Definition => {
            let links = serde_json::from_str::<Option<Vec<LocationLink>>>(result)?.unwrap_or_default();
            let place = |link: LocationLink| {
                Some(Place { file: uri::uri_to_path(&link.target_uri)?, position: link.target_selection_range.start })
            };
            Reply::Definition(links.into_iter().filter_map(place).collect())
        }
        Query::Completions { typed } => {
            let items = serde_json::from_str::<Option<Suggestions>>(result)?.map(|list| list.items).unwrap_or_default();
            let read = |item: Suggestion| Completion {
                label: item.label.into_owned(),
                kind: item.kind,
                deprecated: item.tags.contains(&1),
            };
            Reply::Completions(names::rank(items.into_iter().map(read).collect(), &typed))
        }
    })
}

#[derive(Deserialize)]
struct Envelope<'a> {
    id: Option<Value>,
    method: Option<String>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<Refusal>,
}

#[derive(Deserialize)]
struct Refusal {
    code: i64,
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    text_document: Versioned,
    processing: Vec<Processing>,
}

#[derive(Deserialize)]
struct Versioned {
    uri: String,
    version: i64,
}

#[derive(Deserialize)]
struct Processing {
    range: Span,
    /// 2 where Lean gave up.
    kind: Option<u8>,
}

#[derive(Deserialize)]
struct Published {
    uri: String,
    version: i64,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Deserialize)]
struct Diagnostic {
    severity: Option<u8>,
    range: Span,
    message: String,
}

#[derive(Deserialize)]
struct Goals {
    goals: Vec<String>,
}

#[derive(Deserialize)]
struct TermGoal {
    goal: String,
}

#[derive(Deserialize)]
struct Hover {
    contents: Markup,
}

#[derive(Deserialize)]
struct Markup {
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocationLink {
    target_uri: String,
    target_selection_range: Span,
}

#[derive(Deserialize)]
struct Suggestions<'a> {
    #[serde(borrow)]
    items: Vec<Suggestion<'a>>,
}

#[derive(Deserialize)]
struct Suggestion<'a> {
    #[serde(borrow)]
    label: Cow<'a, str>,
    #[serde(default)]
    kind: u8,
    #[serde(default)]
    tags: Vec<u8>,
}

/// Start the project's server, with a channel for what is written to it.
pub fn start(project: &Project, expected: Expected, inbox: Inbox) -> io::Result<(Server, mpsc::Sender<Vec<u8>>)> {
    let mut command = Command::new(&project.lake);
    command.arg("serve").current_dir(&project.root);
    Server::start(command, inbox, move |body| decode(body, &expected))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::positions::Position;
    use super::*;

    fn expecting(query: Query) -> Expected {
        let expected = Expected::default();
        expected.add(7, query);
        expected
    }

    fn reply(query: Query, result: &str) -> Reply {
        let body = format!(r#"{{"jsonrpc": "2.0", "id": 7, "result": {result}}}"#);
        match decode(body.as_bytes(), &expecting(query)).unwrap() {
            Some(Incoming::Reply { id: 7, reply }) => reply,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn answers_are_read_as_what_was_asked() {
        assert_eq!(reply(Query::Goals, "null"), Reply::Goals(None));
        assert_eq!(reply(Query::Goals, r#"{"goals": [], "rendered": "no goals"}"#), Reply::Goals(Some(vec![])));
        assert_eq!(
            reply(Query::Goals, r#"{"goals": ["case left\nx : ℝ\n⊢ 0 ≤ x"], "rendered": ""}"#),
            Reply::Goals(Some(vec!["case left\nx : ℝ\n⊢ 0 ≤ x".into()]))
        );
        assert_eq!(
            reply(
                Query::Term,
                r#"{"goal": "⊢ x ≤ y", "range": {"start": {"line": 6, "character": 25}, "end": {"line": 6, "character": 26}}}"#
            ),
            Reply::Term(Some("⊢ x ≤ y".into()))
        );
        assert_eq!(reply(Query::Term, "null"), Reply::Term(None));
        assert_eq!(
            reply(Query::Hover, r#"{"contents": {"kind": "markdown", "value": "```lean\nx : ℝ\n```"}}"#),
            Reply::Hover(Some("```lean\nx : ℝ\n```".into()))
        );
        assert_eq!(reply(Query::Definition, "[]"), Reply::Definition(vec![]));
        let place = json!([{
            "targetUri": uri::path_to_uri(&std::env::temp_dir().join("Basic.lean")),
            "targetRange": {"start": {"line": 600, "character": 0}, "end": {"line": 610, "character": 0}},
            "targetSelectionRange": {"start": {"line": 607, "character": 6}, "end": {"line": 607, "character": 15}},
        }]);
        let position = Position { line: 607, character: 6 };
        assert_eq!(
            reply(Query::Definition, &place.to_string()),
            Reply::Definition(vec![Place { file: std::env::temp_dir().join("Basic.lean"), position }])
        );
    }

    #[test]
    fn refusals_and_reports_are_read() {
        let read = |text: &str| decode(text.as_bytes(), &expecting(Query::Goals)).unwrap();
        for code in [-32800, -32801] {
            let text = format!(r#"{{"jsonrpc": "2.0", "id": 7, "error": {{"code": {code}, "message": ""}}}}"#);
            assert_eq!(read(&text), Some(Incoming::Dropped { id: 7 }));
        }
        assert_eq!(
            read(r#"{"jsonrpc": "2.0", "id": 7, "error": {"code": -32603, "message": "no such file"}}"#),
            Some(Incoming::Reply { id: 7, reply: Reply::Refused("no such file".into()) })
        );
        assert_eq!(read(r#"{"jsonrpc": "2.0", "id": 0, "result": {"capabilities": {}}}"#), Some(Incoming::Ready));
        assert_eq!(read(r#"{"jsonrpc": "2.0", "id": 99, "result": null}"#), None, "nobody asked");
        assert_eq!(read(r#"{"jsonrpc": "2.0", "method": "workspace/inlayHint/refresh", "id": 4}"#), None);
        assert_eq!(
            read(
                r#"{"jsonrpc": "2.0", "method": "$/lean/fileProgress", "params": {"textDocument": {"uri": "file:///a", "version": 3}, "processing": [{"kind": 1, "range": {"start": {"line": 2, "character": 0}, "end": {"line": 5, "character": 1}}}, {"kind": 1, "range": {"start": {"line": 8, "character": 0}, "end": {"line": 8, "character": 1}}}]}}"#
            ),
            Some(Incoming::Progress { uri: "file:///a".into(), version: 3, lines: vec![2..6, 8..9], stopped: false })
        );
        assert_eq!(
            read(
                r#"{"jsonrpc": "2.0", "method": "$/lean/fileProgress", "params": {"textDocument": {"uri": "file:///a", "version": 3}, "processing": [{"kind": 2, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}}}]}}"#
            ),
            Some(Incoming::Progress { uri: "file:///a".into(), version: 3, lines: vec![], stopped: true })
        );
        let Some(Incoming::Messages { version: 3, messages, .. }) = read(
            r#"{"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": "file:///a", "version": 3, "diagnostics": [{"severity": 2, "message": "declaration uses `sorry`", "range": {"start": {"line": 4, "character": 8}, "end": {"line": 4, "character": 9}}, "fullRange": {"start": {"line": 4, "character": 8}, "end": {"line": 4, "character": 9}}}]}}"#,
        ) else {
            panic!("diagnostics")
        };
        assert_eq!((messages[0].0, messages[0].2.as_str()), (Severity::Warning, "declaration uses `sorry`"));
    }

    #[test]
    fn unread_reports_are_replaced_and_answers_are_not() {
        let woken = Arc::new(Mutex::new(0));
        let count = woken.clone();
        let inbox = Inbox::new(move || *hold(&count) += 1);
        let progress =
            |uri: &str, version| Incoming::Progress { uri: uri.into(), version, lines: vec![], stopped: false };
        let answer = |id| Incoming::Reply { id, reply: Reply::Goals(None) };
        for incoming in [progress("a", 1), answer(1), progress("b", 1), progress("a", 2), answer(2)] {
            inbox.put(incoming);
        }
        assert_eq!(inbox.take(), [answer(1), progress("b", 1), progress("a", 2), answer(2)]);
        assert_eq!(*hold(&woken), 1, "one call is enough until someone looks");
        inbox.put(answer(3));
        assert_eq!(*hold(&woken), 2);
    }
}
