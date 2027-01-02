//! Answering what Lemma asks about the project, and making the changes that it may.
//!
//! A change is looked at once more right before it happens: who asked for it, whether
//! the project is trusted, whether the question may change anything by now, and whether
//! somebody agreed where that is needed. It is on record before it begins. Whatever is
//! asked about again is answered from there, and nothing ever happens twice.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use exposition_workspace::arrange::{ArrangeError, Project};
use exposition_workspace::fence;
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lean::session::Severity;
use exposition_workspace::lemma::desk::{Edit, Figure, Request, Step, shortened};
use exposition_workspace::lemma::kept::{Came, Coming, MOST_READ};
use exposition_workspace::lemma::papers::{self, Reach};
use exposition_workspace::lemma::receipts::{
    Answer, Code, EditedFile, Effect as Made, Receipt, Standing, arguments_hash, fresh, namespace,
};
use exposition_workspace::lemma::{Lane, Provider};
use exposition_workspace::project;
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::{Lock, PaperId};
use floem::prelude::*;
use serde_json::{Value, json};

use super::choices::Leave;
use super::subject::Files;
use super::thread::{Asked, Change};
use super::{Assistant, Scoped};
use crate::file;
use crate::shell::Shell;

/// More entries of a project than this are not listed.
const MOST_ENTRIES: usize = 5_000;
/// No picture in a paper is as large as this.
const LARGEST_FIGURE: u64 = 64 << 20;

/// A request that was not answered yet.
#[derive(Clone, Debug)]
pub struct Flight {
    pub lane: Lane,
    pub run: String,
    pub operation: String,
    /// Lemma does not want it any more. It is not begun, if it was not yet.
    is_withdrawn: bool,
    is_change: bool,
    number: u64,
    /// Ends what is read for it on another thread.
    stop: Arc<AtomicBool>,
}

/// What a request is answered for.
struct Task {
    lane: Lane,
    request: Request,
    project: Scoped,
    asked: Option<Rc<Asked>>,
    /// A file was opened for it.
    has_opened: bool,
    flight: u64,
}

impl Task {
    fn engine(&self) -> String {
        namespace(self.lane.provider)
    }
}

fn refused(code: Code) -> Answer {
    Answer::refused(code)
}

impl Assistant {
    /// Answer something about a project. `asked` is the question, if it is one of this
    /// window.
    pub(super) fn serve(self: &Rc<Self>, lane: Lane, asked: Option<Rc<Asked>>, event: Value) {
        let word = event["event"].as_str().unwrap_or_default().to_owned();
        let run = event["run"].as_str().unwrap_or_default().to_owned();
        let Some(operation) = event["operation"].as_str().map(str::to_owned) else { return };
        if word != "request" {
            return self.look_up(lane, &run, &operation, &event, word == "withdraw");
        }
        let is_known = |one: &Flight| one.lane == lane && one.run == run && one.operation == operation;
        if self.flying.borrow().iter().any(is_known) {
            return;
        }
        let flight = self.flown.get() + 1;
        self.flown.set(flight);
        self.flying.borrow_mut().push(Flight {
            lane,
            run: run.clone(),
            operation: operation.clone(),
            is_withdrawn: false,
            is_change: event["tool"].as_str().is_some_and(exposition_workspace::lemma::desk::is_change),
            number: flight,
            stop: Arc::default(),
        });
        let Ok(request) = serde_json::from_value::<Request>(event) else {
            return self.respond(lane, &run, &operation, None, refused(Code::Invalid));
        };
        trace("lemma asks", &format!("{} {}", request.operation, request.tool));
        // What was done is not done again, and what is allowed by now plays no part.
        if request.is_change()
            && let Ok(Some(known)) = self.state.receipt(&namespace(lane.provider), &operation)
        {
            let arguments = arguments_hash(&request.tool, &request.project, &request.arguments);
            let is_it = known.run == run && (known.arguments.is_empty() || known.arguments == arguments);
            let answer = if is_it { known.said() } else { refused(Code::Invalid) };
            return self.respond(lane, &run, &operation, None, answer);
        }
        let Some(project) = self.project_of(lane.provider, asked.as_deref(), &request) else {
            return self.respond(lane, &run, &operation, None, refused(Code::Unavailable));
        };
        let task = Task { lane, request, project, asked, has_opened: false, flight };
        if let Err(code) = self.may(&task) {
            return self.refuse(&task, code);
        }
        self.work(task);
    }

