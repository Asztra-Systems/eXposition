//! How Lean's language server is started, and the reading of what it writes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};

use serde::Deserialize;
use serde::de::{DeserializeOwned, Error as _};
use serde_json::Value;
use serde_json::value::RawValue;

use super::edits::Action;
use super::outline;
use super::positions::Span;
use super::project::Project;
use super::rich::{self, Details};
use super::rpc::{About, Lease, Ledger, Wire};
use super::session::{Completion, INITIALIZE, Incoming, Place, Query, Refusal, Reply, Severity};
use super::tokens::Legend;
use super::{names, uri};
use crate::rehearsal::trace;
use crate::server::{Said, Server, hold};

/// How an answer is to be read, and whose the references in it are.
#[derive(Clone)]
pub struct Expecting {
    pub query: Query,
    /// Where the question went by way of a conversation about one file.
    pub ledger: Option<(Arc<Ledger>, About)>,
}

/// What was asked under each number. What holds something for us stays here
/// until its answer comes, also when nobody waits for it any more.
#[derive(Clone, Default)]
pub struct Expected(Arc<Mutex<HashMap<i64, Expecting>>>);

impl Expected {
    pub fn add(&self, id: i64, expecting: Expecting) {
        hold(&self.0).insert(id, expecting);
    }

    pub fn take(&self, id: i64) -> Option<Expecting> {
        hold(&self.0).remove(&id)
    }

    /// Stop waiting for an answer that would hold nothing.
    pub fn forget(&self, id: i64) {
        let mut waiting = hold(&self.0);
        if waiting.get(&id).is_some_and(|expecting| expecting.ledger.is_none()) {
            waiting.remove(&id);
        }
    }

    /// A conversation is over. What it still says holds nothing.
    pub fn end(&self, ledger: &Arc<Ledger>) {
        hold(&self.0).retain(|_, expecting| expecting.ledger.as_ref().is_none_or(|(own, _)| !Arc::ptr_eq(own, ledger)));
    }

    pub fn count(&self) -> usize {
        hold(&self.0).len()
    }
}

/// What this server can do, as far as anything here depends on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// How it writes references, if its goals can be looked into.
    pub rpc: Option<Wire>,
    pub legend: Option<Legend>,
    pub has_actions: bool,
    pub has_symbols: bool,
    pub has_search: bool,
    pub has_references: bool,
    /// Whether it says more about a completion on request.
    pub describes_completions: bool,
}

