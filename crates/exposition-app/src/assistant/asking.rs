//! Sending a question, adding to one, and going on with one.
//!
//! What a question is about is settled the moment it is sent: the project, what was
//! selected or where the caret was, and the state of the documents. Finding out what
//! the passage depends on takes longer and happens on another thread, for the texts as
//! they were then. It is all on record here before the question leaves.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use exposition_workspace::files;
use exposition_workspace::lemma::context::{self, Around, Orientation};
use exposition_workspace::lemma::desk::{Desk, Owner};
use exposition_workspace::lemma::papers::Given;
use exposition_workspace::lemma::receipts::{Expected, Quote, Turn, namespace};
use exposition_workspace::lemma::said::{Approval, Exchange, Limits, Stands, Wants, command};
use exposition_workspace::lemma::{Line, Provider, SEATS};
use exposition_workspace::passage::line_of;
use exposition_workspace::project::is_within;
use exposition_workspace::rehearsal::trace;
use floem::prelude::*;
use serde_json::{Value, json};

use super::bringing::told_below;
use super::choices::{self, Leave, Pays, Web, Wish};
use super::engines::{LOST, NO_ENGINE};
use super::materials::{Attached, Material};
use super::subject::Files;
use super::thread::{Asked, Grants, Notice, Origin, Passage, Thread, Waiting};
use super::{Account, Assistant, Scoped};
use crate::over::Question;
use crate::shell::Shell;

/// How many documents a question can be held to.
const MOST_EXPECTED: usize = 64;

/// How long a question waits before it is tried once more, if nobody has said anything.
const WAITING: Duration = Duration::from_secs(30);

/// What a question was asked with, for when it was refused.
#[derive(Default)]
struct Before {
    attached: Option<Passage>,
    subject: Option<Passage>,
    leave: Option<Leave>,
    /// What had not gone with a question before.
    materials: Vec<Rc<Material>>,
}

/// Where a question is asked from.
struct Standpoint {
    path: PathBuf,
    range: Range<usize>,
    is_caret: bool,
    from_page: bool,
}

/// Everything that a question is given along with its words.
#[derive(Default)]
struct Bound {
    passage: Option<Passage>,
    quote: Option<Quote>,
    selection: Option<String>,
    expects: Vec<Expected>,
    context: Option<String>,
    main: Option<String>,
    /// What was attached, with the state that it has to have.
    given: Vec<Given>,
}