    /// Where the project of a request is, if the question is about that one.
    fn project_of(&self, provider: Provider, asked: Option<&Asked>, request: &Request) -> Option<Scoped> {
        let turn = match asked {
            Some(asked) => asked.turn.borrow().clone(),
            None => self.state.turn(&namespace(provider), &request.run).ok()?,
        }?;
        if turn.project.is_none() {
            // It is about nothing but what was attached to its conversation.
            let (name, root) = self.state.apart().ok().filter(|(name, _)| *name == request.project)?;
            return Some(Scoped { name, root });
        }
        if turn.project.as_ref() != Some(&request.project) {
            return None;
        }
        // It may have another path by now.
        let open = self.project.get_untracked().filter(|open| open.name == request.project);
        open.or_else(|| Some(Scoped { name: request.project.clone(), root: turn.root? }))
    }

    /// Whether a question may have this done, right now.
    fn may(&self, task: &Task) -> Result<(), Code> {
        let is_build = task.request.tool == "build_document";
        if !task.request.is_change() && !is_build {
            return Ok(());
        }
        // Nobody here knows what somebody else has allowed.
        let asked = task.asked.as_ref().ok_or(Code::Unavailable)?;
        let grants = asked.grants.borrow();
        let (name, leave, _) = grants.workspace.as_ref().ok_or(Code::NotAllowed)?;
        let leave = (*leave).min(self.most_in(&task.project).unwrap_or(Leave::Off));
        if *name != task.project.name || leave == Leave::Off {
            return Err(Code::NotAllowed);
        }
        if is_build {
            return Ok(());
        }
        let has_agreed = task.request.approval.as_ref().is_some_and(|name| asked.approved.borrow().contains(name));
        if (leave == Leave::Ask || task.request.tool == "delete_document") && !has_agreed {
            return Err(Code::NotAllowed);
        }
        // A change is made by the window that has the project, where it can be seen and undone.
        let is_open = self.project.get_untracked().is_some_and(|open| open.name == task.project.name);
        if is_open && !self.is_quitting.get() { Ok(()) } else { Err(Code::Unavailable) }
    }

    fn is_withdrawn(&self, task: &Task) -> bool {
        self.flying.borrow().iter().any(|one| {
            one.is_withdrawn
                && one.lane == task.lane
                && one.run == task.request.run
                && one.operation == task.request.operation
        })
    }

    fn work(self: &Rc<Self>, mut task: Task) {
        let Some(shell) = self.shell() else { return self.refuse(&task, Code::Unavailable) };
        if self.is_withdrawn(&task) {
            return self.refuse(&task, Code::Cancelled);
        }
        if papers::is_asked(&task.request.tool) {
            return self.read_papers(&shell, task);
        }
        let owner = Files { shell: &shell, root: &task.project.root };
        let step = self.with_desk(&task.project, |desk| desk.ask(&owner, &task.request));
        match step.unwrap_or(Step::Answer(refused(Code::Unavailable))) {
            Step::Answer(answer) if task.request.is_change() => self.turn_down(&task, answer),
            Step::Answer(answer) => self.finish(&task, answer),
            Step::List => self.list(task),
            Step::Open(_) if task.has_opened => self.refuse(&task, Code::Unavailable),
            Step::Open(path) => {
                // It gets a tab, where the change can be seen. What is before the researcher stays there.
                if shell.sources.open_own(&path).is_err() {
                    return self.refuse(&task, Code::Unavailable);
                }
                task.has_opened = true;
                self.work(task);
            }
            Step::Edit(edit) => self.make_edit(&shell, task, edit, None),
            Step::Create { path, text, answer } => self.make_file(&shell, &task, &path, &text, answer),
            Step::Move { from, to, answer, .. } => self.make_move(&shell, &task, from, to, answer),
            Step::Delete { path, .. } => self.make_deletion(&shell, task, path),
            Step::Figure { picture, figure, .. } => self.fetch_figure(task, picture, figure),
            Step::Build { path, .. } => self.build(&shell, task.into(), &path),
            Step::ReadBuild { path, .. } => self.read_build(&shell, task.into(), &path),
            Step::Lean { document, path, offset } => self.read_lean(&shell, task, document, path, offset),
            Step::Artifact { name, start, most } => {
                let answer = self.artifact(&name, start, most);
                self.finish(&task, answer);
            }
        }
    }

