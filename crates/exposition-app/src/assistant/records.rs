//! What Lemma keeps: conversations with their history, what they have used and looked
//! up, files and checks, and the accounts.
//!
//! Nothing in here asks a model anything or costs anything, except for what says so.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::lemma::receipts::{Quote, namespace};
use exposition_workspace::lemma::said::{Deed, Exchange, Part};
use exposition_workspace::lemma::{Line, Provider, context, wipe};
use floem::FileDialog;
use floem::prelude::*;
use serde_json::{Value, json};

use super::choices::{Leave, Pays};
use super::engines::{Fault, LOST};
use super::thread::{Asked, Notice, Thread};
use super::{Assistant, Listed, Scoped};
use crate::over::Question;
use crate::shell::Shell;

/// How many events of a conversation are read at once.
const PAGE: u64 = 400;
/// How many conversations are listed at once.
const LISTED: u64 = 100;

/// A file that a program has left, or that was brought.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Kept {
    /// When it was made, in milliseconds.
    pub created: u64,
    pub item: String,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    /// `present`, `removed` or `missing`.
    pub state: String,
    /// The researcher has brought it. No program has made it.
    pub brought: bool,
}

/// A picture that is larger is not shown, only named.
const LARGEST_PICTURE: u64 = 20 * 1024 * 1024;

impl Kept {
    pub fn is_picture(&self) -> bool {
        let name = self.name.to_lowercase();
        let ends = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"];
        self.bytes <= LARGEST_PICTURE && ends.iter().any(|end| name.ends_with(end))
    }
}

/// The programs of one question, the first one first.
fn programs_of(evidence: &Value, run: &str) -> Vec<String> {
    let programs = evidence["programs"].as_array().into_iter().flatten().rev();
    let own = programs.filter(|one| one["run"] == run);
    own.filter_map(|one| one["item"].as_str().map(str::to_owned)).collect()
}

impl Assistant {
    // Documents

    /// The path of a document as it is shown, by the name that Lemma has for it.
    pub fn name_of(&self, project: &Scoped, document: &str) -> Option<String> {
        self.state.document_path(&project.name, document).ok().flatten()
    }

    pub fn path_of(&self, project: &Scoped, document: &str) -> Option<PathBuf> {
        self.with_desk(project, |desk| desk.path_of(document)).flatten()
    }

    /// The project of a question, if it had one.
    pub fn project_asked_about(&self, asked: &Asked) -> Option<Scoped> {
        let turn = asked.turn.borrow();
        let turn = turn.as_ref()?;
        let (name, root) = (turn.project.clone()?, turn.root.clone()?);
        let open = self.project.get_untracked().filter(|open| open.name == name);
        Some(open.unwrap_or(Scoped { name, root }))
    }

    /// Show a document that an answer was made from.
    pub fn open_document(&self, asked: &Asked, document: &str) {
        let path = self.project_asked_about(asked).and_then(|project| self.path_of(&project, document));
        match (path, self.shell()) {
            (Some(path), Some(shell)) => shell.open(&path),
            (None, Some(shell)) => shell.say("That file is no longer there.".into()),
            _ => {}
        }
    }

    // Conversations

