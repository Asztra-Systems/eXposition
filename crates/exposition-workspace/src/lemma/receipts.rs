//! What became of everything that Lemma was let do in a project, what each of its
//! questions was about, and the names by which it knows projects and documents.
//!
//! A receipt is written as begun before anything changes, with what it takes to find
//! out later whether it happened and to take it back. It gets its end together with
//! the change. Whoever asks again gets the same answer from it, and nothing is ever
//! done twice. The names say nothing about where something is on this computer.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Provider;
use super::papers::Given;
use crate::changes::AppliedChange;
use crate::files::ContentHash;
use crate::rehearsal::trace;
use crate::state::{PaperId, State, StateError};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS receipts (
        number INTEGER PRIMARY KEY,
        engine TEXT NOT NULL,
        operation TEXT NOT NULL,
        run TEXT NOT NULL,
        standing TEXT NOT NULL,
        body TEXT NOT NULL,
        UNIQUE (engine, operation)
    );
    CREATE INDEX IF NOT EXISTS receipts_of_a_run ON receipts (engine, run);
    CREATE TABLE IF NOT EXISTS engine_turns (
        number INTEGER PRIMARY KEY,
        command TEXT NOT NULL UNIQUE,
        engine TEXT NOT NULL,
        run TEXT,
        conversation TEXT,
        project TEXT,
        body TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS engine_turns_by_run ON engine_turns (engine, run);
    CREATE TABLE IF NOT EXISTS engine_selections (name TEXT PRIMARY KEY, project TEXT NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS engine_projects (name TEXT PRIMARY KEY, key TEXT NOT NULL UNIQUE, root TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS engine_documents (
        name TEXT PRIMARY KEY,
        project TEXT NOT NULL,
        path TEXT NOT NULL,
        written TEXT NOT NULL,
        gone INTEGER NOT NULL DEFAULT 0
    );
    CREATE UNIQUE INDEX IF NOT EXISTS engine_documents_by_path ON engine_documents (project, path) WHERE gone = 0;
";

/// The Lemma whose names for operations these are. Two of them may use the same.
pub fn namespace(provider: Provider) -> String {
    format!("{}/{}", super::PROFILE, provider.word())
}

/// How a request ended, as Lemma hears it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Code>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Refused,
    /// Not even this side knows whether it has happened.
    Unknown,
}

/// Why something was refused, in the words of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Conflict,
    NoMatch,
    Ambiguous,
    NotFound,
    NotAllowed,
    Manual,
    Outdated,
    Unavailable,
    Unsupported,
    TooLarge,
    Invalid,
    Cancelled,
}

impl Answer {
    pub fn completed(result: Value) -> Self {
        Self { outcome: Outcome::Completed, code: None, result: Some(result) }
    }

    pub fn refused(code: Code) -> Self {
        Self { outcome: Outcome::Refused, code: Some(code), result: None }
    }

    pub fn unknown() -> Self {
        Self { outcome: Outcome::Unknown, code: None, result: None }
    }

    /// The command that gives this answer.
    pub fn command(&self, id: &str, run: &str, operation: &str) -> String {
        let mut command = json!({ "v": 1, "op": "result", "id": id, "run": run, "operation": operation });
        let fields = serde_json::to_value(self).expect("plain values");
        for (name, value) in fields.as_object().into_iter().flatten() {
            command[name] = value.clone();
        }
        command.to_string()
    }
}

/// How a receipt stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    Begun,
    Completed,
    Refused,
    /// Nobody can find out by looking. The researcher may decide it.
    Unknown,
}