    // Answering

    /// Give an answer. What could not be known before, such as the revision of a new
    /// file, is filled in.
    fn finish(self: &Rc<Self>, task: &Task, answer: Answer) {
        if !self.is_waited_for(task.flight) {
            return;
        }
        self.respond(task.lane, &task.request.run, &task.request.operation, Some(&task.project), answer);
    }

    /// Whether somebody still wants this answer. The process that asked may be gone, and the
    /// next one has names of its own for what it reads.
    pub(super) fn is_waited_for(&self, flight: u64) -> bool {
        self.flying.borrow().iter().any(|one| one.number == flight)
    }

    /// Lemma has ended, and with it everything that it wanted to read. What it has begun to
    /// change goes on, and the next process asks for that.
    pub(super) fn forget_reading(&self, lane: Lane) {
        for one in self.flying.borrow().iter().filter(|one| one.lane == lane && !one.is_change) {
            one.stop.store(true, Ordering::Relaxed);
        }
        self.flying.borrow_mut().retain(|one| one.lane != lane || one.is_change);
    }

    pub(super) fn respond(
        self: &Rc<Self>,
        lane: Lane,
        run: &str,
        operation: &str,
        project: Option<&Scoped>,
        mut answer: Answer,
    ) {
        if let (Some(project), Some(result), Some(shell)) = (project, &mut answer.result, self.shell())
            && result.get("revision").is_some_and(Value::is_null)
            && let Some(document) = result["document"].as_str().map(str::to_owned)
        {
            let owner = Files { shell: &shell, root: &project.root };
            let revision = self.with_desk(project, |desk| desk.revision_now(&owner, &document)).flatten();
            result["revision"] = revision.into();
        }
        self.flying.borrow_mut().retain(|one| one.lane != lane || one.run != run || one.operation != operation);
        trace("lemma answered", &format!("{operation} {:?}", answer.outcome));
        self.engines.tell(lane, answer.command(&fresh("x"), run, operation));
    }

    fn refuse(self: &Rc<Self>, task: &Task, code: Code) {
        if task.request.is_change() {
            return self.turn_down(task, refused(code));
        }
        self.finish(task, refused(code));
    }

    /// A change that does not happen is on record as well, so that it never does.
    fn turn_down(self: &Rc<Self>, task: &Task, answer: Answer) {
        let receipt = Receipt { standing: Standing::Refused, effect: None, ..receipt(task, None, answer.clone()) };
        let answer = match self.state.begin_receipt(&receipt) {
            Ok(Some(known)) => known.said(),
            _ => answer,
        };
        self.finish(task, answer);
    }

    /// Begin a change. The answer is for whoever must not.
    fn begin_change(&self, task: &Task, effect: Made, answer: Answer) -> Result<(), Answer> {
        // All of this may have changed while something was fetched.
        if let Err(code) = self.may(task) {
            return Err(refused(code));
        }
        match self.state.begin_receipt(&receipt(task, Some(effect), answer)) {
            Ok(None) => Ok(()),
            Ok(Some(known)) => Err(known.said()),
            // Without a record nothing is changed.
            Err(_) => Err(refused(Code::Unavailable)),
        }
    }