    /// List the saved conversations, those of this project and those of none. Nothing is
    /// shown about any other.
    pub fn look_at_history(self: &Rc<Self>, provider: Provider, more: bool) {
        let known = self.known(provider);
        let before = known.listed.with_untracked(|all| all.last().map(|one| one.id.clone())).filter(|_| more);
        let (listed, has_more, this) = (known.listed, known.has_more, Rc::downgrade(self));
        // What was left out counts as well for where the next page begins.
        let after = self.page_ends.borrow().iter().find(|(of, _)| *of == provider).map(|(_, id)| id.clone());
        let fields = json!({ "before": after.filter(|_| more).or(before), "limit": LISTED });
        self.engines.ask(provider, "list", fields, move |answer| {
            let (Some(assistant), Ok(said)) = (this.upgrade(), answer) else { return };
            let all: Vec<Listed> = serde_json::from_value(said["conversations"].clone()).unwrap_or_default();
            {
                let mut ends = assistant.page_ends.borrow_mut();
                ends.retain(|(of, _)| *of != provider);
                ends.extend(all.last().map(|last| (provider, last.id.clone())));
            }
            let here = assistant.project.get_untracked().map(|one| one.name);
            let own = all.into_iter().filter_map(|one| assistant.in_this_project(provider, one, here.as_ref()));
            let own = own.map(|one| Listed { title: context::heard(&one.title).to_owned(), ..one });
            let mut shown: Vec<Listed> = if more { listed.get_untracked().to_vec() } else { Vec::new() };
            let before = shown.len();
            shown.extend(own);
            let found_none = shown.len() == before;
            listed.set(Rc::new(shown));
            has_more.set(said["more"] == true);
            if found_none && said["more"] == true {
                // All of these are about other projects.
                assistant.look_at_history(provider, true);
            }
        });
    }

    /// A saved conversation, unless it is about another project than this. Lemma tells what
    /// the last question was about, and an earlier one may have been about something else.
    fn in_this_project(&self, provider: Provider, one: Listed, here: Option<&String>) -> Option<Listed> {
        if one.project.is_some() {
            return Some(one).filter(|one| one.project.as_ref() == here);
        }
        let projects = self.state.projects_of(&namespace(provider), &one.id).ok()?;
        match projects.is_empty() {
            true => Some(one),
            false => {
                here.filter(|here| projects.contains(here)).map(|here| Listed { project: Some(here.clone()), ..one })
            }
        }
    }

    /// Open a saved conversation.
    pub fn open_conversation(self: &Rc<Self>, provider: Provider, listed: &Listed) {
        let known = self.threads.with_untracked(|all| {
            let is_it = |one: &&Rc<Thread>| {
                one.provider == provider && one.conversation.get_untracked().as_ref() == Some(&listed.id)
            };
            all.iter().find(is_it).cloned()
        });
        if let Some(known) = known {
            return self.show(&known);
        }
        let choices = super::choices::Choices { provider, ..self.choices.get_untracked() };
        // One that had a project goes on only there.
        let project = self.project.get_untracked().filter(|open| listed.project.as_ref() == Some(&open.name));
        let is_public = self.was_public(provider, listed);
        let thread = Thread::new(self.scope, project, is_public, Some(listed.id.clone()), choices);
        thread.title.set(listed.title.clone());
        self.threads.update(|all| all.push(thread.clone()));
        thread.is_unread.set(true);
        self.show(&thread);
        self.come_into_view(&thread);
    }

    /// Whether a conversation was begun to look something up in public.
    pub fn was_public(&self, provider: Provider, listed: &Listed) -> bool {
        listed.project.is_none() && self.state.is_public(&namespace(provider), &listed.id)
    }

    /// Read a page of a conversation. Without `before` it is the last one.
    pub fn load(self: &Rc<Self>, thread: &Rc<Thread>, before: Option<(String, u64)>) {
        let Some(conversation) = thread.conversation.get_untracked() else { return };
        if thread.is_loading.get_untracked() {
            return;
        }
        thread.is_loading.set(true);
        let cursor = before.as_ref().map(|(run, seq)| json!({ "run": run, "seq": seq }));
        let fields = json!({ "conversation": conversation, "before": cursor, "limit": PAGE });
        let (this, thread) = (Rc::downgrade(self), thread.clone());
        self.engines.ask(thread.provider, "history", fields, move |answer| {
            thread.is_loading.set(false);
            let Some(assistant) = this.upgrade() else { return };
            match answer {
                Ok(page) => assistant.take_page(&thread, &page),
                Err(fault) => {
                    thread.notice.set(Some(Notice::Trouble(assistant.explain(&fault, thread.provider))));
                }
            }
        });
    }