impl Bound {
    /// The question as it was written, and below it where to look.
    fn prompt(&self, question: &str) -> String {
        match &self.context {
            Some(context) => format!("{question}\n\n{context}"),
            None => question.to_owned(),
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// Why nobody pays for a question with this account, and what helps.
fn unpaid(account: &Account, pays: Pays, provider: Provider) -> String {
    let who = provider.name();
    match (pays, account.state.as_str()) {
        (Pays::ApiKey, "missing") => format!("Lemma needs a way to reach {who}. Your question stays here."),
        (Pays::ApiKey, _) => "The key could not be read from the protected storage of Windows. Your question stays \
                              here."
            .into(),
        (Pays::Chatgpt, "signed_out") => "Continue with ChatGPT to ask this. Your question stays here.".into(),
        (Pays::Chatgpt, "plan_off") => "This ChatGPT account does not let its plan be used here.".into(),
        (Pays::Chatgpt, "off" | "not_in_this_build") => "Paying with a ChatGPT plan is switched off here.".into(),
        (Pays::Chatgpt, _) => "The ChatGPT sign-in could not be read. Your question stays here.".into(),
    }
}

/// What is known about a file when a question is sent.
type Known = HashMap<PathBuf, Expected>;

impl Assistant {
    /// Send what was written there. While a question is open, it follows that one.
    pub fn send_in(self: &Rc<Self>, thread: &Rc<Thread>) {
        self.submit(thread, false);
    }

    /// Add what was written to the question that is open, right away.
    pub fn send_now(self: &Rc<Self>, thread: &Rc<Thread>) {
        self.submit(thread, true);
    }

    fn submit(self: &Rc<Self>, thread: &Rc<Thread>, is_now: bool) {
        let question = thread.draft_text();
        if question.is_empty() || self.is_quitting.get() || thread.is_sending.get_untracked() {
            return;
        }
        thread.notice.set(None);
        if self.typed(thread, &question) {
            return;
        }
        self.when_paid(thread, move |assistant, thread| {
            let open = Effect::untrack(|| thread.open_question());
            // What has not begun cannot be added to. It follows that one then.
            let has_begun = |one: &Rc<Asked>| matches!(one.now.borrow().stands, Stands::Active | Stands::Paused(_));
            match open.filter(|one| is_now && has_begun(one)) {
                Some(asked) => assistant.add(thread, &asked, &question),
                None => assistant.compose(thread, &question),
            }
        });
    }

    /// The commands of the terminal that have words of their own here.
    fn typed(self: &Rc<Self>, thread: &Rc<Thread>, text: &str) -> bool {
        let Some(rest) = text.strip_prefix('/') else { return false };
        let (word, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let (rest, open) = (rest.trim(), Effect::untrack(|| thread.open_question()));
        let leave = |text: &str| thread.set_draft(text);
        match (word, open) {
            ("verify", _) if rest.is_empty() => self.review(thread),
            ("verify", _) => crate::evidence::check_again(self, thread, rest),
            ("now", _) if !rest.is_empty() => {
                leave(rest);
                self.send_now(thread);
                return true;
            }
            ("queue", _) if !rest.is_empty() => {
                leave(rest);
                self.send_in(thread);
                return true;
            }
            ("stop", Some(asked)) if rest.is_empty() => self.stop(&asked),
            ("pause", Some(asked)) if rest.is_empty() => self.pause(&asked),
            ("resume", Some(asked)) if rest.is_empty() => self.resume(&asked, None),
            ("new", _) => {
                leave("");
                self.show(thread);
                let new = self.begin(thread.project.is_some(), false);
                if !rest.is_empty() {
                    new.set_draft(rest);
                }
                return true;
            }
            _ => return false,
        }
        leave("");
        true
    }

    /// Go on once somebody can pay, or say who could.
    fn when_paid(self: &Rc<Self>, thread: &Rc<Thread>, then: impl FnOnce(&Rc<Self>, &Rc<Thread>) + 'static) {
        let (provider, pays) = (thread.provider, thread.choices.with_untracked(|one| one.pays()));
        let known = self.known(provider).accounts.get_untracked();
        if known.is_some_and(|accounts| accounts.of(pays).is_ready()) {
            return then(self, thread);
        }
        thread.is_sending.set(true);
        let (this, thread) = (Rc::downgrade(self), thread.clone());
        self.with_accounts(provider, move |accounts| {
            thread.is_sending.set(false);
            let Some(assistant) = this.upgrade() else { return };
            match accounts {
                Ok(accounts) if accounts.of(pays).is_ready() => then(&assistant, &thread),
                Ok(accounts) => {
                    thread.notice.set(Some(Notice::Connect(unpaid(accounts.of(pays), pays, provider))));
                }
                Err(fault) => thread.notice.set(Some(Notice::Trouble(assistant.explain(&fault, provider)))),
            }
        });
    }

    /// How far a question may go with the documents, by its words, by what the
    /// researcher allows, and by whether they trust the project.
    pub fn leave_for(&self, thread: &Thread, question: &str) -> Leave {
        let Some(project) = thread.project.as_ref().filter(|_| thread.with_project.get()) else { return Leave::Off };
        self.trust.track();
        let most = self.most_in(project).unwrap_or(Leave::Off);
        let is_trusted = most != Leave::Off;
        match thread.leave.get() {
            Some(leave) => leave.min(most),
            None => {
                choices::leave(choices::wish(question), thread.choices.with(|one| one.documents).min(most), is_trusted)
            }
        }
    }

    /// Whether it has to be asked first whether the project is trusted.
    fn has_to_ask_for_trust(&self, thread: &Thread, question: &str) -> bool {
        let Some(project) = thread.project.as_ref().filter(|_| thread.with_project.get_untracked()) else {
            return false;
        };
        let wants = match thread.leave.get_untracked() {
            Some(leave) => leave != Leave::Off,
            None => {
                choices::wish(question) == Wish::Change
                    && thread.choices.with_untracked(|one| one.documents != Leave::Off)
            }
        };
        wants && self.trusts(project).is_none()
    }

    /// Ask whether Lemma may change what is in a project. `then` goes on, whatever the
    /// answer is.
    pub fn ask_for_trust(self: &Rc<Self>, project: &Scoped, then: impl Fn(&Rc<Self>) + 'static) {
        let Some(shell) = self.shell() else { return };
        let then = Rc::new(then);
        let answer = |most: Leave| {
            let (this, project, then) = (Rc::downgrade(self), project.clone(), then.clone());
            move |_: &Rc<Shell>| {
                let Some(assistant) = this.upgrade() else { return };
                assistant.set_trust(&project, most);
                then(&assistant);
            }
        };
        let text = "Lemma can edit, add and move documents of this project when you ask for that. Every change is \
                    marked and can be undone, and deleting something always asks you first. Allow this only for a \
                    project whose content you trust. You can change it in the settings.";
        shell.ask(
            Question::new(format!("May Lemma change files in {}?", project.shown()), text, "Not now")
                .or("Allow changes", answer(Leave::Auto))
                .also("Ask each time", answer(Leave::Ask))
                .also("Only read", answer(Leave::Off)),
        );
    }

    fn compose(self: &Rc<Self>, thread: &Rc<Thread>, question: &str) {
        if self.has_to_ask_for_trust(thread, question) {
            let project = thread.project.clone().expect("there is one to trust");
            let thread = Rc::downgrade(thread);
            return self.ask_for_trust(&project, move |assistant| {
                if let Some(thread) = thread.upgrade() {
                    assistant.send_in(&thread);
                }
            });
        }
        let chosen = thread.choices.get_untracked();
        let web = if thread.is_public { chosen.web } else { Web::Off };
        if web != Web::Off && chosen.limits(true).dollars.is_some() {
            return thread.notice.set(Some(Notice::Uncapped));
        }
        if web == Web::Cached && thread.provider == Provider::Anthropic {
            return thread.notice.set(Some(Notice::OnlyLive));
        }
        let leave = Effect::untrack(|| self.leave_for(thread, question));
        let side = self.engines.side(thread.provider);
        let has = |name: &str| Effect::untrack(|| side.has(name));
        let project = thread.project.as_ref().filter(|_| thread.with_project.get_untracked());
        let mut grants = Grants {
            workspace: project.map(|project| (project.name.clone(), leave, self.trusts(project) == Some(true))),
            computation: chosen.programs.fields(has("acquisition")).filter(|_| has("computation")),
            helpers: if has("delegation") { chosen.helpers } else { Leave::Off },
            web,
            is_said: true,
        };
        let (this, asked_in, question) = (Rc::downgrade(self), thread.clone(), question.to_owned());
        let files = if grants.computation.is_some() { chosen.programs.inputs.clone() } else { Vec::new() };
        let sends = move |attached: Result<Attached, String>| {
            let Some(assistant) = this.upgrade() else { return };
            let attached = match attached {
                Ok(attached) => attached,
                Err(reason) => return asked_in.notice.set(Some(Notice::Trouble(reason))),
            };
            if grants.workspace.is_none() && !attached.given.is_empty() {
                // It may read what was attached, and there is nothing else there.
                let Ok((name, _)) = assistant.state.apart() else { return };
                grants.workspace = Some((name, Leave::Off, false));
            }
            let in_thread = asked_in.clone();
            assistant.bind(&asked_in, move |bound| {
                let Some(assistant) = this.upgrade() else { return };
                let bound = bound.map(|one| Bound {
                    context: told_below(attached.below(one.context), &files),
                    given: attached.given,
                    ..one
                });
                match bound {
                    Ok(bound) => assistant.dispatch(&in_thread, question, bound, grants),
                    Err(reason) => in_thread.notice.set(Some(Notice::Trouble(reason))),
                }
            });
        };
        self.bind_materials(thread, project, sends);
    }

    // What it is about

    /// The one who answers for the documents of a project.
    pub(super) fn with_desk<T>(&self, project: &Scoped, act: impl FnOnce(&mut Desk) -> T) -> Option<T> {
        let mut desks = self.desks.borrow_mut();
        let is_it = desks.get(&project.name).is_some_and(|desk| desk.root == project.root);
        if !is_it {
            desks.insert(project.name.clone(), Desk::new(self.state.clone(), &project.root).ok()?);
        }
        desks.get_mut(&project.name).map(act)
    }

    /// Settle what a question is about.
    fn bind(self: &Rc<Self>, thread: &Rc<Thread>, then: impl FnOnce(Result<Bound, String>) + 'static) {
        let Some(project) = thread.project.clone().filter(|_| thread.with_project.get_untracked()) else {
            let Some(shell) = self.shell() else { return };
            // Without a project there is nothing to follow, only a PDF to point into.
            let passage = thread.attached.get_untracked().filter(Passage::is_in_paper);
            let quote = passage
                .as_ref()
                .map(|passage| Quote { place: self.place(&shell, passage), text: passage.text.clone() });
            return then(Ok(Bound { passage, quote, ..Bound::default() }));
        };
        let Some(shell) = self.shell() else { return };
        let about = match self.about(&shell, thread) {
            Ok(about) => about,
            Err(reason) => return then(Err(reason)),
        };
        let owner = Files { shell: &shell, root: &project.root };
        let main = owner.main();
        let mut bound = Bound {
            quote: about
                .as_ref()
                .map(|(passage, _)| Quote { place: self.place(&shell, passage), text: passage.text.clone() }),
            main: main.as_deref().map(|main| super::shown(&project.root, main)),
            ..Bound::default()
        };
        let standpoint = match &about {
            Some((_, None)) => None,
            Some((passage, Some(range))) => Some(Standpoint {
                path: passage.path.clone(),
                range: range.clone(),
                is_caret: false,
                from_page: matches!(passage.origin, Origin::Page { .. }),
            }),
            // Nothing was pointed at, so it is about wherever the researcher is.
            None => Effect::untrack(|| shell.selected_in_source())
                .filter(|(file, _)| is_within(&project.root, &file.path()))
                .map(|(file, range)| Standpoint {
                    path: file.path(),
                    range: range.end..range.end,
                    is_caret: true,
                    from_page: false,
                }),
        };
        let generated = about
            .as_ref()
            .filter(|(passage, range)| range.is_none() && !passage.is_in_paper())
            .map(|(passage, _)| passage.text.clone());
        bound.passage = about.map(|(passage, range)| match (range, shell.open_file(&passage.path)) {
            // From here on it is followed in the source.
            (Some(range), Some(file)) => Passage {
                range: Some(range),
                origin: Origin::Source { document: file.document_id.clone(), revision: file.revision.get_untracked() },
                ..passage
            },
            _ => passage,
        });

        // Every open document counts as it is at this moment.
        let on_screen = Self::on_screen(&shell);
        let noted = self.with_desk(&project, |desk| {
            let known: Known = on_screen
                .keys()
                .filter(|path| is_within(&project.root, path))
                .filter_map(|path| Some((path.clone(), desk.expected(&owner, path)?)))
                .collect();
            let selected = standpoint.as_ref().and_then(|at| desk.select(&owner, &at.path, at.range.clone()));
            (known, selected)
        });
        let Some((known, selected)) = noted else {
            return then(Err("The record of this project cannot be read right now. Nothing was sent.".into()));
        };
        if standpoint.as_ref().is_some_and(|at| !at.is_caret) && selected.is_none() {
            return then(Err(
                "That passage is in a file that cannot be read right now. Look at the file first: it may \
                             have changed on disk as well."
                    .into(),
            ));
        }
        bound.selection = selected.as_ref().map(|one| one.name.clone());
        let unsaved: Vec<PathBuf> = on_screen
            .keys()
            .filter(|path| shell.open_file(path).is_some_and(|file| !file.is_saved()))
            .cloned()
            .collect();

        thread.is_sending.set(true);
        let (this, sending) = (Rc::downgrade(self), thread.is_sending);
        let root = project.root.clone();
        let place = standpoint.as_ref().map(|at| (at.path.clone(), at.range.clone()));
        let found = self.scope.create_sender({
            let main = main.clone();
            move |(around, lines): (Around, (u32, u32))| {
                sending.set(false);
                let Some(assistant) = this.upgrade() else { return };
                let at = standpoint.as_ref().map(|at| Orientation {
                    path: &at.path,
                    lines,
                    is_caret: at.is_caret,
                    from_page: at.from_page,
                    main: main.as_deref(),
                    unsaved,
                });
                assistant.tell_places(&project, &mut bound, at, &around, &known, generated);
                then(Ok(bound));
            }
        });
        std::thread::spawn(move || {
            let Some((path, range)) = place else { return found((Around::default(), (1, 1))) };
            let files = context::sources(&root, main.as_deref(), &on_screen);
            let text =
                files.iter().find(|file| crate::reader::is_same(&file.path, &path)).map(|file| file.text.to_string());
            let text = text
                .or_else(|| on_screen.get(&path).cloned())
                .or_else(|| files::load(&path).ok().map(|file| file.text))
                .unwrap_or_default();
            let lines = (line_of(&text, range.start), line_of(&text, range.end));
            found((context::around(&files, &path, range), lines));
        });
    }

    /// Put into words where to look, and hold the question to those documents.
    fn tell_places(
        &self,
        project: &Scoped,
        bound: &mut Bound,
        at: Option<Orientation>,
        around: &Around,
        known: &Known,
        generated: Option<String>,
    ) {
        let Some(shell) = self.shell() else { return };
        let owner = Files { shell: &shell, root: &project.root };
        self.with_desk(project, |desk| {
            if let Some(at) = &at {
                let name = |path: &Path| Some((desk.document(path)?, super::shown(&project.root, path)));
                bound.context = Some(context::told(at, around, &name));
                let asked = around.statement.iter().chain(&around.places).map(|found| found.path.clone());
                let mut paths = vec![at.path.to_path_buf()];
                paths.extend(asked);
                for path in paths {
                    let is_known = |one: &Expected| bound.expects.iter().any(|known| known.document == one.document);
                    let held = known.iter().find(|(known, _)| crate::reader::is_same(known, &path));
                    let expected = held.map(|(_, one)| one.clone()).or_else(|| desk.expected(&owner, &path));
                    if let Some(expected) = expected.filter(|one| !is_known(one) && bound.expects.len() < MOST_EXPECTED)
                    {
                        bound.expects.push(expected);
                    }
                }
            }
        });
        if let Some(generated) = generated {
            bound.context = Some(format!(
                "{}\n- Selected on the page: “{generated}”. The typesetting made this text. It is in no source, so \
                 nobody can say here which place it stands for.",
                context::HEADING
            ));
        }
    }

    // Sending

    fn dispatch(self: &Rc<Self>, thread: &Rc<Thread>, question: String, bound: Bound, grants: Grants) {
        let chosen = thread.choices.get_untracked();
        let conversation = thread.conversation.get_untracked();
        let follows = conversation.is_some() && Effect::untrack(|| thread.open_question()).is_some();
        let has = |name: &str| Effect::untrack(|| self.engines.side(thread.provider).has(name));
        let prompt = bound.prompt(&question);
        let limits = chosen.limits(has("unlimited_requests"));
        let mut fields = json!({
            "prompt": prompt, "conversation": conversation, "persist": chosen.persist,
            "payer": thread.agreed.take(), "effort": chosen.effort,
        });
        if limits != Limits::default() {
            fields["limits"] = json!(limits);
        }
        if !follows {
            fields["auth"] = chosen.pays().word().into();
            // A conversation keeps its model.
            if conversation.is_none() {
                fields["model"] = json!(chosen.model());
            }
        }
        say_grants(&mut fields, &grants);
        if has("binding") && grants.workspace.is_some() {
            fields["selection"] = json!(bound.selection);
            if !bound.expects.is_empty() {
                fields["expects"] = json!(bound.expects);
            }
        }
        self.submit_as(if follows { "queue" } else { "start" }, thread, question, bound, grants, prompt, fields);
    }

    /// Put a question on record and send it.
    #[expect(clippy::too_many_arguments)]
    fn submit_as(
        self: &Rc<Self>,
        op: &'static str,
        thread: &Rc<Thread>,
        question: String,
        bound: Bound,
        grants: Grants,
        prompt: String,
        fields: Value,
    ) {
        let (id, line) = command(op, fields);
        let is_it = |one: &&Scoped| grants.workspace.as_ref().is_some_and(|(name, ..)| *name == one.name);
        let project = thread.project.as_ref().filter(is_it);
        let turn = Turn {
            command: id.clone(),
            engine: namespace(thread.provider),
            run: None,
            conversation: thread.conversation.get_untracked(),
            project: project.map(|one| one.name.clone()),
            root: project.map(|one| one.root.clone()),
            main: bound.main.clone(),
            selection: bound.selection.clone(),
            expects: bound.expects.clone(),
            quote: bound.quote.clone(),
            asked: question.clone(),
            context: bound.context.clone(),
            is_public: thread.is_public,
            given: bound.given.clone(),
            sent: now(),
        };
        if let Err(error) = self.state.add_turn(&turn) {
            let reason = format!("The question could not be put on record, so nothing was sent. {error}");
            return thread.notice.set(Some(Notice::Trouble(reason)));
        }
        let mut sent = Exchange::sent(prompt, turn.conversation.clone().unwrap_or_default());
        if op == "queue" {
            sent.stands = Stands::Queued;
        }
        let asked = Asked::new(self.scope, thread.provider, question.clone(), bound.quote.clone(), sent);
        asked.command.replace(id.clone());
        asked.turn.replace(Some(turn));
        asked.grants.replace(grants);
        asked.line.replace(Some((op, line)));
        asked.seat.set(self.seat_for(thread));
        thread.add(asked.clone());
        if thread.draft_text() == question {
            thread.set_draft("");
        }
        let before = Before {
            attached: thread.attached.get_untracked(),
            subject: thread.subject.get_untracked(),
            leave: thread.leave.get_untracked(),
            materials: thread
                .materials
                .get_untracked()
                .into_iter()
                .filter(|one| !one.is_sent.get_untracked())
                .collect(),
        };
        before.materials.iter().for_each(|one| one.is_sent.set(true));
        thread.removed.set(None);
        thread.attached.set(None);
        thread.subject.set(bound.passage.filter(|passage| passage.range.is_some()));
        thread.leave.set(None);
        trace("question sent", &id);
        // What was marked on the page stands above the question now.
        if let Some(session) = self.shell().and_then(|shell| shell.session.get_untracked()) {
            session.viewer.clear_selection();
        }
        self.deliver(thread, &asked, before);
    }

    /// Send a question that is on record. Sent again under its name, it is asked once.
    fn deliver(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>, before: Before) {
        let Some((op, line)) = asked.line.borrow().clone() else { return };
        let id = asked.command.borrow().clone();
        self.unnamed.set(self.unnamed.get() + 1);
        let (this, thread, asked) = (Rc::downgrade(self), thread.clone(), asked.clone());
        self.engines.ask_line(asked.lane(), op, id.clone(), Line::new(line), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            match answer {
                Ok(said) => {
                    asked.is_unsure.set(false);
                    asked.trouble.set(None);
                    asked.take(&said);
                    let (run, conversation) = (asked.run(), asked.now.borrow().conversation.clone());
                    if let Ok(Some(turn)) = assistant.state.name_turn(&id, &run, &conversation) {
                        asked.turn.replace(Some(turn));
                    }
                    if thread.conversation.get_untracked().is_none() {
                        thread.conversation.set(Some(conversation));
                        thread.title.set(title(&asked.question));
                    }
                    asked.show();
                    trace("question accepted", &run);
                    assistant.named();
                    // It was known already, so its events are not on their way. Whether it
                    // has ended is said only then.
                    let is_known = said["event"] == "ack" || said["state"].is_string();
                    let has_begun = said["state"].as_str().is_some_and(|state| state != "queued");
                    if is_known && (op == "start" || has_begun) {
                        assistant.catch_up(&asked);
                    }
                }
                Err(fault) if fault.code == LOST => {
                    // It may have begun. Nobody asks it a second time under another name.
                    asked.is_unsure.set(true);
                    asked
                        .trouble
                        .set(Some("Lemma ended before it confirmed this question, so it may have begun.".into()));
                    assistant.named();
                }
                // Another window has a question there. Nothing has begun, so the next one is asked.
                Err(fault) if fault.code == "busy" && op == "start" && asked.seat.get() + 1 < SEATS => {
                    asked.seat.set(asked.seat.get() + 1);
                    assistant.named();
                    assistant.deliver(&thread, &asked, before);
                }
                Err(fault) => {
                    thread.remove(asked.number);
                    before.materials.iter().for_each(|one| one.is_sent.set(false));
                    if let Err(error) = assistant.state.drop_turn(&id) {
                        eprintln!("A question that was not asked stays on record: {error}");
                    }
                    let draft = thread.draft_text();
                    let is_back = draft.is_empty();
                    if is_back {
                        thread.set_draft(&asked.question);
                        thread.attached.set(before.attached.clone());
                        thread.subject.set(before.subject.clone());
                        thread.leave.set(before.leave);
                    } else {
                        // Somebody writes the next one already. Neither of them is lost.
                        thread.set_draft(&format!("{}\n{draft}", asked.question));
                    }
                    thread.notice.set(Some(match fault.code.as_str() {
                        "busy" if is_back => {
                            assistant.wait(&thread);
                            Notice::Waiting(Box::new(Waiting {
                                question: asked.question.clone(),
                                attached: before.attached,
                                subject: before.subject,
                                materials: before.materials.iter().map(|one| one.number).collect(),
                            }))
                        }
                        "payer_changed" => Notice::Payer,
                        "web_uncapped" => Notice::Uncapped,
                        "web_not_cached" => Notice::OnlyLive,
                        NO_ENGINE => Notice::Trouble(fault.detail.clone()),
                        "api_key_required" | "signed_out" | "auth_not_allowed" | "plan_off" => {
                            assistant.look_at_accounts(asked.provider);
                            Notice::Connect(assistant.explain(&fault, asked.provider))
                        }
                        _ => Notice::Trouble(assistant.explain(&fault, asked.provider)),
                    }));
                    assistant.named();
                }
            }
        });
    }

    /// Ask Lemma what became of a question that it has not confirmed.
    pub fn confirm(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>) {
        asked.trouble.set(None);
        self.deliver(thread, asked, Before::default());
    }

    /// Look once more after a while, in case nobody says that Lemma is free.
    fn wait(self: &Rc<Self>, thread: &Rc<Thread>) {
        let (this, thread) = (Rc::downgrade(self), thread.clone());
        Timer::after(WAITING, move || {
            if let Some(assistant) = this.upgrade() {
                assistant.go_on(&thread);
            }
        });
    }

    /// Send the questions that have waited until Lemma is free.
    pub(super) fn send_what_waits(self: &Rc<Self>, provider: Provider) {
        for thread in self.threads.get_untracked() {
            if thread.provider == provider {
                self.go_on(&thread);
            }
        }
    }

    fn go_on(self: &Rc<Self>, thread: &Rc<Thread>) {
        let Some(Notice::Waiting(waiting)) = thread.notice.get_untracked() else { return };
        let same = |one: &Option<Passage>, other: &Option<Passage>| match (one, other) {
            (Some(one), Some(other)) => one.path == other.path && one.text == other.text,
            (one, other) => one.is_none() && other.is_none(),
        };
        let unsent = thread.materials.get_untracked().into_iter().filter(|one| !one.is_sent.get_untracked());
        let is_same = unsent.map(|one| one.number).eq(waiting.materials.iter().copied())
            && thread.draft_text() == waiting.question
            && same(&thread.attached.get_untracked(), &waiting.attached)
            && same(&thread.subject.get_untracked(), &waiting.subject);
        if is_same {
            return self.send_in(thread);
        }
        let words = "Lemma is free again. Your question has changed since, so it was not sent by itself.";
        thread.notice.set(Some(Notice::Trouble(words.into())));
    }

    /// The researcher agrees that the account that is there now pays from here on, and
    /// sees what was said so far. The question goes out with the name of that account.
    pub fn agree_to_payer(self: &Rc<Self>, thread: &Rc<Thread>) {
        let (this, thread) = (Rc::downgrade(self), thread.clone());
        let pays = thread.choices.with_untracked(|one| one.pays());
        // It may be another one by now than the one that was shown.
        let shown = self.known(thread.provider).accounts.get_untracked().and_then(|all| all.of(pays).payer.clone());
        self.with_accounts(thread.provider, move |accounts| {
            let Some(assistant) = this.upgrade() else { return };
            let payer = accounts.ok().and_then(|all| all.of(pays).payer.clone());
            if payer.is_none() || payer != shown {
                return thread.notice.set(Some(Notice::Payer));
            }
            thread.agreed.replace(payer);
            thread.notice.set(None);
            assistant.send_in(&thread);
        });
    }

    /// Look something up in public without a limit in dollars, which nobody could keep.
    pub fn search_without_cap(self: &Rc<Self>, thread: &Rc<Thread>) {
        thread.choices.update(|one| one.dollars = choices::Dollars::Without);
        thread.notice.set(None);
        self.send_in(thread);
    }

    /// Search live pages in this conversation, for a provider that has no others.
    pub fn search_live(self: &Rc<Self>, thread: &Rc<Thread>) {
        thread.choices.update(|one| one.web = Web::Live);
        thread.notice.set(None);
        self.send_in(thread);
    }

    // Adding to one

    /// Add something to a question that is open. If it waits, it goes on with that.
    fn add(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>, text: &str) {
        let has_new = thread.materials.with_untracked(|all| all.iter().any(|one| !one.is_sent.get_untracked()));
        let is_in_paper = thread.attached.with_untracked(|one| one.as_ref().is_some_and(Passage::is_in_paper));
        if !has_new && !is_in_paper {
            return self.add_with(thread, asked, text, Attached::default());
        }
        if asked.grants.borrow().workspace.is_none() {
            let words = "The question that is open was asked without any files, and it cannot get some now. Send this as \
                         the next question instead (Enter).";
            return thread.notice.set(Some(Notice::Trouble(words.into())));
        }
        let project = self.project_asked_about(asked);
        let (this, in_thread, one, text) = (Rc::downgrade(self), thread.clone(), asked.clone(), text.to_owned());
        self.bind_materials(thread, project.as_ref(), move |attached| {
            let Some(assistant) = this.upgrade() else { return };
            match attached {
                Ok(attached) => assistant.add_with(&in_thread, &one, &text, attached),
                Err(reason) => in_thread.notice.set(Some(Notice::Trouble(reason))),
            }
        });
    }

    fn add_with(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>, text: &str, attached: Attached) {
        let inputs = thread.choices.with_untracked(|one| one.programs.clone());
        let new: Vec<Rc<Material>> =
            thread.materials.get_untracked().into_iter().filter(|one| !one.is_sent.get_untracked()).collect();
        let has_inputs = new.iter().any(|one| one.inputs.with_untracked(|inputs| !inputs.is_empty()));
        let is_pointing = thread.attached.with_untracked(Option::is_some);
        let has_project = asked.grants.borrow().workspace.is_some();
        let is_in_paper = thread.attached.with_untracked(|one| one.as_ref().is_some_and(Passage::is_in_paper));
        let (this, one, thread_then, text) = (Rc::downgrade(self), asked.clone(), thread.clone(), text.to_owned());
        let send = move |bound: Result<Bound, String>| {
            let Some(assistant) = this.upgrade() else { return };
            let bound = match bound {
                Ok(bound) => bound,
                Err(reason) => return thread_then.notice.set(Some(Notice::Trouble(reason))),
            };
            if thread_then.draft_text() == text {
                thread_then.set_draft("");
            }
            if bound.passage.is_some() {
                thread_then.subject.set(bound.passage.clone().filter(|passage| passage.range.is_some()));
                thread_then.attached.set(None);
            }
            let waits = matches!(one.now.borrow().stands, Stands::Paused(_));
            // One that waits hears of another passage when it goes on.
            let selection = bound.selection.clone().filter(|_| !waits);
            let files: &[_] = if has_inputs { &inputs.inputs } else { &[] };
            let bound = Bound { context: told_below(attached.below(bound.context), files), ..bound };
            let fields = json!({ "prompt": bound.prompt(&text), "selection": selection });
            if !attached.given.is_empty() {
                // They can be asked for before this is confirmed.
                assistant.rebind(&one, |turn| turn.given.clone_from(&attached.given));
            }
            if has_inputs && one.grants.borrow().computation.is_some() {
                assistant.set_programs(&one, &inputs);
            }
            new.iter().for_each(|one| one.is_sent.set(true));
            one.adding.set(Some(text));
            let again = one.clone();
            assistant.act(&one, "steer", fields, "Adding that…", move |assistant, _| {
                again.acting.set(None);
                if bound.selection.is_some() {
                    assistant.rebind(&again, |turn| turn.selection = bound.selection);
                }
                // What was agreed to before was about the question as it was.
                again.approved.borrow_mut().clear();
                if waits {
                    assistant.resume(&again, None);
                }
            });
        };
        if is_pointing && (has_project || is_in_paper) { self.bind(thread, send) } else { send(Ok(Bound::default())) }
    }

    // Going on

    /// What a question may do when it goes on. That was said for an earlier session, so
    /// it is said again, and never more than is allowed now.
    pub(super) fn grants_now(&self, asked: &Asked) -> Grants {
        let known = asked.grants.borrow().clone();
        let said = asked.now.borrow().settings.clone().unwrap_or_default();
        let turn = asked.turn.borrow();
        let project = turn.as_ref().and_then(|turn| {
            let (name, root) = (turn.project.clone()?, turn.root.clone()?);
            Some(Scoped { name, root })
        });
        let has_files = turn.as_ref().is_some_and(|turn| !turn.given.is_empty());
        let workspace = known.workspace.or_else(|| {
            if project.is_none() && has_files {
                return Some((self.state.apart().ok()?.0, Leave::Off, false));
            }
            let project = project.as_ref()?;
            let leave = match said.workspace.as_ref()?.permission.as_str() {
                "auto" => Leave::Auto,
                "ask" => Leave::Ask,
                _ => Leave::Off,
            };
            Some((project.name.clone(), leave, false))
        });
        let workspace = workspace.map(|(name, leave, _)| {
            let most = project.as_ref().and_then(|project| self.most_in(project)).unwrap_or(Leave::Off);
            (name, leave.min(most), most != Leave::Off)
        });
        if known.is_said {
            return Grants { workspace, ..known };
        }
        let choices = self.choices_of(asked);
        let has = |one: &Value| one["permission"] != "read_only";
        Grants {
            workspace,
            computation: choices
                .programs
                .fields(self.asks_to_download(asked.provider))
                .filter(|_| said.computation.as_ref().is_some_and(has)),
            // Never more than the question had.
            helpers: match said.delegation.as_deref() {
                Some("ask") => Leave::Ask,
                Some("auto") => choices.helpers.max(Leave::Ask),
                _ => Leave::Off,
            },
            web: match said.web.as_str() {
                "cached" => Web::Cached,
                "live" => Web::Live,
                _ => Web::Off,
            },
            is_said: true,
        }
    }

    /// Go on with a question that waits. `more` is added to what it may use.
    pub fn resume(self: &Rc<Self>, asked: &Rc<Asked>, more: Option<Limits>) {
        if is_about_changed_text(asked) {
            return self.review_changes(asked);
        }
        self.resume_with(asked, more, None);
    }

    fn resume_with(self: &Rc<Self>, asked: &Rc<Asked>, more: Option<Limits>, expects: Option<Vec<Expected>>) {
        let grants = self.grants_now(asked);
        let mut fields = json!({});
        say_grants(&mut fields, &grants);
        if let Some(more) = more {
            fields["limits"] = json!(more);
        }
        if let Some(expects) = expects.filter(|all| !all.is_empty()) {
            fields["expects"] = json!(expects);
        }
        if grants.workspace.is_some() {
            fields["selection"] = json!(asked.turn.borrow().as_ref().and_then(|turn| turn.selection.clone()));
        }
        asked.grants.replace(grants);
        // An approval ends with a plain resume.
        asked.approved.borrow_mut().clear();
        self.act(asked, "resume", fields, "Going on…", |_, _| {});
    }

    /// Put on record that a question is about something else from now on.
    fn rebind(&self, asked: &Asked, change: impl FnOnce(&mut Turn)) {
        if let Some(turn) = &mut *asked.turn.borrow_mut() {
            change(turn);
            let _ = self.state.add_turn(turn);
        }
    }

    /// The documents are not as they were when the question was asked. Show what it would
    /// be about now, and go on only if that is meant.
    fn review_changes(self: &Rc<Self>, asked: &Rc<Asked>) {
        let Some(shell) = self.shell() else { return };
        let turn = asked.turn.borrow().clone();
        let Some((turn, project)) = turn.and_then(|turn| {
            let project = Scoped { name: turn.project.clone()?, root: turn.root.clone()? };
            Some((turn, project))
        }) else {
            return self.resume_with(asked, None, None);
        };
        let owner = Files { shell: &shell, root: &project.root };
        let changed: Vec<String> =
            asked.now.borrow().changed.iter().filter_map(|one| self.name_of(&project, one)).collect();
        let passage = turn.selection.as_ref().and_then(|name| {
            let known = self.state.selection(&project.name, name).ok()??;
            let path = self.path_of(&project, &known.document)?;
            let range = self.with_desk(&project, |desk| desk.follow(&owner, &known)).flatten()?;
            let text = shell.open_file(&path).map(|file| file.text());
            let text = text.or_else(|| files::load(&path).ok().map(|file| file.text))?;
            Some((path, range.clone(), text.get(range)?.to_owned()))
        });
        let names = match changed.as_slice() {
            [] => "The documents have".to_owned(),
            [only] => format!("{only} has"),
            several => format!("{} have", several.join(", ")),
        };
        let text = format!(
            "{names} changed since you asked, so nothing was sent. Lemma can answer about the text as it is now."
        );
        let mut question = Question::new("The text has changed", text, "Not now");
        if let Some((.., text)) = passage.as_ref().filter(|(_, range, _)| !range.is_empty()) {
            question = question.quoting("What you asked about, as it is now", text);
        }
        let (this, one) = (Rc::downgrade(self), asked.clone());
        shell.ask(question.or("Ask about the text as it is now", move |shell: &Rc<Shell>| {
            let Some(assistant) = this.upgrade() else { return };
            let owner = Files { shell, root: &project.root };
            let paths: Vec<PathBuf> =
                turn.expects.iter().filter_map(|one| assistant.path_of(&project, &one.document)).collect();
            let bound = assistant.with_desk(&project, |desk| {
                let expects: Vec<Expected> = paths.iter().filter_map(|path| desk.expected(&owner, path)).collect();
                let selected =
                    passage.as_ref().and_then(|(path, range, _)| desk.select(&owner, path, range.clone()));
                (expects, selected)
            });
            let Some((expects, selected)) = bound else { return };
            // What was quoted stays with the question, as what it was asked about then.
            assistant.rebind(&one, |turn| {
                turn.expects = expects.clone();
                turn.selection = selected.as_ref().map(|one| one.name.clone());
            });
            let Some(selected) = selected else { return assistant.resume_with(&one, None, Some(expects)) };
            // The model is told, since it was given the place of the passage as it was.
            let prompt = format!(
                "The text has changed since I asked. Please answer about it as it is now.\n\n{}\n- “This” is now at line \
                 {} of document {}. read_selection returns it. Any place that was named before may be wrong.",
                context::HEADING, selected.line, selected.document
            );
            let again = one.clone();
            assistant.act(&one, "steer", json!({ "prompt": prompt }),  "Adding that…", move |assistant, _| {
                assistant.resume_with(&again, None, Some(expects));
            });
        }));
    }

    // Yes and no

    /// Answer what Lemma wants to do.
    pub fn answer(self: &Rc<Self>, asked: &Rc<Asked>, approval: &Approval, is_yes: bool) {
        let grants = self.grants_now(asked);
        let is_trusted = grants.workspace.as_ref().is_some_and(|(.., is_trusted)| *is_trusted);
        if approval.kind == Wants::Documents && is_yes && !is_trusted {
            let turn = asked.turn.borrow().clone();
            let Some((name, root)) = turn.and_then(|turn| Some((turn.project?, turn.root?))) else { return };
            let (one, approval) = (asked.clone(), approval.clone());
            return self.ask_for_trust(&Scoped { name, root }, move |assistant| {
                if assistant.grants_now(&one).workspace.is_some_and(|(.., is_trusted)| is_trusted) {
                    assistant.answer(&one, &approval, true);
                }
            });
        }
        let mut fields = json!({ "approval": approval.name });
        if is_trusted {
            fields["trusted"] = true.into();
        }
        fields["computation"] = json!(grants.computation);
        if grants.workspace.is_some() {
            fields["selection"] = json!(asked.turn.borrow().as_ref().and_then(|turn| turn.selection.clone()));
        }
        if grants.helpers != Leave::Off {
            fields["delegation"] = grants.helpers.word().into();
        }
        asked.grants.replace(grants);
        if is_yes {
            // The request can be faster than the answer to this.
            asked.approved.borrow_mut().insert(approval.name.clone());
        }
        let (op, doing) = if is_yes { ("approve", "Allowing that…") } else { ("reject", "Declining that…") };
        self.act(asked, op, fields, doing, |_, _| {});
    }

    /// Change how far a question may go with the documents from now on.
    pub fn set_leave(self: &Rc<Self>, asked: &Rc<Asked>, leave: Leave) {
        let grants = self.grants_now(asked);
        let Some((name, _, is_trusted)) = grants.workspace.clone() else { return };
        if leave != Leave::Off && !is_trusted {
            return;
        }
        let most = self.project_asked_about(asked).and_then(|project| self.most_in(&project));
        let leave = leave.min(most.unwrap_or(Leave::Off));
        let before = asked.grants.borrow().workspace.clone();
        // Less counts at once, whatever becomes of the command.
        if before.as_ref().is_none_or(|(_, before, _)| leave < *before) {
            asked.grants.borrow_mut().workspace = Some((name.clone(), leave, is_trusted));
        }
        let fields = json!({ "permission": leave.permission(), "trusted": is_trusted.then_some(true) });
        let one = asked.clone();
        self.act(asked, "set_permission", fields, "Changing that…", move |_, _| {
            one.grants.borrow_mut().workspace = Some((name, leave, is_trusted));
        });
    }

    // A review

    /// Have somebody look for errors in the last answer. That is a question with costs of
    /// its own.
    pub fn review(self: &Rc<Self>, thread: &Rc<Thread>) {
        let Some(conversation) = thread.conversation.get_untracked() else {
            return thread.notice.set(Some(Notice::Trouble("There is no answer to review yet.".into())));
        };
        if !Effect::untrack(|| self.engines.side(thread.provider).has("delegation")) {
            return thread
                .notice
                .set(Some(Notice::Trouble("This Lemma has nobody who could review an answer.".into())));
        }
        self.when_paid(thread, move |assistant, thread| {
            let chosen = thread.choices.get_untracked();
            let has = |name: &str| Effect::untrack(|| assistant.engines.side(thread.provider).has(name));
            // It looks. Whatever it finds, it changes nothing.
            let project = thread.project.as_ref().filter(|_| thread.with_project.get_untracked());
            let grants = Grants {
                workspace: project.map(|one| (one.name.clone(), Leave::Off, assistant.trusts(one) == Some(true))),
                computation: chosen.programs.fields(has("acquisition")).filter(|_| has("computation")),
                helpers: Leave::Off,
                web: Web::Off,
                is_said: true,
            };
            let mut fields =
                json!({ "conversation": conversation, "effort": chosen.effort, "auth": chosen.pays().word() });
            let limits = choices::Choices { persist: true, ..chosen }.limits(has("unlimited_requests"));
            fields["limits"] = json!(limits);
            say_grants(&mut fields, &grants);
            let question = "Look for errors in the last answer.".to_owned();
            assistant.submit_as("review", thread, question.clone(), Bound::default(), grants, question, fields);
        });
    }
}

/// Whether the documents have to be looked at before a question goes on.
fn is_about_changed_text(asked: &Asked) -> bool {
    matches!(&asked.now.borrow().stands, Stands::Paused(end) if end.code == "input_changed")
}

/// Say what a question may do, and nothing that it may not.
fn say_grants(fields: &mut Value, grants: &Grants) {
    if let Some((project, leave, is_trusted)) = &grants.workspace {
        fields["workspace"] = json!({ "project": project, "permission": leave.permission(), "trusted": is_trusted });
    }
    if let Some(computation) = &grants.computation {
        fields["computation"] = computation.clone();
    }
    if grants.helpers != Leave::Off {
        fields["delegation"] = grants.helpers.word().into();
    }
    if grants.web != Web::Off {
        fields["web"] = grants.web.word().into();
    }
}

/// What a conversation is called after its first question.
pub(super) fn title(question: &str) -> String {
    let line = question.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
    let short: String = line.chars().take(80).collect();
    if short.len() < line.len() { format!("{}…", short.trim_end()) } else { short }
}