    /// It has happened, and this is what there is to say about it.
    fn completed(self: &Rc<Self>, task: &Task, set: Option<RwSignal<exposition_workspace::changes::ChangeSet>>) {
        let known = self.state.complete_receipt(&task.engine(), &task.request.operation);
        let Ok(Some(receipt)) = known else {
            return self.finish(task, Answer::unknown());
        };
        let answer = receipt.said();
        if let Some(asked) = &task.asked {
            self.show_change(asked, receipt, set, true);
        }
        self.finish(task, answer);
    }

    /// It did not happen, and nothing is left of it.
    fn failed(self: &Rc<Self>, task: &Task, reason: &str) {
        let answer = refused(Code::Unavailable);
        let _ = self.state.refuse_receipt(&task.engine(), &task.request.operation, answer.clone());
        if let Some(asked) = &task.asked {
            asked.trouble.set(Some(format!("A change of Lemma's was not made. {reason}")));
        }
        self.finish(task, answer);
    }

    /// What was changed is shown with the question, once.
    pub(super) fn show_change(
        &self,
        asked: &Asked,
        receipt: Receipt,
        set: Option<RwSignal<exposition_workspace::changes::ChangeSet>>,
        is_followed: bool,
    ) {
        let known = asked.changes.with_untracked(|all| {
            all.iter().find(|one| one.receipt.with_untracked(|one| one.operation == receipt.operation)).cloned()
        });
        match known {
            Some(known) => {
                known.receipt.set(receipt);
                if set.is_some() && (is_followed || !known.is_followed.get()) {
                    known.set.set(set);
                    known.is_followed.set(is_followed);
                }
            }
            None => {
                let change = Rc::new(Change {
                    is_undone: self.scope.create_rw_signal(super::undoing::is_undone(&receipt)),
                    receipt: self.scope.create_rw_signal(receipt),
                    set: self.scope.create_rw_signal(set),
                    is_followed: Cell::new(is_followed),
                });
                asked.changes.update(|all| all.push(change));
            }
        }
    }

    // Asking what has happened

    /// Say what became of a change, from the record. This never changes anything.
    fn look_up(self: &Rc<Self>, lane: Lane, run: &str, operation: &str, event: &Value, is_withdrawn: bool) {
        let is_it = |one: &Flight| one.lane == lane && one.run == run && one.operation == operation;
        if let Some(flight) = self.flying.borrow_mut().iter_mut().find(|one| is_it(one)) {
            // It is being done. Whoever does it answers in a moment.
            flight.is_withdrawn |= is_withdrawn;
            flight.stop.fetch_or(is_withdrawn, Ordering::Relaxed);
            return;
        }
        let engine = namespace(lane.provider);
        if let Ok(Some(Receipt { standing: Standing::Begun, .. })) = self.state.receipt(&engine, operation) {
            // Somebody began it and is gone. The files tell, if nobody else has them.
            let _ = self.state.settle_receipt(&engine, operation, |effect| self.is_free(effect));
        }
        let arguments = event["tool"]
            .as_str()
            .map(|tool| arguments_hash(tool, event["project"].as_str().unwrap_or_default(), &event["arguments"]));
        let answer = self.state.look_up(&engine, run, operation, arguments.as_deref());
        let project = self.project.get_untracked().filter(|open| event["project"] == open.name.as_str());
        self.respond(lane, run, operation, project.as_ref(), answer.unwrap_or_else(|_| Answer::unknown()));
        if let Some((_, asked)) = self.find(lane.provider, run) {
            self.look_at_changes(&asked);
        }
    }

    /// Whether nobody can be changing these files right now.
    fn is_free(&self, effect: &Made) -> bool {
        let paths: Vec<&Path> = match effect {
            Made::Edit(text) => vec![&text.path],
            Made::Create { path, .. } | Made::Delete { path, .. } => vec![path],
            Made::Move { from, to } => vec![from, to],
            Made::Figure { picture, text, .. } => vec![picture, &text.path],
        };
        let shell = self.shell();
        paths.into_iter().all(|path| {
            shell.as_ref().is_some_and(|shell| shell.open_file(path).is_some())
                || Lock::try_take(&self.state.paper_lock(&PaperId::of(path))).is_ok_and(|lock| lock.is_some())
        })
    }