    fn take_page(self: &Rc<Self>, thread: &Rc<Thread>, page: &Value) {
        let events = page["events"].as_array().cloned().unwrap_or_default();
        thread.earlier.set(
            events
                .first()
                .filter(|_| page["more"] == true)
                .and_then(|first| Some((first["run"].as_str()?.to_owned(), first["seq"].as_u64()?))),
        );
        let mut found: Vec<Rc<Asked>> = Vec::new();
        let mut is_whole = HashSet::new();
        for event in &events {
            let Some(run) = event["run"].as_str() else { continue };
            if thread.find(run).is_some() {
                // Part of it was on the page after this one. It is read again as a whole.
                is_whole.insert(run.to_owned());
                continue;
            }
            let asked = match found.iter().find(|one| one.run() == run) {
                Some(asked) => asked.clone(),
                None => {
                    let asked = self.recall(thread, run, event);
                    found.push(asked.clone());
                    asked
                }
            };
            asked.take(event);
        }
        for open in page["open"].as_array().into_iter().flatten() {
            let Some(run) = open["run"].as_str() else { continue };
            let is_known = thread.find(run).is_some() || found.iter().any(|one| one.run() == run);
            if !is_known {
                found.push(self.recall(thread, run, open));
            }
        }
        for asked in &found {
            asked.show();
            self.look_at_changes(asked);
            self.look_at_left(asked);
            self.look_at_usage(asked);
            if asked.now.borrow().parts.iter().any(super::is_about_a_helper) {
                self.look_at_helpers(asked);
            }
        }
        if found.iter().any(|asked| asked.now.borrow().parts.iter().any(super::is_about_the_web)) {
            found.iter().for_each(|asked| self.look_at_sources(thread, asked));
        }
        let again: Vec<Rc<Asked>> = is_whole.iter().filter_map(|run| thread.find(run)).collect();
        let incomplete: Vec<Rc<Asked>> = found.iter().filter(|one| one.now.borrow().seq == 0).cloned().collect();
        thread.asked.update(|all| {
            all.splice(0..0, found);
        });
        for asked in again.into_iter().chain(incomplete) {
            self.read_whole(&asked);
        }
        for asked in thread.asked.get_untracked() {
            if asked.is_open_question() {
                self.catch_up(&asked);
            }
        }
        if thread.subject.get_untracked().is_none() && thread.attached.get_untracked().is_none() {
            thread.with_project.set(thread.project.is_some());
        }
    }

    /// A question that was asked before, with what is on record here about it.
    fn recall(&self, thread: &Thread, run: &str, event: &Value) -> Rc<Asked> {
        let turn = self.state.turn(&namespace(thread.provider), run).ok().flatten();
        let prompt = event["prompt"].as_str().unwrap_or_default();
        let question = match &turn {
            Some(turn) => turn.asked.clone(),
            None => context::asked(prompt).to_owned(),
        };
        let quote: Option<Quote> = turn.as_ref().and_then(|turn| turn.quote.clone());
        let conversation = thread.conversation.get_untracked().unwrap_or_default();
        let mut now = Exchange::sent(prompt.to_owned(), conversation);
        now.run = run.to_owned();
        let asked = Asked::new(self.scope, thread.provider, question, quote, now);
        if let Some(seat) = self.works.borrow().get(&(thread.provider, run.to_owned())) {
            asked.seat.set(*seat);
        }
        if let Some(turn) = &turn {
            asked.command.replace(turn.command.clone());
        }
        asked.turn.replace(turn);
        asked
    }

    /// Read all the events of a question anew.
    fn read_whole(self: &Rc<Self>, asked: &Rc<Asked>) {
        let (run, conversation, prompt) = {
            let now = asked.now.borrow();
            (now.run.clone(), now.conversation.clone(), now.prompt.clone())
        };
        let mut anew = Exchange::sent(prompt, conversation);
        anew.run = run;
        let before = asked.now.replace(anew);
        asked.now.borrow_mut().stands = before.stands;
        self.catch_up(asked);
    }

