//! What Lean keeps alive for us while its goals can be looked into.
//!
//! A goal with parts comes with references into the memory of the server, one
//! for each part. The server counts how often it handed each of them out, and
//! wants every one of those back, also of answers that nobody looked at. So all
//! references of an answer belong to one [`Lease`] from the moment it is read,
//! and go back when the last thing that shows the answer is gone. The same
//! number twice is two references.
//!
//! A reference is about one text of one opening of a file, and lives in one
//! conversation with the server about that file. [`Handle`] knows all of that.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::server::hold;

/// How the server writes a reference down. It is handed back as it came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// `{"__rpcref": "5"}`
    V1,
    /// `{"p": "5"}`
    Legacy,
}

impl Wire {
    fn key(self) -> &'static str {
        match self {
            Self::V1 => "__rpcref",
            Self::Legacy => "p",
        }
    }

    /// The references in an answer that is not read, as often as they are in it.
    pub fn scan(self, answer: &str) -> Value {
        // In a string there is a backslash before every quotation mark.
        let begins = format!("\"{}\"", self.key());
        let found = answer.match_indices(&begins).filter_map(|(at, _)| {
            let start = answer[..at].trim_end().strip_suffix('{')?.len();
            serde_json::Deserializer::from_str(&answer[start..]).into_iter::<Value>().next()?.ok()
        });
        Value::Array(found.filter(|value| self.is_reference(value)).collect())
    }

    /// Whether a value is a reference.
    fn is_reference(self, value: &Value) -> bool {
        let Value::Object(fields) = value else { return false };
        fields.len() == 1 && matches!(fields.get(self.key()), Some(Value::String(_) | Value::Number(_)))
    }
}

/// One conversation about one file, with what is held in it.
#[derive(Debug)]
pub struct Ledger {
    /// The number the server gave it. It is a string there, too large for others.
    pub session: String,
    pub wire: Wire,
    held: AtomicUsize,
    /// What nobody looks at any more and the server does not know of yet.
    returned: Mutex<Vec<Value>>,
    /// The conversation is over, and with it everything held in it.
    over: AtomicBool,
}

impl Ledger {
    pub fn new(session: String, wire: Wire) -> Arc<Self> {
        let (held, returned, over) = (AtomicUsize::new(0), Mutex::default(), AtomicBool::new(false));
        Arc::new(Self { session, wire, held, returned, over })
    }

    /// How many references are held by something.
    pub fn held(&self) -> usize {
        self.held.load(Ordering::Acquire)
    }

    /// What is to be handed back, each reference as often as it was received.
    pub fn take_returned(&self) -> Vec<Value> {
        std::mem::take(&mut *hold(&self.returned))
    }

    pub fn end(&self) {
        self.over.store(true, Ordering::Release);
        hold(&self.returned).clear();
    }

    pub fn is_over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }
}

/// Which text an answer is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct About {
    /// Counts the times that files were handed to this server.
    pub opening: u64,
    pub version: i64,
}

/// All references of one answer.
#[derive(Debug)]
pub struct Lease {
    ledger: Arc<Ledger>,
    pub about: About,
    references: Vec<Value>,
}

impl Lease {
    /// Take over every reference in an answer, whatever field it is in.
    pub fn of(answer: &Value, ledger: &Arc<Ledger>, about: About) -> Arc<Self> {
        let mut references = Vec::new();
        let mut left = vec![answer];
        while let Some(value) = left.pop() {
            match value {
                _ if ledger.wire.is_reference(value) => references.push(value.clone()),
                Value::Object(fields) => left.extend(fields.values()),
                Value::Array(items) => left.extend(items),
                _ => {}
            }
        }
        ledger.held.fetch_add(references.len(), Ordering::AcqRel);
        Arc::new(Self { ledger: ledger.clone(), about, references })
    }

    /// The reference of a part, if that is what the value is.
    pub fn handle(self: &Arc<Self>, value: &Value) -> Option<Handle> {
        self.ledger.wire.is_reference(value).then(|| Handle { reference: value.clone(), lease: self.clone() })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.ledger.held.fetch_sub(self.references.len(), Ordering::AcqRel);
        if !self.ledger.is_over() {
            hold(&self.ledger.returned).append(&mut self.references);
        }
    }
}

/// A part of something Lean showed, which it can say more about.
#[derive(Clone)]
pub struct Handle {
    reference: Value,
    lease: Arc<Lease>,
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.reference == other.reference && Arc::ptr_eq(&self.lease, &other.lease)
    }
}

impl Eq for Handle {}

/// The reference alone. What else came with it would fill the trace.
impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.reference)
    }
}

impl Handle {
    pub fn about(&self) -> About {
        self.lease.about
    }

    /// Whether it is of this conversation.
    pub fn is_of(&self, ledger: &Arc<Ledger>) -> bool {
        Arc::ptr_eq(&self.lease.ledger, ledger) && !ledger.is_over()
    }

    /// As the server wrote it.
    pub fn reference(&self) -> &Value {
        &self.reference
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_reference_goes_back_as_often_as_it_came() {
        let ledger = Ledger::new("1".into(), Wire::V1);
        let answer = json!({
            "goals": [{ "ctx": { "__rpcref": "4" }, "type": { "tag": [{ "info": { "__rpcref": "5" } }, { "text": "n" }] } }],
            "nobody knows this": [{ "__rpcref": "5" }, null, { "deeper": { "__rpcref": "5" } }],
            "p": "9",
        });
        let lease = Lease::of(&answer, &ledger, About::default());
        assert_eq!(ledger.held(), 4);
        let kept = lease.handle(&json!({ "__rpcref": "5" })).unwrap();
        drop(lease);
        assert_eq!((ledger.held(), ledger.take_returned()), (4, vec![]), "a part of it is still shown");
        drop(kept);
        let mut back: Vec<String> = ledger.take_returned().iter().map(Value::to_string).collect();
        back.sort();
        assert_eq!(back, [r#"{"__rpcref":"4"}"#, r#"{"__rpcref":"5"}"#, r#"{"__rpcref":"5"}"#, r#"{"__rpcref":"5"}"#]);
        assert_eq!((ledger.held(), ledger.take_returned()), (0, vec![]), "and only once");
    }

    #[test]
    fn nothing_is_handed_back_to_a_conversation_that_is_over() {
        let ledger = Ledger::new("1".into(), Wire::Legacy);
        let lease = Lease::of(&json!([{ "p": "1" }, { "p": 2 }, { "p": "3", "q": 0 }]), &ledger, About::default());
        assert_eq!(ledger.held(), 2);
        ledger.end();
        drop(lease);
        assert_eq!((ledger.held(), ledger.take_returned()), (0, vec![]));
    }
}