    // Reading

    fn list(self: &Rc<Self>, task: Task) {
        let (this, root) = (Rc::downgrade(self), task.project.root.clone());
        let listed = self.scope.create_sender(move |entries| {
            let Some(assistant) = this.upgrade() else { return };
            let Some(shell) = assistant.shell() else { return };
            let owner = Files { shell: &shell, root: &task.project.root };
            let answer = assistant.with_desk(&task.project, |desk| desk.listed(&owner, &task.request, entries));
            assistant.finish(&task, answer.unwrap_or_else(|| refused(Code::Unavailable)));
        });
        std::thread::spawn(move || listed(project::walk(&root, MOST_ENTRIES, || false)));
    }

    /// Look into papers, on another thread. The window only says what it has in front.
    fn read_papers(self: &Rc<Self>, shell: &Rc<Shell>, task: Task) {
        let turn = match &task.asked {
            Some(asked) => asked.turn.borrow().clone(),
            None => self.state.turn(&task.engine(), &task.request.run).ok().flatten(),
        };
        let Some(turn) = turn else { return self.refuse(&task, Code::Unavailable) };
        let root = turn.project.is_some().then(|| task.project.root.clone());
        let front = Effect::untrack(|| shell.front_path());
        let is_open = self.project.get_untracked().is_some_and(|open| open.name == task.project.name);
        let main = is_open.then(|| Files { shell, root: &task.project.root }.main_of()).flatten();
        let flying = self.flying.borrow();
        let stop = flying.iter().find(|one| one.number == task.flight).map(|one| one.stop.clone()).unwrap_or_default();
        drop(flying);
        let (this, state, papers) = (Rc::downgrade(self), self.state.clone(), self.papers.clone());
        let (tool, arguments) = (task.request.tool.clone(), task.request.arguments.clone());
        let answered = self.scope.create_sender(move |answer| {
            if let Some(assistant) = this.upgrade() {
                assistant.finish(&task, answer);
            }
        });
        std::thread::spawn(move || {
            let mut reach = Reach::of_turn(&state, &turn, root);
            reach.active = front.filter(|_| reach.root.is_some());
            reach.main = main.or(reach.main);
            // A file that nobody has foreseen costs this answer, and not all those after it.
            let read = || papers.answer(&state, &reach, &tool, &arguments, &|| stop.load(Ordering::Relaxed));
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
            answered(answer.unwrap_or_else(|_| Answer::refused(Code::Unavailable)));
        });
    }

    /// What Lean has to say about a place, if it is at work on that file already.
    fn read_lean(self: &Rc<Self>, shell: &Rc<Shell>, task: Task, document: String, path: PathBuf, offset: usize) {
        let revision = task.request.arguments["revision"].as_str().unwrap_or_default().to_owned();
        let Some(file) = shell.lean.running(&path) else { return self.refuse(&task, Code::Unavailable) };
        let session = shell.lean.session_of(&path);
        let messages: Vec<Value> = file.messages.with_untracked(|all| {
            let text = file.file.text();
            let shown = all.iter().take(100).map(|one| {
                let line = exposition_workspace::passage::line_of(&text, one.range.start);
                let message = cut(&without_paths(&one.text, &task.project.root), 4_000);
                json!({
                    "severity": word_of(one.severity), "message": message, "document": document,
                    "start": one.range.start, "line": line,
                })
            });
            shown.collect()
        });
        let has_more = file.messages.with_untracked(|all| all.len() > 100);
        let (this, asked_at) = (Rc::downgrade(self), file.file.log().revision());
        let operation = format!("{}/{}", task.request.run, task.request.operation);
        let root = task.project.root.clone();
        let again = file.clone();
        shell.lean.ask_for_lemma(&file, operation, offset, move |lean, goals| {
            let Some(assistant) = this.upgrade() else { return };
            let is_same_text = again.file.log().revision() == asked_at && lean.session_of(&path) == session;
            let (Some(goals), Some(session), true) = (goals, session, is_same_text) else {
                return assistant.refuse(&task, if is_same_text { Code::Unavailable } else { Code::Outdated });
            };
            let all = goals.len();
            let goals: Vec<Value> =
                goals.iter().take(32).map(|goal| json!({ "text": cut(&without_paths(goal, &root), 8_000) })).collect();
            let mut result = json!({
                "document": document, "revision": revision, "start": offset, "session": session, "goals": goals,
                "messages": messages,
            });
            if all > 32 || has_more {
                result["more"] = true.into();
            }
            assistant.finish(&task, Answer::completed(shortened(result, &["goals", "messages"])));
        });
    }