    /// The last question about what is open here that was asked before, to go on with.
    pub fn last_conversation(&self) -> Option<(Provider, String, String)> {
        let project = self.project.get_untracked().map(|one| one.name);
        let provider = self.choices.get_untracked().provider;
        let turn = self.state.last_turn(&namespace(provider), project.as_deref()).ok().flatten()?;
        Some((provider, turn.conversation.clone()?, turn.asked))
    }

    /// A question that went on without a window is shown to whoever comes back while it is
    /// still at work. Nothing that was begun here is put aside for it.
    pub(super) fn look_for_work(self: &Rc<Self>, provider: Provider) {
        let thread = self.thread();
        let is_new = |thread: &Thread| {
            thread.conversation.get_untracked().is_none()
                && thread.asked.with_untracked(Vec::is_empty)
                && thread.draft_text().is_empty()
        };
        if thread.provider != provider || !is_new(&thread) {
            return;
        }
        let project = self.project.get_untracked().map(|one| one.name);
        let Ok(Some(turn)) = self.state.last_turn(&namespace(provider), project.as_deref()) else { return };
        let (Some(run), Some(conversation), asked) = (turn.run, turn.conversation, turn.asked) else { return };
        let (this, number) = (Rc::downgrade(self), thread.number);
        self.engines.ask(provider, "status", json!({ "run": run }), move |answer| {
            let (Some(assistant), Ok(said)) = (this.upgrade(), answer) else { return };
            let now = assistant.thread();
            let is_here = now.number == number && assistant.project.get_untracked().map(|one| one.name) == project;
            if said["state"] == "active" && is_here && is_new(&now) {
                assistant.go_on_with(provider, conversation, &asked);
            }
        });
    }

    /// Go on with the last conversation.
    pub fn continue_last(self: &Rc<Self>) {
        if let Some((provider, conversation, asked)) = self.last_conversation() {
            self.go_on_with(provider, conversation, &asked);
        }
    }

    fn go_on_with(self: &Rc<Self>, provider: Provider, conversation: String, asked: &str) {
        let project = self.project.get_untracked().map(|one| one.name);
        let title = super::asking::title(asked);
        let listed = Listed { id: conversation, title, model: String::new(), updated: 0, payer: None, project };
        self.open_conversation(provider, &listed);
    }

    /// Ask whether a conversation is to go, and with what.
    pub fn ask_to_delete(self: &Rc<Self>, provider: Provider, listed: &Listed) {
        let Some(shell) = self.shell() else { return };
        let text = "Lemma removes the questions, the answers, and the files that programs and helpers have left in this \
                    conversation. What was changed in your project stays, and so does the record that lets you undo it. \
                    What was sent to the provider is not deleted there.";
        let (this, listed) = (Rc::downgrade(self), listed.clone());
        shell.ask(Question::new(format!("Delete “{}”?", listed.title), text, "Cancel").or(
            "Delete",
            move |_: &Rc<Shell>| {
                if let Some(assistant) = this.upgrade() {
                    assistant.delete(provider, &listed, false);
                }
            },
        ));
    }