impl Capabilities {
    fn of(answer: &Value) -> Self {
        let found = answer.get("capabilities").unwrap_or(&Value::Null);
        // A provider is `true` or an object with its options.
        let has = |name: &str| found.get(name).is_some_and(|provider| provider.is_object() || *provider == true);
        let rpc = found.pointer("/experimental/rpcProvider").filter(|provider| !provider.is_null());
        let wire = |provider: &Value| match provider.get("rpcWireFormat").and_then(Value::as_str) {
            Some("v1") => Some(Wire::V1),
            // One that names a later format was asked for ours and has another.
            Some("v0") | None => Some(Wire::Legacy),
            Some(_) => None,
        };
        Self {
            rpc: rpc.and_then(wire),
            legend: Legend::of(found),
            has_actions: has("codeActionProvider"),
            has_symbols: has("documentSymbolProvider"),
            has_search: has("workspaceSymbolProvider"),
            has_references: has("referencesProvider"),
            describes_completions: found.pointer("/completionProvider/resolveProvider") == Some(&Value::Bool(true)),
        }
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

/// Read one message. `None` for those that matter to nobody here, and for
/// reports that make no sense: one of them is no reason to do without Lean.
fn decode(body: &[u8], expected: &Expected) -> serde_json::Result<Option<Incoming>> {
    let envelope: Envelope = serde_json::from_slice(body)?;
    let params = envelope.params.map_or("null", RawValue::get);
    match (envelope.method.as_deref(), envelope.id.and_then(|id| id.as_i64())) {
        (Some("$/lean/fileProgress"), _) => Ok(understood("progress", progress(params))),
        (Some("textDocument/publishDiagnostics"), _) => Ok(understood("messages", messages(params))),
        (Some("workspace/semanticTokens/refresh"), _) => Ok(Some(Incoming::Refresh)),
        (Some(_), _) | (None, None) => Ok(None),
        (None, Some(INITIALIZE)) => Ok(Some(match (envelope.error, envelope.result) {
            (Some(refusal), _) => Incoming::Ended(format!("Lean refused to start: {}", refusal.message)),
            (None, result) => {
                let answer = result.and_then(|result| serde_json::from_str(result.get()).ok()).unwrap_or_default();
                Incoming::Ready(Box::new(Capabilities::of(&answer)))
            }
        })),
        (None, Some(id)) => {
            let Some(expecting) = expected.take(id) else { return Ok(None) };
            let result = envelope.result.map_or("null", RawValue::get);
            Ok(Some(match envelope.error {
                Some(Refusal { code: -32800 | -32801, .. }) => Incoming::Dropped { id },
                Some(refusal) => Incoming::Reply { id, reply: Reply::Refused(refusal) },
                None => {
                    let reply = answer(expecting, result);
                    let unread = || Refusal { code: Refusal::UNREAD, message: "Its answer could not be read.".into() };
                    Incoming::Reply { id, reply: reply.unwrap_or_else(|_| Reply::Refused(unread())) }
                }
            }))
        }
    }
}

fn understood(what: &str, read: serde_json::Result<Incoming>) -> Option<Incoming> {
    read.inspect_err(|error| trace("lean unread", &format!("{what}: {error}"))).ok()
}

/// Those of a list that can be read.
fn those<T: DeserializeOwned>(items: Vec<Value>) -> impl Iterator<Item = T> {
    items.into_iter().filter_map(|item| serde_json::from_value(item).ok())
}

fn progress(params: &str) -> serde_json::Result<Incoming> {
    let Progress { text_document, processing } = serde_json::from_str(params)?;
    let (stopped, checked): (Vec<Processing>, Vec<_>) =
        those(processing).partition(|part: &Processing| part.kind == Some(2));
    let lines = checked.iter().map(|part| part.range.start.line..part.range.end.line.saturating_add(1)).collect();
    let (uri, version) = (text_document.uri, text_document.version);
    Ok(Incoming::Progress { uri, version, lines, stopped: !stopped.is_empty() })
}

fn messages(params: &str) -> serde_json::Result<Incoming> {
    let Published { uri, version, diagnostics } = serde_json::from_str(params)?;
    let read = |found: Diagnostic| {
        let severity = match found.severity {
            Some(2) => Severity::Warning,
            Some(3 | 4) => Severity::Note,
            _ => Severity::Error,
        };
        (severity, found.range, found.message.trim().to_owned())
    };
    Ok(Incoming::Messages { uri, version, messages: those(diagnostics).map(read).collect() })
}

/// More levels than this are in no goal that Lean would show.
const DEEPEST: usize = 4000;
/// A level of an answer takes a few hundred bytes to read. This is only put
/// aside, and not used before it is needed.
const STACK: usize = 32 << 20;

/// Read an answer whose expressions are trees, however far they branch out.
fn tree(answer: &str) -> serde_json::Result<Value> {
    let (mut depth, mut deepest, mut is_text, mut is_escaped) = (0_usize, 0, false, false);
    for byte in answer.bytes() {
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' if is_text => is_escaped = true,
            b'"' => is_text = !is_text,
            b'[' | b'{' if !is_text => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' if !is_text => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    if deepest > DEEPEST {
        return Err(serde_json::Error::custom("too many levels"));
    }
    let mut reader = serde_json::Deserializer::from_str(answer);
    reader.disable_recursion_limit();
    Value::deserialize(&mut reader)
}

fn answer(expecting: Expecting, result: &str) -> serde_json::Result<Reply> {
    let Expecting { query, ledger } = expecting;
    if let Some((ledger, about)) = ledger {
        let answer = tree(result).inspect_err(|_| {
            // What the server holds for it goes back.
            drop(Lease::of(&ledger.wire.scan(result), &ledger, about));
        })?;
        // This comes before anything is left out.
        let lease = Lease::of(&answer, &ledger, about);
        return Ok(match query {
            Query::Parts => Reply::Parts(rich::goals(&answer, &lease)),
            Query::TermParts => Reply::TermParts(rich::term_goal(&answer, &lease).map(Box::new)),
            Query::Inspect(_) => Reply::Details(Box::new(Details::of(&answer, &lease))),
            _ => Reply::Definition(places(result)?),
        });
    }
    let value = || serde_json::from_str::<Value>(result);
    Ok(match query {
        Query::Settled => Reply::Settled,
        Query::Goals => Reply::Goals(serde_json::from_str::<Option<Goals>>(result)?.map(|found| found.goals)),
        Query::Term => Reply::Term(serde_json::from_str::<Option<TermGoal>>(result)?.map(|found| found.goal)),
        Query::Hover => Reply::Hover(serde_json::from_str::<Option<Hover>>(result)?.map(|found| found.contents.value)),
        Query::Definition => Reply::Definition(places(result)?),
        Query::Completions { typed } => {
            let items = serde_json::from_str::<Option<Suggestions>>(result)?.map(|list| list.items).unwrap_or_default();
            let read = |raw: &RawValue| {
                let item: Suggestion = serde_json::from_str(raw.get()).ok()?;
                let label = item.label.into_owned();
                let is_deprecated = item.tags.is_some_and(|tags| tags.contains(&1));
                Some(Completion {
                    label,
                    kind: item.kind.unwrap_or(0),
                    deprecated: is_deprecated,
                    item: raw.get().into(),
                })
            };
            Reply::Completions(names::rank(items.into_iter().filter_map(read).collect(), &typed))
        }
        Query::Describe { .. } => {
            let item = value()?;
            let text = |value: &Value| value.as_str().or_else(|| value.get("value")?.as_str()).map(str::to_owned);
            Reply::Described {
                kind: item.get("detail").and_then(text),
                words: item.get("documentation").and_then(text).filter(|words| !words.trim().is_empty()),
            }
        }
        Query::Symbols => Reply::Symbols(outline::symbols(&value()?)),
        Query::Find(_) => Reply::Found(outline::found(&value()?)),
        Query::Uses => Reply::Uses(outline::locations(&value()?)),
        Query::Actions(_) => {
            let actions = value()?;
            let actions = actions.as_array().map(Vec::as_slice).unwrap_or_default();
            Reply::Actions(actions.iter().filter_map(Action::of).collect())
        }
        Query::Tokens => Reply::Tokens(value()?),
        Query::Connect => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Connected {
                session_id: Value,
            }
            let Connected { session_id } = serde_json::from_str(result)?;
            Reply::Connected(session_id.as_str().map_or_else(|| session_id.to_string(), str::to_owned))
        }
        Query::Parts | Query::TermParts | Query::Inspect(_) | Query::Jump(_) => {
            return Err(serde_json::Error::custom("this goes by way of a conversation"));
        }
    })
}

fn places(result: &str) -> serde_json::Result<Vec<Place>> {
    let links = serde_json::from_str::<Option<Vec<Value>>>(result)?.unwrap_or_default();
    let place = |link: LocationLink| {
        Some(Place { file: uri::uri_to_path(&link.target_uri)?, position: link.target_selection_range.start })
    };
    Ok(those(links).filter_map(place).collect())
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
#[serde(rename_all = "camelCase")]
struct Progress {
    text_document: Versioned,
    processing: Vec<Value>,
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
    diagnostics: Vec<Value>,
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
    items: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct Suggestion<'a> {
    #[serde(borrow)]
    label: Cow<'a, str>,
    kind: Option<u8>,
    tags: Option<Vec<u8>>,
}

/// Start the project's server, with a channel for what is written to it.
pub fn start(project: &Project, expected: Expected, inbox: Inbox) -> io::Result<(Server, mpsc::Sender<Vec<u8>>)> {
    let mut command = Command::new(&project.lake);
    command.arg("serve").current_dir(&project.root);
    Server::start(command, inbox, STACK, move |body| decode(body, &expected))
}

#[cfg(test)]
pub(super) mod testing {
    use super::*;

    /// Read a message as the thread at the pipe does.
    pub fn read(message: &Value, expected: &Expected) -> Option<Incoming> {
        decode(message.to_string().as_bytes(), expected).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::positions::Position;
    use super::*;

    fn expecting(query: Query) -> Expected {
        let expected = Expected::default();
        expected.add(7, Expecting { query, ledger: None });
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
            Some(Incoming::Reply {
                id: 7,
                reply: Reply::Refused(Refusal { code: -32603, message: "no such file".into() })
            })
        );
        assert_eq!(
            read(r#"{"jsonrpc": "2.0", "id": 0, "result": {"capabilities": {}}}"#),
            Some(Incoming::Ready(Box::default()))
        );
        assert_eq!(
            read(r#"{"jsonrpc": "2.0", "id": 0, "error": {"code": -32002, "message": "no toolchain"}}"#),
            Some(Incoming::Ended("Lean refused to start: no toolchain".into()))
        );
        assert_eq!(
            read(r#"{"jsonrpc": "2.0", "method": "workspace/semanticTokens/refresh", "id": 5, "params": null}"#),
            Some(Incoming::Refresh)
        );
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

    /// A later Lean says more than this one, and may leave out what is not needed.
    #[test]
    fn what_is_new_or_missing_spoils_nothing_else() {
        let read = |text: &str| decode(text.as_bytes(), &expecting(Query::Goals)).unwrap();
        let messages = r#"{"method": "textDocument/publishDiagnostics", "params": {"uri": "file:///a", "version": 3, "isIncremental": false,
            "diagnostics": [{"message": "no place"}, {"severity": null, "code": {"value": "x"}, "tags": null, "message": "m",
            "range": {"start": {"line": 4, "character": 8}, "end": {"line": 4, "character": 9}}}]}}"#;
        assert!(matches!(read(messages), Some(Incoming::Messages { messages, .. }) if messages.len() == 1));
        for unread in [
            r#"{"method": "textDocument/publishDiagnostics", "params": {"uri": "file:///a", "version": null, "diagnostics": []}}"#,
            r#"{"method": "$/lean/fileProgress", "params": {"textDocument": 3}}"#,
            r#"{"method": "$/lean/fileProgress"}"#,
        ] {
            assert_eq!(read(unread), None, "{unread}");
        }
        assert!(matches!(
            read(r#"{"id": 7, "result": {"goals": 3}}"#),
            Some(Incoming::Reply { id: 7, reply: Reply::Refused(_) })
        ));
        let items = r#"{"items": [{"label": "a", "kind": null, "tags": null, "data": ["x", 1]}, {"kind": 3}], "isIncomplete": true}"#;
        let Reply::Completions(found) = reply(Query::Completions { typed: String::new() }, items) else { panic!() };
        assert_eq!(
            (found.len(), &*found[0].item),
            (1, r#"{"label": "a", "kind": null, "tags": null, "data": ["x", 1]}"#)
        );
    }

    #[test]
    fn the_capabilities_say_what_can_be_asked() {
        let of = |found: Value| Capabilities::of(&json!({ "capabilities": found }));
        let provider = |format: Value| json!({ "experimental": { "rpcProvider": { "rpcWireFormat": format } } });
        assert_eq!(of(provider(json!("v1"))).rpc, Some(Wire::V1));
        assert_eq!(of(provider(Value::Null)).rpc, Some(Wire::Legacy));
        assert_eq!(of(provider(json!("v2"))).rpc, None);
        assert_eq!(of(json!({ "experimental": null })), Capabilities::default());
        let found = of(json!({ "codeActionProvider": { "resolveProvider": true }, "documentSymbolProvider": true,
            "referencesProvider": false, "completionProvider": { "resolveProvider": true } }));
        assert!(found.has_actions && found.has_symbols && !found.has_references && found.describes_completions);
    }

    /// The parser of the library stops at 128 levels, which a sum of thirty terms has.
    #[test]
    fn an_expression_with_many_levels_is_read() {
        let deep = |levels: usize| {
            let start = r#"{"tag":[{"info":{"__rpcref":"1"}},"#.repeat(levels);
            format!(r#"{{"goals":[{{"hyps":[],"type":{start}{{"text":"x"}}{}}}]}}"#, "]}".repeat(levels))
        };
        let ledger = Ledger::new("1".into(), Wire::V1);
        let ask = |levels: usize| {
            let expecting = Expecting { query: Query::Parts, ledger: Some((ledger.clone(), About::default())) };
            let text = deep(levels);
            // As the thread that reads has it.
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn(move || answer(expecting, &text))
                .unwrap()
                .join()
                .unwrap()
        };
        let Ok(Reply::Parts(Some(goals))) = ask(1900) else { panic!("goals") };
        assert_eq!((goals[0].target.parts.len(), ledger.held()), (1900, 1900));
        drop(goals);
        assert_eq!((ledger.held(), ledger.take_returned().len()), (0, 1900));
        // One that is not read is not kept either, wherever it says something like it.
        assert!(ask(DEEPEST).is_err());
        assert_eq!((ledger.held(), ledger.take_returned().len()), (0, DEEPEST));
        let answer =
            r#"{"a": {"__rpcref" : "4"}, "b": "{\"__rpcref\":\"5\"}", "c": {"__rpcref":"6","d":1}, "e": "__rpcref"}"#;
        assert_eq!(Wire::V1.scan(answer), json!([{ "__rpcref": "4" }]));
        assert_eq!(Wire::Legacy.scan(r#"[{"p":"4"},{"p":"4"},{"p":[]}]"#), json!([{ "p": "4" }, { "p": "4" }]));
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