    // Changing

    /// Make an edit in the open document and save it. With a picture, both happen or
    /// neither.
    fn make_edit(self: &Rc<Self>, shell: &Rc<Shell>, task: Task, edit: Edit, picture: Option<(PathBuf, Vec<u8>)>) {
        let Some(file) = shell.open_file(&edit.path) else { return self.refuse(&task, Code::Unavailable) };
        let text = EditedFile { path: edit.path.clone(), before: file.hash(), after: None, changes: Vec::new() };
        let effect = match &picture {
            Some((path, bytes)) => Made::Figure { picture: path.clone(), hash: ContentHash::of(bytes), text },
            None => Made::Edit(text),
        };
        if let Err(answer) = self.begin_change(&task, effect, edit.answer.clone()) {
            return self.finish(&task, answer);
        }
        let mut placed = None;
        if let Some((path, bytes)) = picture {
            if let Err(reason) = self.put(&task.project.root, &path, &bytes) {
                return self.failed(&task, &reason);
            }
            shell.tree.changed(&[path.parent().unwrap_or(&task.project.root)]);
            placed = Some((path, ContentHash::of(&bytes)));
        }
        let changes = file.make("Lemma's edit", &edit.parts);
        let revision = file.revision.get_untracked();
        self.with_desk(&task.project, |desk| desk.note_own(&file.document_id, revision, &task.request.run));
        let ranges: Vec<_> = edit.parts.iter().map(|part| part.after.clone()).collect();
        if let Some(source) = shell.sources.find(&edit.path) {
            source.point_out(ranges.clone());
        }
        // The next pages point out what is new.
        if let Some(session) = shell.session.get_untracked() {
            session.viewer.announce(edit.path.clone(), revision, ranges);
        }
        let made = file::Made {
            engine: task.engine(),
            operation: task.request.operation.clone(),
            run: task.request.run.clone(),
        };
        let (this, edited, root) = (Rc::downgrade(self), file.clone(), task.project.root.clone());
        file.save_edit(made, changes, move |saved| {
            let Some(assistant) = this.upgrade() else { return };
            match saved {
                Ok(()) => assistant.completed(&task, Some(changes)),
                Err(reason) => {
                    edited.undo_remaining(changes);
                    if let Some((path, hash)) = &placed {
                        let _ = take_away(&root, path, *hash);
                    }
                    assistant.failed(&task, &reason);
                }
            }
        });
    }

    /// Write a file where there is none, with the folder that it goes into.
    pub(super) fn put(&self, root: &Path, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let folder = path.parent().unwrap_or(root);
        make_folders(root, folder).map_err(|error| error.to_string())?;
        // By now a folder with this name may lead out of the project.
        (Project { root }).check_plain(folder).map_err(|error| error.to_string())?;
        files::create(path, bytes).map_err(|error| error.to_string())?;
        if let Some(timeline) = self.state.tracked() {
            self.state.note_gap(timeline.made(path));
        }
        Ok(())
    }