    fn delete(self: &Rc<Self>, provider: Provider, listed: &Listed, insist: bool) {
        let mut fields = json!({ "conversation": listed.id });
        if insist {
            fields["insist"] = true.into();
        }
        let (this, listed) = (Rc::downgrade(self), listed.clone());
        self.engines.ask(provider, "delete", fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            let Some(shell) = assistant.shell() else { return };
            match answer {
                Ok(_) => assistant.forget_conversation(provider, &listed.id),
                Err(fault) if fault.code == "unknown_conversation" => {
                    assistant.forget_conversation(provider, &listed.id);
                }
                Err(fault) if matches!(fault.code.as_str(), "has_artifacts" | "run_open") => {
                    let text = match fault.code.as_str() {
                        "has_artifacts" => "Programs have left files in it that are still there. They go as well.",
                        _ => "Its last question is not over. It ends, and what it has used so far stays used.",
                    };
                    let (again, listed) = (Rc::downgrade(&assistant), listed.clone());
                    shell.ask(
                        Question::new(format!("Delete “{}” with all of that?", listed.title), text, "Cancel").or(
                            "Delete all of it",
                            move |_: &Rc<Shell>| {
                                if let Some(assistant) = again.upgrade() {
                                    assistant.delete(provider, &listed, true);
                                }
                            },
                        ),
                    );
                }
                Err(fault) => shell.trouble.set(Some(assistant.explain(&fault, provider))),
            }
        });
    }

    fn forget_conversation(self: &Rc<Self>, provider: Provider, id: &str) {
        let listed = self.known(provider).listed;
        let left: Vec<Listed> = listed.get_untracked().iter().filter(|one| one.id != id).cloned().collect();
        listed.set(Rc::new(left));
        let is_it =
            |one: &Rc<Thread>| one.provider == provider && one.conversation.get_untracked().as_deref() == Some(id);
        let gone = self.threads.with_untracked(|all| all.iter().find(|one| is_it(one)).cloned());
        if let Some(gone) = gone {
            self.put_away(gone.number);
        }
        self.threads.update(|all| all.retain(|one| !is_it(one)));
        let Some(shell) = self.shell() else { return };
        match self.state.forget_words(&namespace(provider), id) {
            Ok(()) => shell.say("The conversation is deleted.".into()),
            Err(error) => {
                let reason =
                    format!("Lemma has deleted the conversation. Its questions are still on record here. {error}");
                shell.trouble.set(Some(reason));
            }
        }
    }

    // About one question

    pub fn look_at_usage(self: &Rc<Self>, asked: &Rc<Asked>) {
        let usage = asked.usage;
        self.engines.ask(asked.lane(), "usage", json!({ "run": asked.run() }), move |answer| {
            if let Ok(said) = answer {
                usage.set(Some(said));
            }
        });
    }

    pub fn look_at_sources(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>) {
        let Some(conversation) = thread.conversation.get_untracked() else { return };
        let sources = asked.sources;
        self.engines.ask(asked.provider, "sources", json!({ "conversation": conversation }), move |answer| {
            if let Ok(said) = answer {
                sources.set(Some(said));
            }
        });
    }

    pub fn look_at_helpers(self: &Rc<Self>, asked: &Rc<Asked>) {
        let helpers = asked.helpers;
        self.engines.ask(asked.lane(), "helpers", json!({ "run": asked.run() }), move |answer| {
            if let Ok(said) = answer {
                helpers.set(Some(said));
            }
        });
    }

    /// See which files the programs of a question have left.
    pub fn look_at_left(self: &Rc<Self>, asked: &Rc<Asked>) {
        let (ran, conversation, run) = {
            let now = asked.now.borrow();
            let ran = now.parts.iter().any(|part| matches!(part, Part::Did(did) if did.kind == Deed::Program));
            (ran, now.conversation.clone(), now.run.clone())
        };
        if !ran || conversation.is_empty() {
            return;
        }
        let (this, one) = (Rc::downgrade(self), asked.clone());
        let fields = json!({ "conversation": conversation, "limit": 200 });
        // What is said while it works does not name a program for good. The list does.
        self.engines.ask(asked.provider, "evidence", fields, move |answer| {
            let (Some(assistant), Ok(said)) = (this.upgrade(), answer) else { return };
            for job in programs_of(&said, &run) {
                let left = one.left;
                assistant.engines.ask(one.provider, "inspect", json!({ "item": job }), move |answer| {
                    let Ok(said) = answer else { return };
                    let found: Vec<Kept> = serde_json::from_value(said["left"].clone()).unwrap_or_default();
                    left.update(|all| {
                        for one in found {
                            if !all.iter().any(|known| known.item == one.item) {
                                all.push(one);
                            }
                        }
                    });
                });
            }
        });
    }

    /// Get a picture to show it.
    pub fn picture(self: &Rc<Self>, provider: Provider, file: &Kept, then: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
        self.fetch(provider, file.item.clone(), (file.bytes, file.sha256.clone()), move |_, bytes| {
            then(bytes.map(Rc::new));
        });
    }

    /// Save a copy of a kept file wherever the researcher says.
    pub fn save_kept(self: &Rc<Self>, provider: Provider, file: &Kept) {
        let (this, file) = (Rc::downgrade(self), file.clone());
        let dialog = FileDialog::new().title("Save a copy").default_name(file.name.clone());
        dialog.save(move |chosen| {
            let Some(path) = chosen.and_then(|one| one.paths().first().cloned()) else { return };
            let Some(assistant) = this.upgrade() else { return };
            assistant.fetch(provider, file.item.clone(), (file.bytes, file.sha256.clone()), move |assistant, bytes| {
                let Some(shell) = assistant.shell() else { return };
                let Some(bytes) = bytes else {
                    return shell
                        .trouble
                        .set(Some("The file could not be read as a whole, so nothing was saved.".into()));
                };
                match exposition_workspace::export::save(&path, &bytes) {
                    Ok(()) => shell.say(format!("Saved as {}.", path.display())),
                    Err(error) => shell.trouble.set(Some(format!("The copy could not be saved. {error}"))),
                }
            });
        });
    }

    /// Ask whether a kept file is to go.
    pub fn ask_to_remove(self: &Rc<Self>, provider: Provider, file: &Kept) {
        let Some(shell) = self.shell() else { return };
        let text = "Lemma removes the content for good. It still knows where the file came from, but nothing can be \
                    checked with it any more.";
        let (this, file) = (Rc::downgrade(self), file.clone());
        shell.ask(Question::new(format!("Remove {}?", file.name), text, "Cancel").or("Remove", move |_| {
            if let Some(assistant) = this.upgrade() {
                assistant.remove_kept(provider, &file, false);
            }
        }));
    }

    fn remove_kept(self: &Rc<Self>, provider: Provider, file: &Kept, insist: bool) {
        let mut fields = json!({ "item": file.item });
        if insist {
            fields["insist"] = true.into();
        }
        let (this, file) = (Rc::downgrade(self), file.clone());
        self.engines.ask(provider, "remove_kept", fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            let Some(shell) = assistant.shell() else { return };
            match answer {
                Ok(_) => {
                    assistant.forget_input(&file.item);
                    assistant.each_asked(|asked| {
                        asked.left.update(|all| {
                            all.iter_mut().filter(|one| one.item == file.item).for_each(|one| one.state = "removed".into());
                        });
                    });
                    shell.say(format!("{} is removed.", file.name));
                }
                Err(fault) if fault.code == "still_needed" && !insist => {
                    let (again, file) = (Rc::downgrade(&assistant), file.clone());
                    let text = "Something else that is kept was made from it or checked with it. That stays, but it can \
                                no longer be traced back or checked again.";
                    shell.ask(Question::new(format!("Remove {} anyway?", file.name), text, "Cancel").or(
                        "Remove anyway",
                        move |_| {
                            if let Some(assistant) = again.upgrade() {
                                assistant.remove_kept(provider, &file, true);
                            }
                        },
                    ));
                }
                Err(fault) => shell.trouble.set(Some(assistant.explain(&fault, provider))),
            }
        });
    }

    fn each_asked(&self, act: impl Fn(&Rc<Asked>)) {
        for thread in self.threads.get_untracked() {
            thread.asked.get_untracked().iter().for_each(&act);
        }
    }

    /// Show what was worked out before a question was cut short. That is no answer.
    pub fn look_at_provisional(self: &Rc<Self>, asked: &Rc<Asked>) {
        let (this, one) = (Rc::downgrade(self), asked.clone());
        self.engines.ask(asked.lane(), "provisional", json!({ "run": asked.run() }), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            match answer {
                Ok(said) => one.provisional.set(said["text"].as_str().map(str::to_owned)),
                Err(fault) => one.trouble.set(Some(assistant.explain(&fault, one.provider))),
            }
        });
    }

    /// Get something to read about a question, such as the report of a helper.
    pub fn read(
        self: &Rc<Self>,
        provider: Provider,
        op: &'static str,
        fields: Value,
        then: impl FnOnce(Result<Value, String>) + 'static,
    ) {
        let this = Rc::downgrade(self);
        self.engines.ask(provider, op, fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            then(answer.map_err(|fault| assistant.explain(&fault, provider)));
        });
    }

    pub fn stop_helper(self: &Rc<Self>, asked: &Rc<Asked>) {
        self.act(asked, "stop_helper", json!({}), "Ending the helper…", |_, _| {});
    }

    pub fn set_helpers(self: &Rc<Self>, asked: &Rc<Asked>, leave: Leave) {
        self.say_grants_of(asked, |grants| grants.helpers = leave);
        self.act(asked, "set_delegation", json!({ "delegation": leave.word() }), "Changing that…", |_, _| {});
    }

    /// Change what a question may do from now on. The rest stays what it was.
    pub(super) fn say_grants_of(&self, asked: &Asked, change: impl FnOnce(&mut super::thread::Grants)) {
        let workspace = asked.grants.borrow().workspace.clone();
        let mut grants = super::thread::Grants { workspace, ..self.grants_now(asked) };
        change(&mut grants);
        asked.grants.replace(grants);
    }

    /// Have nothing more of this conversation looked up in public. This cannot be undone.
    pub fn seal(self: &Rc<Self>, asked: &Rc<Asked>) {
        self.say_grants_of(asked, |grants| grants.web = super::choices::Web::Off);
        self.act(asked, "revoke_web", json!({}), "Ending the search…", |_, _| {});
    }

    // Files and checks

    /// Have a check made once more, by the same checker, or a file compared with what
    /// was kept. `then` hears what came of it.
    pub fn verify(self: &Rc<Self>, provider: Provider, item: &str, then: impl FnOnce(Result<Value, String>) + 'static) {
        let this = Rc::downgrade(self);
        self.engines.ask(provider, "verify", json!({ "item": item }), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            then(answer.map(|said| said["result"].clone()).map_err(|fault| assistant.explain(&fault, provider)));
        });
    }

    /// Have one of Lemma's checkers look at two files: what the problem is, and what is said
    /// to settle it.
    pub fn check(
        self: &Rc<Self>,
        thread: &Rc<Thread>,
        checker: &str,
        items: [&str; 2],
        then: impl FnOnce(Result<Value, String>) + 'static,
    ) {
        let (this, provider) = (Rc::downgrade(self), thread.provider);
        let conversation = thread.conversation.get_untracked();
        let fields = json!({ "checker": checker, "items": items, "conversation": conversation });
        self.engines.ask(provider, "check", fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            then(answer.map(|said| said["result"].clone()).map_err(|fault| assistant.explain(&fault, provider)));
        });
    }

    /// Write something down with everything that belongs to it, in a folder of its own.
    pub fn export(self: &Rc<Self>, provider: Provider, item: &str) {
        let this = Rc::downgrade(self);
        self.engines.ask(provider, "export", json!({ "item": item }), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            let Some(shell) = assistant.shell() else { return };
            match answer {
                Ok(said) => {
                    let location = said["result"]["location"].as_str().unwrap_or_default().to_owned();
                    shell.ask(
                        Question::new("The export is ready", "It is in a folder of its own.", "Close")
                            .or("Show in File Explorer", move |_| {
                                _ = exposition_workspace::os::reveal(Path::new(&location))
                            }),
                    );
                }
                Err(fault) => shell.trouble.set(Some(assistant.explain(&fault, provider))),
            }
        });
    }

    // Accounts

    /// Save a key. It goes to Lemma's protected storage and is kept nowhere here. `then`
    /// hears why it was not taken.
    pub fn set_key(
        self: &Rc<Self>,
        provider: Provider,
        key: String,
        workspace: Option<String>,
        then: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let (id, line) = exposition_workspace::lemma::said::command("set_key", json!({ "workspace": workspace }));
        // The key gets into no other value on its way.
        let mut whole = line.trim_end_matches('}').to_owned();
        whole.reserve_exact(key.len() * 2 + 16);
        whole.push_str(",\"key\":");
        let quoted = serde_json::to_string(&key).unwrap_or_default();
        whole.push_str(&quoted);
        whole.push('}');
        for done in [quoted, key] {
            wipe(done.into_bytes());
        }
        let this = Rc::downgrade(self);
        self.engines.ask_line(provider, "set_key", id, Line::new(whole), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            assistant.look_at_accounts(provider);
            then(assistant.about_account(answer, provider));
        });
    }

    fn about_account(&self, answer: Result<Value, Fault>, provider: Provider) -> Result<(), String> {
        match answer {
            Ok(said) => {
                self.note_accounts(provider, if said["result"].is_object() { &said["result"] } else { &said });
                Ok(())
            }
            Err(fault) if fault.code == LOST => {
                Err("Lemma ended before it had answered. What is saved is shown here.".into())
            }
            Err(fault) => Err(self.explain(&fault, provider)),
        }
    }

    /// Something about the accounts of a provider that needs nothing else.
    fn change_account(
        self: &Rc<Self>,
        provider: Provider,
        op: &'static str,
        fields: Value,
        then: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let this = Rc::downgrade(self);
        self.engines.ask(provider, op, fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            assistant.look_at_accounts(provider);
            then(assistant.about_account(answer, provider));
        });
    }

    pub fn remove_key(self: &Rc<Self>, provider: Provider, then: impl FnOnce(Result<(), String>) + 'static) {
        self.change_account(provider, "remove_key", json!({}), then);
    }

    /// Sign in with ChatGPT, in the browser. This window never sees what is said there.
    pub fn sign_in(self: &Rc<Self>, is_other: bool, then: impl FnOnce(Result<(), String>) + 'static) {
        let fields = if is_other { json!({ "other": true }) } else { json!({}) };
        let this = Rc::downgrade(self);
        self.change_account(Provider::OpenAi, "sign_in", fields, move |result| {
            // Whoever signs in to ask something means to pay with that. A key that is there
            // stays what pays until the researcher says otherwise.
            if let (Ok(()), Some(assistant)) = (&result, this.upgrade()) {
                let has_key = assistant
                    .known(Provider::OpenAi)
                    .accounts
                    .with_untracked(|all| all.as_ref().is_some_and(|all| all.key.is_ready()));
                if !has_key {
                    assistant.choices.update(|one| one.pays = Pays::Chatgpt);
                }
            }
            then(result);
        });
    }

    pub fn sign_out(self: &Rc<Self>, then: impl FnOnce(Result<(), String>) + 'static) {
        self.change_account(Provider::OpenAi, "sign_out", json!({}), then);
    }

    /// Get a tool or a package, or remove it. Only the researcher does this.
    pub fn change_tools(
        self: &Rc<Self>,
        provider: Provider,
        op: &'static str,
        fields: Value,
        then: impl FnOnce(Result<Value, String>) + 'static,
    ) {
        let this = Rc::downgrade(self);
        self.engines.ask(provider, op, fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            assistant.look_at_tools(provider);
            assistant.look_at_services(provider);
            then(answer.map_err(|fault| assistant.explain(&fault, provider)));
        });
    }
}