/// What a request changes, with what it takes to see whether it did and to undo it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Edit(EditedFile),
    Create {
        path: PathBuf,
        hash: ContentHash,
    },
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    /// `kept` is a copy of it.
    Delete {
        path: PathBuf,
        hash: ContentHash,
        kept: PathBuf,
    },
    /// A picture of a program, and the text that shows it. Both are there or neither.
    Figure {
        picture: PathBuf,
        hash: ContentHash,
        text: EditedFile,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditedFile {
    pub path: PathBuf,
    /// The file before, and after it was written. Without the second one nothing was
    /// about to be written yet.
    pub before: ContentHash,
    pub after: Option<ContentHash>,
    /// Where each change is in the text that was written.
    pub changes: Vec<AppliedChange>,
}

impl Effect {
    /// The text that it changes, if it does.
    pub fn text(&self) -> Option<&EditedFile> {
        match self {
            Self::Edit(text) | Self::Figure { text, .. } => Some(text),
            _ => None,
        }
    }

    fn text_mut(&mut self) -> Option<&mut EditedFile> {
        match self {
            Self::Edit(text) | Self::Figure { text, .. } => Some(text),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub engine: String,
    pub operation: String,
    pub run: String,
    pub tool: String,
    pub project: String,
    /// The hash of what was asked for.
    pub arguments: String,
    pub document: Option<String>,
    /// The revision that it was planned for.
    pub revision: Option<String>,
    pub approval: Option<String>,
    /// What belongs together for whoever takes it back.
    pub group: Group,
    pub standing: Standing,
    pub effect: Option<Effect>,
    /// What it will be answered with once it has happened, and then what it was.
    pub answer: Option<Answer>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Group {
    #[serde(default)]
    pub amendments: u64,
    #[serde(default)]
    pub request: u64,
}

impl Receipt {
    /// What can be said about it now.
    pub fn said(&self) -> Answer {
        match self.standing {
            Standing::Completed | Standing::Refused => self.answer.clone().unwrap_or_else(Answer::unknown),
            Standing::Begun | Standing::Unknown => Answer::unknown(),
        }
    }
}

/// The hash by which the same request is known again, however its fields are ordered.
pub fn arguments_hash(tool: &str, project: &str, arguments: &Value) -> String {
    fn write(value: &Value, to: &mut String) {
        match value {
            Value::Object(fields) => {
                let mut names: Vec<&String> = fields.keys().collect();
                names.sort();
                to.push('{');
                for name in names {
                    to.push_str(&Value::from(name.as_str()).to_string());
                    to.push(':');
                    write(&fields[name], to);
                    to.push(',');
                }
                to.push('}');
            }
            Value::Array(values) => {
                to.push('[');
                for value in values {
                    write(value, to);
                    to.push(',');
                }
                to.push(']');
            }
            plain => to.push_str(&plain.to_string()),
        }
    }
    let mut text = String::new();
    write(&json!([tool, project, arguments]), &mut text);
    ContentHash::of(text.as_bytes()).to_string()
}

/// What a question is about, as it was when it was sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// The name of the command that asks it.
    pub command: String,
    pub engine: String,
    pub run: Option<String>,
    pub conversation: Option<String>,
    /// The project as Lemma knows it, and its folder.
    pub project: Option<String>,
    pub root: Option<PathBuf>,
    /// The main document, by its path in the project.
    pub main: Option<String>,
    pub selection: Option<String>,
    pub expects: Vec<Expected>,
    /// What the researcher saw quoted with the question.
    pub quote: Option<Quote>,
    /// The question as the researcher wrote it. What Lemma got may say more, and
    /// this tells how it is shown.
    pub asked: String,
    /// What was put before it, for whoever wants to look.
    #[serde(default)]
    pub context: Option<String>,
    /// Whether it may be searched for, so nothing of a project belongs to it.
    #[serde(default)]
    pub is_public: bool,
    /// What was attached to it.
    #[serde(default)]
    pub given: Vec<Given>,
    /// Milliseconds since 1970.
    pub sent: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub document: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    /// The name of the file, and where in it.
    pub place: String,
    pub text: String,
}

/// What was selected, which is given out again under its name for as long as somebody
/// asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub name: String,
    pub project: String,
    pub document: String,
    pub kind: String,
    pub revision: String,
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub total: usize,
    pub text: String,
}

impl State {
    // Receipts

    /// Take a request on. If it is known already, this is its receipt, and nothing is
    /// to be done.
    pub fn begin_receipt(&self, receipt: &Receipt) -> Result<Option<Receipt>, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        if let Some(known) = find(&transaction, &receipt.engine, &receipt.operation)? {
            return Ok(Some(known));
        }
        put(&transaction, receipt)?;
        transaction.commit()?;
        trace("receipt", &format!("{} begun", receipt.operation));
        Ok(None)
    }

    pub fn receipt(&self, engine: &str, operation: &str) -> Result<Option<Receipt>, StateError> {
        find(&self.db(), engine, operation)
    }

    /// Change a receipt that has no end yet, and say what it is then.
    pub fn change_receipt(
        &self,
        engine: &str,
        operation: &str,
        change: impl FnOnce(&mut Receipt),
    ) -> Result<Option<Receipt>, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let Some(mut receipt) = find(&transaction, engine, operation)? else { return Ok(None) };
        if matches!(receipt.standing, Standing::Begun | Standing::Unknown) {
            change(&mut receipt);
            put(&transaction, &receipt)?;
            transaction.commit()?;
            trace("receipt", &format!("{operation} {:?}", receipt.standing));
        }
        Ok(Some(receipt))
    }

    /// Note what is about to be written, right before it is.
    pub fn announce_text(
        &self,
        engine: &str,
        operation: &str,
        (before, after): (ContentHash, ContentHash),
        changes: Vec<AppliedChange>,
    ) -> Result<(), StateError> {
        self.change_receipt(engine, operation, |receipt| {
            if let Some(text) = receipt.effect.as_mut().and_then(Effect::text_mut) {
                (text.before, text.after, text.changes) = (before, Some(after), changes);
            }
        })?;
        Ok(())
    }

    /// It has happened.
    pub fn complete_receipt(&self, engine: &str, operation: &str) -> Result<Option<Receipt>, StateError> {
        self.change_receipt(engine, operation, |receipt| receipt.standing = Standing::Completed)
    }

    /// It has not happened, and will not.
    pub fn refuse_receipt(&self, engine: &str, operation: &str, answer: Answer) -> Result<Option<Receipt>, StateError> {
        self.change_receipt(engine, operation, |receipt| {
            (receipt.standing, receipt.answer, receipt.effect) = (Standing::Refused, Some(answer), None);
        })
    }

    /// Answer a `reconcile` or a `withdraw`. Neither ever makes a change. What was
    /// never heard of is over from then on, if this side knows that it has kept
    /// everything of that run.
    pub fn look_up(
        &self,
        engine: &str,
        run: &str,
        operation: &str,
        arguments: Option<&str>,
    ) -> Result<Answer, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        if let Some(known) = find(&transaction, engine, operation)? {
            let differs =
                arguments.is_some_and(|arguments| !known.arguments.is_empty() && known.arguments != arguments);
            return Ok(if differs || known.run != run { Answer::refused(Code::Invalid) } else { known.said() });
        }
        let is_ours: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM engine_turns WHERE engine = ?1 AND run = ?2)",
            [engine, run],
            |row| row.get(0),
        )?;
        if !is_ours {
            return Ok(Answer::unknown());
        }
        let answer = Answer::refused(Code::Cancelled);
        put(
            &transaction,
            &Receipt {
                engine: engine.into(),
                operation: operation.into(),
                run: run.into(),
                tool: String::new(),
                project: String::new(),
                arguments: arguments.unwrap_or_default().into(),
                document: None,
                revision: None,
                approval: None,
                group: Group::default(),
                standing: Standing::Refused,
                effect: None,
                answer: Some(answer.clone()),
            },
        )?;
        transaction.commit()?;
        trace("receipt", &format!("{operation} cancelled before it came"));
        Ok(answer)
    }

    /// What was changed for a run, in order.
    pub fn receipts_of(&self, engine: &str, run: &str) -> Result<Vec<Receipt>, StateError> {
        read_all(&self.db(), "SELECT body FROM receipts WHERE engine = ?1 AND run = ?2 ORDER BY number", &[engine, run])
    }

    /// Find out what became of a change that was begun and has no end, if `is_free` says
    /// that nobody has its files. The caller knows that nobody is making this one now.
    /// What can be told from the files is settled, and nothing is changed.
    pub fn settle_receipt(
        &self,
        engine: &str,
        operation: &str,
        is_free: impl Fn(&Effect) -> bool,
    ) -> Result<(), StateError> {
        let Some(receipt) = self.receipt(engine, operation)?.filter(|one| one.standing == Standing::Begun) else {
            return Ok(());
        };
        let Some(effect) = receipt.effect.as_ref().filter(|effect| is_free(effect)) else { return Ok(()) };
        let found = has_happened(effect);
        self.change_receipt(engine, operation, |receipt| match found {
            Some(true) => receipt.standing = Standing::Completed,
            Some(false) => {
                receipt.standing = Standing::Refused;
                receipt.answer = Some(Answer::refused(Code::Unavailable));
            }
            None => receipt.standing = Standing::Unknown,
        })?;
        Ok(())
    }

    // Questions

    /// A question that was refused was never asked.
    pub fn drop_turn(&self, command: &str) -> Result<(), StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        transaction.execute(
            "DELETE FROM engine_selections WHERE name =
             (SELECT json_extract(body, '$.selection') FROM engine_turns WHERE command = ?1 AND run IS NULL)",
            [command],
        )?;
        transaction.execute("DELETE FROM engine_turns WHERE command = ?1 AND run IS NULL", [command])?;
        transaction.commit()?;
        Ok(())
    }

    pub fn add_turn(&self, turn: &Turn) -> Result<(), StateError> {
        self.db().execute(
            "INSERT OR REPLACE INTO engine_turns (command, engine, run, conversation, project, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![turn.command, turn.engine, turn.run, turn.conversation, turn.project, serde_json::to_string(turn)?],
        )?;
        Ok(())
    }

    /// Lemma has given a question its names.
    pub fn name_turn(&self, command: &str, run: &str, conversation: &str) -> Result<Option<Turn>, StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let body: Option<String> = transaction
            .query_row("SELECT body FROM engine_turns WHERE command = ?1", [command], |row| row.get(0))
            .optional()?;
        let Some(body) = body else { return Ok(None) };
        let mut turn: Turn = serde_json::from_str(&body)?;
        (turn.run, turn.conversation) = (Some(run.into()), Some(conversation.into()));
        transaction.execute(
            "UPDATE engine_turns SET run = ?2, conversation = ?3, body = ?4 WHERE command = ?1",
            params![command, run, conversation, serde_json::to_string(&turn)?],
        )?;
        transaction.commit()?;
        Ok(Some(turn))
    }

    pub fn turn(&self, engine: &str, run: &str) -> Result<Option<Turn>, StateError> {
        let query = "SELECT body FROM engine_turns WHERE engine = ?1 AND run = ?2 ORDER BY number DESC LIMIT 1";
        Ok(read_all(&self.db(), query, &[engine, run])?.pop())
    }

    /// The last question about a project, or about none, that Lemma has confirmed.
    pub fn last_turn(&self, engine: &str, project: Option<&str>) -> Result<Option<Turn>, StateError> {
        // A conversation that had a project goes on only there.
        let query = "SELECT body FROM engine_turns AS this
                     WHERE engine = ?1 AND project IS ?2 AND conversation IS NOT NULL AND (?2 IS NOT NULL OR NOT EXISTS
                         (SELECT 1 FROM engine_turns AS other WHERE other.engine = this.engine
                          AND other.conversation = this.conversation AND other.project IS NOT NULL))
                     ORDER BY number DESC LIMIT 1";
        let db = self.db();
        let body: Option<String> = db.query_row(query, params![engine, project], |row| row.get(0)).optional()?;
        Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
    }

    /// The projects that a conversation has had a question about.
    pub fn projects_of(&self, engine: &str, conversation: &str) -> Result<Vec<String>, StateError> {
        let db = self.db();
        let mut query = db.prepare_cached(
            "SELECT DISTINCT project FROM engine_turns WHERE engine = ?1 AND conversation = ?2 AND project IS NOT NULL",
        )?;
        let found = query.query_map([engine, conversation], |row| row.get(0))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// What the last question of a conversation was given to read.
    pub fn given_in(&self, engine: &str, conversation: &str) -> Result<Vec<Given>, StateError> {
        let query =
            "SELECT body FROM engine_turns WHERE engine = ?1 AND conversation = ?2 ORDER BY number DESC LIMIT 1";
        let turns: Vec<Turn> = read_all(&self.db(), query, &[engine, conversation])?;
        Ok(turns.into_iter().flat_map(|turn| turn.given).collect())
    }

    /// What any question was given.
    pub fn all_given(&self) -> Result<Vec<Given>, StateError> {
        let query = "SELECT body FROM engine_turns WHERE body LIKE '%\"given\":[{%'";
        let turns: Vec<Turn> = read_all(&self.db(), query, &[])?;
        Ok(turns.into_iter().flat_map(|turn| turn.given).collect())
    }

    /// What a question without a project is about, for Lemma: nothing but what was attached.
    /// There is no such folder, so nothing else is ever found in it.
    pub fn apart(&self) -> Result<(String, PathBuf), StateError> {
        let root = self.folder().join("no project");
        Ok((self.project_name(&root)?, root))
    }

    /// A conversation was deleted. What its questions said goes as well. Which run was
    /// about which project stays, for what was changed there.
    pub fn forget_words(&self, engine: &str, conversation: &str) -> Result<(), StateError> {
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let bodies: Vec<String> = {
            let mut query =
                transaction.prepare("SELECT body FROM engine_turns WHERE engine = ?1 AND conversation = ?2")?;
            let found = query.query_map([engine, conversation], |row| row.get(0))?;
            found.collect::<Result<_, _>>()?
        };
        for body in bodies {
            let mut turn: Turn = serde_json::from_str(&body)?;
            if let Some(selection) = turn.selection.take() {
                transaction.execute("DELETE FROM engine_selections WHERE name = ?1", [selection])?;
            }
            (turn.conversation, turn.quote, turn.context, turn.asked) = (None, None, None, String::new());
            turn.given = Vec::new();
            transaction.execute(
                "UPDATE engine_turns SET conversation = NULL, body = ?2 WHERE command = ?1",
                params![turn.command, serde_json::to_string(&turn)?],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Whether a conversation was begun to look something up in public.
    pub fn is_public(&self, engine: &str, conversation: &str) -> bool {
        let query =
            "SELECT body FROM engine_turns WHERE engine = ?1 AND conversation = ?2 ORDER BY number DESC LIMIT 1";
        let body = self.db().query_row(query, params![engine, conversation], |row| row.get::<_, String>(0));
        let turn: Option<Turn> = body.ok().and_then(|body| serde_json::from_str(&body).ok());
        turn.is_some_and(|turn| turn.is_public)
    }

    pub fn keep_selection(&self, selection: &Selection) -> Result<(), StateError> {
        self.db().execute(
            "INSERT OR REPLACE INTO engine_selections (name, project, body) VALUES (?1, ?2, ?3)",
            params![selection.name, selection.project, serde_json::to_string(selection)?],
        )?;
        Ok(())
    }

    pub fn selection(&self, project: &str, name: &str) -> Result<Option<Selection>, StateError> {
        let query = "SELECT body FROM engine_selections WHERE project = ?1 AND name = ?2";
        Ok(read_all(&self.db(), query, &[project, name])?.pop())
    }

    // Names

    /// The name of a project, which it keeps.
    pub fn project_name(&self, root: &Path) -> Result<String, StateError> {
        let key = PaperId::of(root).key;
        let db = self.db();
        let known = db.query_row("SELECT name FROM engine_projects WHERE key = ?1", [&key], |row| row.get(0));
        if let Some(known) = known.optional()? {
            return Ok(known);
        }
        let name = fresh("p");
        let root = root.to_string_lossy();
        db.execute("INSERT INTO engine_projects (name, key, root) VALUES (?1, ?2, ?3)", params![name, key, root])?;
        Ok(name)
    }

    /// The whole folder of a project is somewhere else now. One that was there before
    /// is no longer the one that Lemma knows.
    pub fn project_moved(&self, from: &Path, to: &Path) -> Result<(), StateError> {
        let db = self.db();
        let (from, to_key) = (PaperId::of(from).key, PaperId::of(to).key);
        db.execute("UPDATE engine_projects SET key = 'gone ' || name WHERE key = ?1", [&to_key])?;
        db.execute(
            "UPDATE engine_projects SET key = ?2, root = ?3 WHERE key = ?1",
            params![from, to_key, to.to_string_lossy()],
        )?;
        Ok(())
    }

    /// The name of a document, by its path in the project.
    pub fn document_name(&self, project: &str, path: &str) -> Result<String, StateError> {
        let db = self.db();
        let query = "SELECT name FROM engine_documents WHERE project = ?1 AND path = ?2 AND gone = 0";
        let key = folded(path);
        if let Some(known) = db.query_row(query, [project, &key], |row| row.get(0)).optional()? {
            return Ok(known);
        }
        let name = fresh("d");
        db.execute(
            "INSERT INTO engine_documents (name, project, path, written) VALUES (?1, ?2, ?3, ?4)",
            [&name, project, &key, &path.replace('\\', "/")],
        )?;
        Ok(name)
    }

    /// The path of a document that was given out for this project, in the letters that it
    /// has on the disk.
    pub fn document_path(&self, project: &str, name: &str) -> Result<Option<String>, StateError> {
        let query = "SELECT written FROM engine_documents WHERE project = ?1 AND name = ?2 AND gone = 0";
        Ok(self.db().query_row(query, [project, name], |row| row.get(0)).optional()?)
    }

    /// A file or a folder of the project has another path. What is in it keeps its names.
    pub fn document_moved(&self, project: &str, from: &str, to: &str) -> Result<(), StateError> {
        let (from, written) = (folded(from), to.replace('\\', "/"));
        let mut db = self.db();
        let transaction = begin(&mut db)?;
        let documents: Vec<(String, String, String)> = transaction
            .prepare("SELECT name, path, written FROM engine_documents WHERE project = ?1 AND gone = 0")?
            .query_map([project], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let moved: Vec<(String, String)> = documents
            .into_iter()
            .filter_map(|(name, path, before)| {
                let rest = path.strip_prefix(&from)?;
                // Nothing that is folded gets longer, or this is not the same path.
                let rest = before.get(before.len().checked_sub(rest.len())?..)?;
                (rest.is_empty() || rest.starts_with('/')).then(|| (name, format!("{written}{rest}")))
            })
            .collect();
        for (name, written) in moved {
            let path = folded(&written);
            // Something else had that path once.
            transaction.execute(
                "UPDATE engine_documents SET gone = 1 WHERE project = ?1 AND path = ?2 AND gone = 0 AND name <> ?3",
                [project, &path, &name],
            )?;
            transaction.execute(
                "UPDATE engine_documents SET path = ?2, written = ?3 WHERE name = ?1",
                [&name, &path, &written],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// A document is gone. Another one at its path gets another name.
    pub fn document_gone(&self, project: &str, path: &str) -> Result<(), StateError> {
        // With everything below it, if it is a folder.
        let query = "UPDATE engine_documents SET gone = 1 WHERE project = ?1 AND gone = 0
                     AND (path = ?2 OR substr(path, 1, length(?2) + 1) = ?2 || '/')";
        self.db().execute(query, [project, &folded(path)])?;
        Ok(())
    }

    /// The one that was there last is back.
    pub fn document_back(&self, project: &str, name: &str) -> Result<(), StateError> {
        self.db().execute(
            "UPDATE OR IGNORE engine_documents SET gone = 0 WHERE project = ?1 AND name = ?2",
            [project, name],
        )?;
        Ok(())
    }

    /// Where the copy of something goes that Lemma is about to delete.
    pub fn copy_before_deleting(&self, operation: &str, bytes: &[u8]) -> Result<PathBuf, StateError> {
        let folder = self.folder().join("lemma-deleted");
        fs::create_dir_all(&folder)?;
        let copy =
            folder.join(format!("{}-{}", operation.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), fresh("k")));
        fs::write(&copy, bytes)?;
        fs::File::open(&copy).and_then(|file| file.sync_all()).or_else(|_| Ok::<_, StateError>(()))?;
        Ok(copy)
    }
}

/// A name that nobody had before.
pub fn fresh(kind: &str) -> String {
    format!("{kind}-{}", uuid::Uuid::new_v4().simple())
}

/// As paths are compared here.
fn folded(path: &str) -> String {
    let path = path.replace('\\', "/");
    if cfg!(windows) { path.to_lowercase() } else { path }
}

/// Whether a change is in the files. `None` if they do not tell.
fn has_happened(effect: &Effect) -> Option<bool> {
    let hash = |path: &Path| fs::read(path).ok().map(|bytes| ContentHash::of(&bytes));
    let is_written = |text: &EditedFile| match hash(&text.path)? {
        now if Some(now) == text.after => Some(true),
        now if now == text.before => Some(false),
        _ => None,
    };
    match effect {
        Effect::Edit(text) => is_written(text),
        Effect::Create { path, hash: made } => match hash(path) {
            Some(now) => (now == *made).then_some(true),
            None => (!path.exists()).then_some(false),
        },
        Effect::Move { from, to } => match (from.exists(), to.exists()) {
            (false, true) => Some(true),
            (true, false) => Some(false),
            _ => None,
        },
        Effect::Delete { path, hash: was, .. } => match hash(path) {
            Some(now) => (now == *was).then_some(false),
            None => (!path.exists()).then_some(true),
        },
        Effect::Figure { picture, hash: made, text } => match (hash(picture) == Some(*made), is_written(text)) {
            (true, Some(true)) => Some(true),
            (false, Some(false)) => Some(false),
            // The picture came first. Nothing shows it.
            (true, Some(false)) => Some(false),
            _ => None,
        },
    }
}

fn begin(db: &mut Connection) -> Result<Transaction<'_>, StateError> {
    Ok(db.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn find(db: &Connection, engine: &str, operation: &str) -> Result<Option<Receipt>, StateError> {
    let query = "SELECT body FROM receipts WHERE engine = ?1 AND operation = ?2";
    Ok(read_all(db, query, &[engine, operation])?.pop())
}

fn put(db: &Connection, receipt: &Receipt) -> Result<(), StateError> {
    db.execute(
        "INSERT INTO receipts (engine, operation, run, standing, body) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (engine, operation) DO UPDATE SET standing = excluded.standing, body = excluded.body",
        params![
            receipt.engine,
            receipt.operation,
            receipt.run,
            format!("{:?}", receipt.standing),
            serde_json::to_string(receipt)?
        ],
    )?;
    Ok(())
}

fn read_all<T: serde::de::DeserializeOwned>(
    db: &Connection,
    query: &str,
    parameters: &[&str],
) -> Result<Vec<T>, StateError> {
    let mut statement = db.prepare(query)?;
    let bodies = statement.query_map(rusqlite::params_from_iter(parameters), |row| row.get::<_, String>(0))?;
    bodies.map(|body| Ok(serde_json::from_str(&body?)?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench {
        state: std::sync::Arc<State>,
        dir: tempfile::TempDir,
    }

    const ENGINE: &str = "exposition/openai";

    impl Bench {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("state")).unwrap();
            state.add_turn(&turn("c1")).unwrap();
            state.name_turn("c1", "r1", "t1").unwrap();
            Self { state, dir }
        }

        fn file(&self, text: &str) -> (PathBuf, ContentHash) {
            let path = self.dir.path().join("main.tex");
            fs::write(&path, text).unwrap();
            (path, ContentHash::of(text.as_bytes()))
        }
    }

    fn turn(command: &str) -> Turn {
        Turn {
            command: command.into(),
            engine: ENGINE.into(),
            run: None,
            conversation: None,
            project: Some("p".into()),
            root: None,
            main: None,
            selection: None,
            expects: Vec::new(),
            quote: None,
            asked: "Is this correct?".into(),
            context: None,
            is_public: false,
            given: Vec::new(),
            sent: 0,
        }
    }

    fn receipt(operation: &str, effect: Effect) -> Receipt {
        Receipt {
            engine: ENGINE.into(),
            operation: operation.into(),
            run: "r1".into(),
            tool: "edit_document".into(),
            project: "p".into(),
            arguments: arguments_hash("edit_document", "p", &json!({ "document": "d", "revision": "a.1" })),
            document: Some("d".into()),
            revision: Some("a.1".into()),
            approval: None,
            group: Group::default(),
            standing: Standing::Begun,
            effect: Some(effect),
            answer: Some(Answer::completed(json!({ "document": "d", "revision": "a.2", "changes": [] }))),
        }
    }

    fn edit(path: &Path, before: ContentHash, after: Option<ContentHash>) -> Effect {
        Effect::Edit(EditedFile { path: path.into(), before, after, changes: Vec::new() })
    }

    #[test]
    fn a_change_is_taken_on_once_and_keeps_its_answer() {
        let bench = Bench::new();
        let (path, before) = bench.file("a");
        let first = receipt("r1.1", edit(&path, before, None));
        assert_eq!(bench.state.begin_receipt(&first).unwrap(), None);
        assert_eq!(bench.state.begin_receipt(&first).unwrap(), Some(first.clone()));
        assert_eq!(bench.state.look_up(ENGINE, "r1", "r1.1", None).unwrap(), Answer::unknown(), "it is going on");
        bench.state.complete_receipt(ENGINE, "r1.1").unwrap();
        let said = bench.state.look_up(ENGINE, "r1", "r1.1", Some(&first.arguments)).unwrap();
        assert_eq!(Some(said), first.answer);
        // It stays like that, whatever comes later.
        bench.state.refuse_receipt(ENGINE, "r1.1", Answer::refused(Code::Cancelled)).unwrap();
        assert_eq!(bench.state.receipt(ENGINE, "r1.1").unwrap().unwrap().standing, Standing::Completed);
        let other = arguments_hash("edit_document", "p", &json!({ "document": "d", "revision": "a.9" }));
        assert_eq!(bench.state.look_up(ENGINE, "r1", "r1.1", Some(&other)).unwrap(), Answer::refused(Code::Invalid));
        // The other provider has names of its own.
        assert_eq!(bench.state.receipt("exposition/anthropic", "r1.1").unwrap(), None);
    }

    #[test]
    fn what_was_withdrawn_before_it_came_never_happens_later() {
        let bench = Bench::new();
        let (path, before) = bench.file("a");
        assert_eq!(bench.state.look_up(ENGINE, "r1", "r1.7", None).unwrap(), Answer::refused(Code::Cancelled));
        let late = bench.state.begin_receipt(&receipt("r1.7", edit(&path, before, None))).unwrap().unwrap();
        assert_eq!(late.said(), Answer::refused(Code::Cancelled));
        // Nothing is known here of a run that was never asked from here.
        assert_eq!(bench.state.look_up(ENGINE, "r9", "r9.1", None).unwrap(), Answer::unknown());
        assert_eq!(bench.state.receipt(ENGINE, "r9.1").unwrap(), None);
    }

    #[test]
    fn after_a_crash_the_file_tells_what_happened() {
        let bench = Bench::new();
        let (path, before) = bench.file("a");
        let after = ContentHash::of(b"b");
        let settle = |operation: &str, text: &str| {
            bench.state.begin_receipt(&receipt(operation, edit(&path, before, None))).unwrap();
            bench.state.announce_text(ENGINE, operation, (before, after), Vec::new()).unwrap();
            fs::write(&path, text).unwrap();
            bench.state.settle_receipt(ENGINE, operation, |_| true).unwrap();
            bench.state.receipt(ENGINE, operation).unwrap().unwrap()
        };
        assert_eq!(settle("r1.1", "a").said(), Answer::refused(Code::Unavailable));
        assert_eq!(settle("r1.2", "b").said().outcome, Outcome::Completed);
        let unclear = settle("r1.3", "c");
        assert_eq!((unclear.standing, unclear.said()), (Standing::Unknown, Answer::unknown()));
        // The researcher has looked, and decides.
        bench.state.complete_receipt(ENGINE, "r1.3").unwrap();
        assert_eq!(bench.state.receipts_of(ENGINE, "r1").unwrap()[2].said().outcome, Outcome::Completed);
    }

    #[test]
    fn files_that_were_made_moved_or_deleted_tell_it_too() {
        let bench = Bench::new();
        let (path, hash) = bench.file("a");
        let other = bench.dir.path().join("other.tex");
        let kept = other.clone();
        let cases = [
            (Effect::Create { path: path.clone(), hash }, Some(true)),
            (Effect::Create { path: other.clone(), hash }, Some(false)),
            (Effect::Create { path: path.clone(), hash: ContentHash::of(b"?") }, None),
            (Effect::Move { from: other.clone(), to: path.clone() }, Some(true)),
            (Effect::Move { from: path.clone(), to: other.clone() }, Some(false)),
            (Effect::Delete { path: other.clone(), hash, kept: kept.clone() }, Some(true)),
            (Effect::Delete { path: path.clone(), hash, kept }, Some(false)),
        ];
        for (effect, happened) in cases {
            assert_eq!(has_happened(&effect), happened, "{effect:?}");
        }
    }

    #[test]
    fn names_stay_with_what_they_name() {
        let bench = Bench::new();
        let state = &bench.state;
        let (one, two) = (bench.dir.path().join("One"), bench.dir.path().join("Two"));
        let project = state.project_name(&one).unwrap();
        assert_eq!(state.project_name(&one).unwrap(), project);
        assert_ne!(state.project_name(&two).unwrap(), project);
        let chapter = state.document_name(&project, "chapters/one.tex").unwrap();
        assert!(!chapter.contains("one") && !project.contains("One"));
        if cfg!(windows) {
            assert_eq!(state.document_name(&project, "Chapters\\One.tex").unwrap(), chapter);
        }
        state.document_moved(&project, "chapters", "parts").unwrap();
        assert_eq!(state.document_path(&project, &chapter).unwrap().as_deref(), Some("parts/one.tex"));
        // Something new at the old place is something else, and so is what comes after it.
        let new = state.document_name(&project, "chapters/one.tex").unwrap();
        assert_ne!(new, chapter);
        state.document_gone(&project, "parts/one.tex").unwrap();
        assert_eq!(state.document_path(&project, &chapter).unwrap(), None);
        assert_ne!(state.document_name(&project, "parts/one.tex").unwrap(), chapter);
        // No other project can use it.
        let other = state.project_name(&two).unwrap();
        assert_eq!(state.document_path(&other, &new).unwrap(), None);
    }

    #[test]
    fn another_change_that_is_being_made_is_left_alone() {
        let bench = Bench::new();
        let (path, before) = bench.file("a");
        for operation in ["r1.1", "r1.2"] {
            bench.state.begin_receipt(&receipt(operation, edit(&path, before, None))).unwrap();
        }
        bench.state.settle_receipt(ENGINE, "r1.1", |_| true).unwrap();
        bench.state.settle_receipt(ENGINE, "r1.2", |_| false).unwrap();
        let standing = |operation: &str| bench.state.receipt(ENGINE, operation).unwrap().unwrap().standing;
        assert_eq!((standing("r1.1"), standing("r1.2")), (Standing::Refused, Standing::Begun));
    }

    #[test]
    fn a_conversation_belongs_to_its_project_and_leaves_no_words_behind() {
        let bench = Bench::new();
        let state = &bench.state;
        let free = |command: &str, conversation: &str| Turn {
            run: Some(command.replace('c', "r")),
            conversation: Some(conversation.into()),
            project: None,
            root: None,
            selection: None,
            ..self::turn(command)
        };
        // Its last question was about nothing, and it still belongs to the project.
        state.add_turn(&free("c20", "t1")).unwrap();
        assert_eq!(state.projects_of(ENGINE, "t1").unwrap(), ["p"]);
        assert!(state.projects_of(ENGINE, "t5").unwrap().is_empty());
        assert_eq!(state.last_turn(ENGINE, None).unwrap(), None);
        state.add_turn(&free("c21", "t5")).unwrap();
        state.add_turn(&free("c22", "t1")).unwrap();
        assert_eq!(state.last_turn(ENGINE, None).unwrap().unwrap().command, "c21");

        let before = state.turn(ENGINE, "r1").unwrap().unwrap();
        assert_eq!(state.last_turn(ENGINE, Some("p")).unwrap().as_ref(), Some(&before));
        state.forget_words(ENGINE, "t1").unwrap();
        assert_eq!(state.last_turn(ENGINE, Some("p")).unwrap(), None);
        assert_eq!(state.last_turn(ENGINE, None).unwrap().unwrap().command, "c21", "another one stays");
        let after = state.turn(ENGINE, "r1").unwrap().unwrap();
        assert_eq!((&after.project, &after.root), (&before.project, &before.root), "what was changed can be undone");
        assert_eq!((after.asked.as_str(), after.quote, after.context, after.selection), ("", None, None, None));
    }

    #[test]
    fn a_question_keeps_what_it_was_about() {
        let bench = Bench::new();
        let turn = bench.state.turn(ENGINE, "r1").unwrap().unwrap();
        assert_eq!((turn.conversation.as_deref(), turn.asked.as_str()), (Some("t1"), "Is this correct?"));
        assert!(!bench.state.is_public(ENGINE, "t1"));
        let searched = Turn { conversation: Some("t2".into()), project: None, is_public: true, ..self::turn("c9") };
        bench.state.add_turn(&searched).unwrap();
        assert!(bench.state.is_public(ENGINE, "t2"));
        assert!(!bench.state.is_public("another", "t2"));
        // What was refused was never asked, and what was asked stays.
        bench.state.add_turn(&self::turn("c10")).unwrap();
        assert!(bench.state.name_turn("c10", "r2", "t1").unwrap().is_some());
        bench.state.add_turn(&self::turn("c11")).unwrap();
        bench.state.drop_turn("c10").unwrap();
        bench.state.drop_turn("c11").unwrap();
        assert!(bench.state.turn(ENGINE, "r2").unwrap().is_some());
        assert!(bench.state.name_turn("c11", "r3", "t1").unwrap().is_none());
        let selection = Selection {
            name: "s1".into(),
            project: "p".into(),
            document: "d".into(),
            kind: "tex".into(),
            revision: "a.1".into(),
            start: 3,
            end: 9,
            line: 1,
            total: 40,
            text: "ℚ and".into(),
        };
        bench.state.keep_selection(&selection).unwrap();
        assert_eq!(bench.state.selection("p", "s1").unwrap(), Some(selection));
        assert_eq!(bench.state.selection("other", "s1").unwrap(), None);
    }
}