    fn make_file(self: &Rc<Self>, shell: &Rc<Shell>, task: &Task, path: &Path, text: &str, answer: Answer) {
        let bytes = files::encode(text, false);
        let effect = Made::Create { path: path.to_path_buf(), hash: ContentHash::of(&bytes) };
        if let Err(answer) = self.begin_change(task, effect, answer) {
            return self.finish(task, answer);
        }
        if let Err(reason) = self.put(&task.project.root, path, &bytes) {
            return self.failed(task, &reason);
        }
        shell.tree.changed(&[path.parent().unwrap_or(&task.project.root)]);
        shell.look_at_pages();
        let _ = shell.sources.open_own(path);
        self.completed(task, None);
    }

    fn make_move(self: &Rc<Self>, shell: &Rc<Shell>, task: &Task, from: PathBuf, to: PathBuf, mut answer: Answer) {
        // What it is called after the move is known only then.
        if let Some(result) = &mut answer.result {
            result["revision"] = Value::Null;
        }
        let effect = Made::Move { from: from.clone(), to: to.clone() };
        if let Err(answer) = self.begin_change(task, effect, answer) {
            return self.finish(task, answer);
        }
        let folder = to.parent().unwrap_or(&task.project.root).to_path_buf();
        let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let moved = make_folders(&task.project.root, &folder)
            .map_err(|error| error.to_string())
            .and_then(|()| shell.relocate_for(&from, &folder, &name));
        match moved {
            Ok(_) => self.completed(task, None),
            Err(reason) => self.failed(task, &reason),
        }
    }

    fn make_deletion(self: &Rc<Self>, shell: &Rc<Shell>, task: Task, path: PathBuf) {
        if shell.open_file(&path).is_some_and(|file| !file.settle()) {
            return self.refuse(&task, Code::Unavailable);
        }
        let Ok(bytes) = std::fs::read(&path) else { return self.refuse(&task, Code::Unavailable) };
        // What it takes to bring it back is there first.
        let Ok(kept) = self.state.copy_before_deleting(&task.request.operation, &bytes) else {
            return self.refuse(&task, Code::Unavailable);
        };
        let document = task.request.arguments["document"].clone();
        let effect = Made::Delete { path: path.clone(), hash: ContentHash::of(&bytes), kept };
        if let Err(answer) = self.begin_change(&task, effect, Answer::completed(json!({ "document": document }))) {
            return self.finish(&task, answer);
        }
        let (this, task) = (Rc::downgrade(self), Rc::new(task));
        let one = task.clone();
        let begun = shell.remove(&path, move |_, result| {
            let Some(assistant) = this.upgrade() else { return };
            match result {
                Ok(()) | Err(ArrangeError::Lost(_)) => assistant.completed(&one, None),
                Err(error) => assistant.failed(&one, &error.to_string()),
            }
        });
        if let Err(reason) = begun {
            self.failed(&task, &reason);
        }
    }

    /// Get a picture that a program has left. Then the edit is worked out once more, for
    /// the text as it is by then.
    fn fetch_figure(self: &Rc<Self>, task: Task, picture: PathBuf, figure: Figure) {
        if figure.bytes > LARGEST_FIGURE {
            return self.refuse(&task, Code::TooLarge);
        }
        self.fetch(task.lane.provider, figure.item.clone(), (figure.bytes, figure.sha256), move |assistant, bytes| {
            let Some(bytes) = bytes else { return assistant.refuse(&task, Code::Unavailable) };
            let Some(shell) = assistant.shell() else { return };
            if assistant.is_withdrawn(&task) {
                return assistant.refuse(&task, Code::Cancelled);
            }
            let owner = Files { shell: &shell, root: &task.project.root };
            let step = assistant.with_desk(&task.project, |desk| desk.ask(&owner, &task.request));
            match step {
                Some(Step::Figure { picture: path, edit, .. }) if path == picture => {
                    assistant.make_edit(&shell, task, edit, Some((path, bytes)));
                }
                Some(Step::Answer(answer)) => assistant.turn_down(&task, answer),
                _ => assistant.refuse(&task, Code::Unavailable),
            }
        });
    }

    /// Get the whole content of a file that Lemma keeps. `then` gets nothing if it is not
    /// what it should be.
    pub(super) fn fetch(
        self: &Rc<Self>,
        provider: Provider,
        item: String,
        whole: (u64, String),
        then: impl FnOnce(&Rc<Self>, Option<Vec<u8>>) + 'static,
    ) {
        self.fetch_from(provider, item, whole, Coming::default(), 0, Box::new(then));
    }

    #[expect(clippy::type_complexity)]
    fn fetch_from(
        self: &Rc<Self>,
        provider: Provider,
        item: String,
        whole: (u64, String),
        mut coming: Coming,
        offset: usize,
        then: Box<dyn FnOnce(&Rc<Self>, Option<Vec<u8>>)>,
    ) {
        let this = Rc::downgrade(self);
        let fields = json!({ "item": item, "offset": offset, "most": MOST_READ });
        self.engines.ask(provider, "read_kept", fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            let Ok(piece) = answer else { return then(&assistant, None) };
            match coming.take(&piece, whole.0, &whole.1) {
                Came::Whole(bytes) => then(&assistant, Some(bytes)),
                Came::More(next) => assistant.fetch_from(provider, item, whole, coming, next, then),
                Came::Wrong => then(&assistant, None),
            }
        });
    }
}

fn word_of(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "information",
    }
}

/// What a request is answered for, for whoever answers it later.
pub(super) struct Later {
    pub lane: Lane,
    pub run: String,
    pub operation: String,
    pub project: Scoped,
    pub document: String,
    pub flight: u64,
}

impl From<Task> for Later {
    fn from(task: Task) -> Self {
        Self {
            lane: task.lane,
            document: task.request.arguments["document"].as_str().unwrap_or_default().to_owned(),
            run: task.request.run,
            operation: task.request.operation,
            project: task.project,
            flight: task.flight,
        }
    }
}

fn receipt(task: &Task, effect: Option<Made>, answer: Answer) -> Receipt {
    let request = &task.request;
    let word = |name: &str| request.arguments[name].as_str().map(str::to_owned);
    Receipt {
        engine: task.engine(),
        operation: request.operation.clone(),
        run: request.run.clone(),
        tool: request.tool.clone(),
        project: request.project.clone(),
        arguments: arguments_hash(&request.tool, &request.project, &request.arguments),
        document: word("document"),
        revision: word("revision"),
        approval: request.approval.clone(),
        group: request.group,
        standing: Standing::Begun,
        effect,
        answer: Some(answer),
    }
}

/// Make the folders that lead to a place in the project.
pub(super) fn make_folders(root: &Path, folder: &Path) -> Result<(), ArrangeError> {
    if folder.is_dir() {
        return Ok(());
    }
    let above = folder.parent().unwrap_or(root);
    make_folders(root, above)?;
    fence::check(folder).map_err(|error| ArrangeError::Io(folder.display().to_string(), error))?;
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    (Project { root }).new_folder(above, &name).map(|_| ())
}

/// Take away a file that was put there, unless somebody has changed it since.
pub(super) fn take_away(root: &Path, path: &Path, hash: ContentHash) -> Result<(), String> {
    match std::fs::read(path) {
        Ok(bytes) if ContentHash::of(&bytes) == hash => {
            (Project { root }).recycle(path).map_err(|error| error.to_string())
        }
        Ok(_) => Err("It was changed since, so it stays.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Where the project is on this computer is nobody's business.
pub(super) fn without_paths(text: &str, root: &Path) -> String {
    let root = root.display().to_string();
    let forward = root.replace('\\', "/");
    [format!("{root}\\"), format!("{forward}/"), root, forward]
        .iter()
        .fold(text.to_owned(), |text, one| text.replace(one.as_str(), ""))
}

/// At most so many bytes of a text.
pub(super) fn cut(text: &str, most: usize) -> String {
    text[..exposition_workspace::passage::floor_boundary(text, most)].to_owned()
}
