//! Lemma in this window: its conversations, what each provider has to offer, and what
//! comes from it.
//!
//! Lemma works in another process and keeps the conversations there. This side puts a
//! question together from what the researcher has before them, answers what Lemma asks
//! about the project, and shows how each question stands. What a question was about,
//! and what became of every change, is written down here before anything is sent or
//! done, so neither depends on a window.

pub mod asking;
pub mod bringing;
pub mod choices;
pub mod engines;
mod keeping;
pub mod making;
pub mod materials;
pub mod pages;
pub mod records;
pub mod service;
pub mod subject;
pub mod thread;
pub mod undoing;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::lemma::desk::Desk;
use exposition_workspace::lemma::papers::Papers;
use exposition_workspace::lemma::receipts::namespace;
use exposition_workspace::lemma::said::{Deed, Exchange, Part, Stands, Took};
use exposition_workspace::lemma::{Engine, Gone, Lane, Provider, SEATS};
use exposition_workspace::rehearsal::trace;
use exposition_workspace::state::State;
use exposition_workspace::wire::ToDesktop;
use floem::prelude::*;
use floem::reactive::Trigger;
use serde_json::{Value, json};
use xvc_core::{Dock, Target};

use crate::link::{Link, News};
use crate::preferences::Preferences;
use crate::shell::Shell;
use choices::{Choices, Pays};
use engines::{Engines, Fault};
use service::Flight;
use thread::{Asked, Notice, Origin, Passage, Scoped, Thread};

/// A part of an answer that takes the place of the conversation for a while.
#[derive(Clone)]
pub struct Enlarged(pub Rc<dyn Fn() -> floem::AnyView>);

/// Text that arrives is shown this often and no oftener.
const PAINT: Duration = Duration::from_millis(33);

/// Somebody who can pay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub state: String,
    pub payer: Option<String>,
    /// What tells a person which account it is, mostly hidden.
    pub label: Option<String>,
    pub code: Option<String>,
}

impl Account {
    fn read(said: &Value) -> Self {
        let word = |name: &str| said[name].as_str().map(str::to_owned);
        Self {
            state: word("state").unwrap_or_default(),
            payer: word("payer"),
            label: word("label"),
            code: word("code"),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.state == "ready"
    }
}

/// The accounts of one provider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accounts {
    pub methods: Vec<String>,
    pub key: Account,
    pub plan: Account,
}

impl Accounts {
    fn read(said: &Value) -> Self {
        let methods = said["methods"].as_array().into_iter().flatten();
        Self {
            methods: methods.filter_map(|one| one.as_str().map(str::to_owned)).collect(),
            key: Account::read(&said["accounts"]["api_key"]),
            plan: Account::read(&said["accounts"]["chatgpt"]),
        }
    }

    pub fn of(&self, pays: Pays) -> &Account {
        match pays {
            Pays::ApiKey => &self.key,
            Pays::Chatgpt => &self.plan,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Model {
    pub model: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub persist: bool,
    #[serde(default)]
    pub web: Vec<String>,
}

/// A saved conversation, as Lemma lists it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Listed {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub payer: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// What the Lemma of one provider has said about itself.
pub struct Known {
    pub provider: Provider,
    pub accounts: RwSignal<Option<Accounts>>,
    pub models: RwSignal<Rc<Vec<Model>>>,
    pub services: RwSignal<Option<Value>>,
    pub tools: RwSignal<Option<Value>>,
    pub listed: RwSignal<Rc<Vec<Listed>>>,
    pub has_more: RwSignal<bool>,
}

pub struct Assistant {
    pub state: Arc<State>,
    pub scope: Scope,
    pub engines: Engines,
    known: [Known; 2],
    shell: RefCell<Weak<Shell>>,
    preferences: Rc<Preferences>,
    /// How questions are asked unless one says otherwise.
    pub choices: RwSignal<Choices>,
    /// Those that are open in this window.
    pub threads: RwSignal<Vec<Rc<Thread>>>,
    pub current: RwSignal<Rc<Thread>>,
    /// Where those are that are in view. The tab of each has its number.
    pub dock: Dock,
    /// The keys of all conversations that this window has had, and what it wrote down last.
    met: RefCell<HashSet<String>>,
    last_note: RefCell<String>,
    /// A project was shown, or none.
    is_following: Cell<bool>,
    /// The project whose conversations are shown.
    pub project: RwSignal<Option<Scoped>>,
    /// Counts what changes about trust, which is kept elsewhere.
    pub trust: Trigger,
    desks: RefCell<HashMap<String, Desk>>,
    /// What was read of the papers so far.
    pub papers: Arc<Papers>,
    flying: RefCell<Vec<Flight>>,
    /// So many requests have come.
    flown: Cell<u64>,
    /// Events of questions whose names nobody has said yet.
    strays: RefCell<Vec<(Lane, Value)>>,
    /// Who works on what was begun without this window.
    works: RefCell<HashMap<(Provider, String), u8>>,
    /// How many questions wait for a name.
    unnamed: Cell<usize>,
    unshown: RefCell<Vec<Rc<Asked>>>,
    is_painting: Cell<bool>,
    /// The researcher quit from the tray.
    pub quit_asked: Trigger,
    is_quitting: Cell<bool>,
    builds: RefCell<Vec<making::Made>>,
    /// The last conversation of the last page that was listed, for each provider.
    page_ends: RefCell<Vec<(Provider, String)>>,
}

impl Assistant {
    pub fn new(state: Arc<State>, scope: Scope, preferences: Rc<Preferences>) -> Rc<Self> {
        let choices: Choices = preferences.lemma();
        let known = |provider| Known {
            provider,
            accounts: scope.create_rw_signal(None),
            models: scope.create_rw_signal(Rc::default()),
            services: scope.create_rw_signal(None),
            tools: scope.create_rw_signal(None),
            listed: scope.create_rw_signal(Rc::default()),
            has_more: scope.create_rw_signal(false),
        };
        let first = Thread::new(scope, None, false, None, choices.clone());
        let dock = Dock::new(scope, crate::talks::RULES);
        let only = dock.layout.with_untracked(|layout| layout.in_use().key);
        dock.add(first.number, Target::In(only, 0), true);
        let assistant = Rc::new_cyclic(|this: &Weak<Self>| {
            let hear = this.clone();
            let link = Link::new(state.clone(), scope, move |news| {
                if let Some(assistant) = hear.upgrade() {
                    assistant.hear(news);
                }
            });
            Self {
                engines: Engines::new(link, scope, choices.with_plan),
                state,
                scope,
                known: Provider::ALL.map(known),
                shell: RefCell::default(),
                preferences,
                choices: scope.create_rw_signal(choices),
                threads: scope.create_rw_signal(vec![first.clone()]),
                current: scope.create_rw_signal(first),
                dock,
                met: RefCell::default(),
                last_note: RefCell::default(),
                is_following: Cell::default(),
                project: scope.create_rw_signal(None),
                trust: scope.create_trigger(),
                desks: RefCell::default(),
                papers: Arc::default(),
                flying: RefCell::default(),
                flown: Cell::new(0),
                strays: RefCell::default(),
                works: RefCell::default(),
                unnamed: Cell::default(),
                unshown: RefCell::default(),
                is_painting: Cell::default(),
                quit_asked: scope.create_trigger(),
                is_quitting: Cell::default(),
                builds: RefCell::default(),
                page_ends: RefCell::default(),
            }
        });
        let this = Rc::downgrade(&assistant);
        scope.create_effect(move |before: Option<Choices>| {
            let Some(assistant) = this.upgrade() else { return Choices::default() };
            let now = assistant.choices.get();
            if let Some(before) = before.filter(|before| *before != now) {
                Effect::untrack(|| assistant.chosen(&before, &now));
            }
            now
        });
        assistant
    }

    /// Get to know the window, and hear of a runtime that is there already.
    pub fn join(self: &Rc<Self>, shell: &Rc<Shell>) {
        self.shell.replace(Rc::downgrade(shell));
        self.keep_up();
        self.engines.link.connect(false);
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.borrow().upgrade()
    }

    pub fn known(&self, provider: Provider) -> &Known {
        self.known.iter().find(|known| known.provider == provider).expect("there is one for each")
    }

    /// The conversation that is used, which is the one that gets what is selected.
    pub fn thread(&self) -> Rc<Thread> {
        self.current.get_untracked()
    }

    /// Keep what was chosen, and have conversations that have not begun go by it. Those that have keep what they can
    /// choose for themselves, and take over the rest from their next question on.
    fn chosen(self: &Rc<Self>, before: &Choices, now: &Choices) {
        self.preferences.set_lemma(now);
        self.engines.set_with_plan(now.with_plan);
        let new: Vec<Rc<Thread>> = self.threads.with_untracked(|all| {
            all.iter().filter(|one| Effect::untrack(|| one.is_new()) && !one.is_public).cloned().collect()
        });
        for thread in self.threads.get_untracked() {
            if !new.iter().any(|one| Rc::ptr_eq(one, &thread)) {
                let choices = thread.choices.with_untracked(|one| one.after(before, now));
                if thread.choices.with_untracked(|one| *one != choices) {
                    thread.choices.set(choices);
                }
            }
        }
        for thread in new {
            if thread.provider == now.provider {
                let inputs = thread.choices.with_untracked(|one| one.programs.inputs.clone());
                let mut choices = now.clone();
                choices.programs.inputs = inputs;
                thread.choices.set(choices);
                continue;
            }
            // Another provider is another conversation. What was written goes along.
            let next = Thread::new(self.scope, thread.project.clone(), false, None, now.clone());
            next.set_draft(&thread.draft_text());
            next.attached.set(thread.attached.get_untracked());
            next.subject.set(thread.subject.get_untracked());
            next.materials.set(thread.materials.get_untracked());
            next.offered.replace(thread.offered.borrow().clone());
            // Another Lemma has none of the copies for programs.
            for one in next.materials.get_untracked() {
                one.keep_from_programs();
            }
            self.exchange(&thread, next);
        }
    }

    fn exchange(&self, old: &Rc<Thread>, new: Rc<Thread>) {
        self.threads.update(|all| {
            all.retain(|one| one.number != old.number);
            all.push(new.clone());
        });
        new.home.replace(old.home.borrow().clone());
        self.dock.swap(old.number, new.number);
        if self.thread().number == old.number {
            self.current.set(new);
        }
    }

    // Projects

    /// Another project is open here, or none. Its conversation takes the place of the
    /// one that was shown. What is going on elsewhere goes on.
    pub fn show_project(self: &Rc<Self>, root: Option<&Path>) {
        let scoped =
            root.and_then(|root| Some(Scoped { name: self.state.project_name(root).ok()?, root: root.to_path_buf() }));
        if self.project.get_untracked() == scoped {
            return;
        }
        trace("project shown", scoped.as_ref().map_or("none", |one| &one.name));
        if self.is_following.replace(true) {
            self.keep();
        }
        self.project.set(scoped.clone());
        self.arrange(scoped);
    }

    /// Begin another conversation: about the project, about none, or one in which
    /// everything may be looked up in public.
    pub fn begin(self: &Rc<Self>, with_project: bool, is_public: bool) -> Rc<Thread> {
        let project = self.project.get_untracked().filter(|_| with_project && !is_public);
        let thread = Thread::new(self.scope, project, is_public, None, self.choices.get_untracked());
        self.threads.update(|all| all.push(thread.clone()));
        self.show(&thread);
        thread
    }

    /// Whether Lemma works on anything that was asked here.
    pub fn is_busy(&self) -> bool {
        self.threads.with(|all| all.iter().any(|one| one.is_busy()))
    }

    /// Whether it works on this project, whoever asked.
    pub fn is_busy_with(&self, root: &Path) -> bool {
        let is_it = |one: &&Rc<Thread>| one.project.as_ref().is_some_and(|project| project.root == root);
        Effect::untrack(|| self.threads.with(|all| all.iter().filter(is_it).any(|one| one.is_busy())))
    }

    /// What was written to Lemma and not sent, with the passage beside it. What is shown
    /// comes first.
    pub fn unsent(&self) -> Option<(String, Option<Passage>)> {
        let shown = self.thread();
        let others = self.threads.get_untracked();
        let written = std::iter::once(&shown).chain(&others).find(|one| !one.draft_text().is_empty());
        // What is only selected in a source is no message. That is there again in a moment.
        let chosen = |one: &&Rc<Thread>| {
            one.attached.with_untracked(|one| one.as_ref().is_some_and(|one| matches!(one.origin, Origin::Page { .. })))
        };
        let found = written.or_else(|| std::iter::once(&shown).chain(&others).find(chosen))?;
        Some((found.draft_text(), found.attached.get_untracked()))
    }

    // What comes

    pub(crate) fn hear(self: &Rc<Self>, news: News) {
        match news {
            News::Connected(_) | News::NotConnected(None) => {}
            News::NotConnected(Some(reason)) => self.unplugged(Some(&reason)),
            News::Message(ToDesktop::Here { engines, .. }) => {
                for (lane, engine) in engines {
                    let is_asked_for = self.engines.side(lane).engine.get_untracked() == Engine::Starting;
                    if !(is_asked_for && engine == Engine::Away) {
                        self.stood(lane, engine);
                    }
                }
            }
            News::Message(ToDesktop::Engine { lane, engine }) => self.stood(lane, engine),
            News::Message(ToDesktop::Said { lane, line }) => {
                if let Ok(said) = serde_json::from_str::<Value>(line.text()) {
                    drop(line);
                    if let Some(event) = self.engines.take(lane, said) {
                        self.event(lane, event);
                    }
                }
            }
            News::Message(ToDesktop::Quit) => self.quit_asked.notify(),
            News::Lost(_) if self.is_quitting.get() => self.engines.let_go(),
            News::Lost(has_ended) => {
                self.unplugged(None);
                let is_needed = self.threads.with_untracked(|all| all.iter().any(|one| one.is_busy()));
                if is_needed || !has_ended {
                    self.engines.link.connect(false);
                }
            }
        }
    }

    fn unplugged(self: &Rc<Self>, reason: Option<&str>) {
        self.engines.unplugged(reason);
        for lane in Lane::all() {
            self.forget_reading(lane);
            self.known(lane.provider).accounts.set(None);
            self.stopped(lane);
        }
    }

    fn stood(self: &Rc<Self>, lane: Lane, engine: Engine) {
        let gone = matches!(engine, Engine::Gone(_)).then(|| engine.clone());
        if gone.is_some() {
            self.forget_reading(lane);
        }
        if self.engines.stands(lane, engine) {
            if lane.seat == 0 {
                self.look_at_accounts(lane.provider);
                self.look_for_work(lane.provider);
            }
            self.catch_up_all(lane);
        } else if let Some(Engine::Gone(gone)) = gone {
            if lane.seat == 0 {
                self.known(lane.provider).accounts.set(None);
            }
            if gone == Gone::Ended {
                self.stopped(lane);
            }
        }
    }

    /// Lemma is gone in the middle of something. The next process knows what became of
    /// that, and looking sends no request.
    fn stopped(self: &Rc<Self>, lane: Lane) {
        let open = self.open_in(lane);
        let was_active = open.iter().any(|one| one.now.borrow().is_active());
        for asked in &open {
            asked.now.borrow_mut().progress = None;
            asked.acting.set(None);
            asked.show();
        }
        if was_active && !self.is_quitting.get() {
            self.catch_up_all(lane);
        }
    }

    /// The questions that one process of Lemma has to do with.
    fn open_in(&self, lane: Lane) -> Vec<Rc<Asked>> {
        self.open_questions(lane.provider).into_iter().filter(|one| one.seat.get() == lane.seat).collect()
    }

    fn open_questions(&self, provider: Provider) -> Vec<Rc<Asked>> {
        self.threads.with_untracked(|all| {
            let of_provider = all.iter().filter(|one| one.provider == provider);
            of_provider
                .flat_map(|one| one.asked.get_untracked())
                .filter(|one| one.is_open_question() && !one.run().is_empty())
                .collect()
        })
    }

    fn catch_up_all(self: &Rc<Self>, lane: Lane) {
        for asked in self.open_in(lane) {
            self.catch_up(&asked);
        }
    }

    /// Ask how a question stands, then for the events that are missing.
    pub fn catch_up(self: &Rc<Self>, asked: &Rc<Asked>) {
        if asked.is_catching_up.replace(true) {
            return;
        }
        let (this, one) = (Rc::downgrade(self), asked.clone());
        self.engines.ask(asked.lane(), "status", json!({ "run": asked.run() }), move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            let Ok(run) = answer else {
                one.is_catching_up.set(false);
                return;
            };
            if !run["background_until"].is_null() && !assistant.is_quitting.get() {
                // Somebody is here again, so nothing has to go on without them any more.
                assistant.engines.ask(one.lane(), "revoke_background", json!({ "run": one.run() }), |_| {});
            }
            let behind = run["seq"].as_u64().is_some_and(|seq| seq > one.now.borrow().seq);
            if behind || run["state"] == "active" {
                // Its events say more than the state does.
                let fields = json!({ "run": one.run(), "after_seq": one.now.borrow().seq });
                let this = one.clone();
                let assistant_again = Rc::downgrade(&assistant);
                assistant.engines.ask(one.lane(), "attach", fields, move |_| {
                    this.is_catching_up.set(false);
                    if let Some(assistant) = assistant_again.upgrade() {
                        assistant.look_at_changes(&this);
                    }
                });
            } else {
                one.is_catching_up.set(false);
            }
            if !behind {
                one.take(&run);
                one.acting.set(None);
            }
            one.show();
        });
    }

    fn find(&self, provider: Provider, run: &str) -> Option<(Rc<Thread>, Rc<Asked>)> {
        self.threads.with_untracked(|all| {
            let of_provider = all.iter().filter(|one| one.provider == provider);
            of_provider.filter_map(|thread| Some((thread.clone(), thread.find(run)?))).next()
        })
    }

    /// Something that is no answer to a command.
    fn event(self: &Rc<Self>, lane: Lane, event: Value) {
        let provider = lane.provider;
        let word = event["event"].as_str().unwrap_or_default();
        let Some(run) = event["run"].as_str() else {
            if word == "progress" {
                let mut said = Exchange::default();
                said.take(&event);
                self.engines.side(lane).progress.set(said.progress);
            }
            if word == "free" {
                self.send_what_waits(provider);
            }
            return;
        };
        if word == "works" {
            self.works.borrow_mut().insert((provider, run.to_owned()), lane.seat);
            if let Some((_, asked)) = self.find(provider, run) {
                asked.seat.set(lane.seat);
            }
            return;
        }
        let is_request = matches!(word, "request" | "reconcile" | "withdraw");
        let Some((thread, asked)) = self.find(provider, run) else {
            if self.unnamed.get() > 0 {
                // A question can begin before its name is known here.
                self.strays.borrow_mut().push((lane, event));
            } else if is_request {
                // Nobody here has asked it. It has to be answered all the same.
                self.serve(lane, None, event);
            }
            return;
        };
        if is_request {
            return self.serve(lane, Some(asked), event);
        }
        self.take_in(&thread, &asked, &event);
    }

    /// Questions got their names. What came before is taken in now.
    fn named(self: &Rc<Self>) {
        self.unnamed.set(self.unnamed.get().saturating_sub(1));
        for (lane, event) in self.strays.take() {
            self.event(lane, event);
        }
    }

    fn take_in(self: &Rc<Self>, thread: &Rc<Thread>, asked: &Rc<Asked>, event: &Value) {
        match asked.take(event) {
            Took::Gap => return self.catch_up(asked),
            Took::Nothing => return,
            Took::New => {}
        }
        let word = event["event"].as_str().unwrap_or_default();
        match word {
            "text" | "progress" => self.show_soon(asked),
            "finished" | "paused" => {
                trace("question ended", &format!("{} {word}", asked.run()));
                asked.acting.set(None);
                asked.show();
                self.look_at_changes(asked);
                self.look_at_usage(asked);
                self.look_at_left(asked);
                let is_over = word == "finished";
                if is_over && asked.grants.borrow().web != choices::Web::Off {
                    self.look_at_sources(thread, asked);
                }
                if asked.now.borrow().parts.iter().any(is_about_a_helper) {
                    self.look_at_helpers(asked);
                }
                // What was to follow may be held now, and nothing else says so.
                for next in thread.asked.get_untracked() {
                    if matches!(next.now.borrow().stands, Stands::Queued) {
                        self.catch_up(&next);
                    }
                }
            }
            "tool" => {
                asked.show();
                self.look_at_changes(asked);
            }
            "approval_required" => {
                asked.show();
                self.point_at(thread);
            }
            _ => {
                if matches!(word, "resumed" | "accepted") {
                    asked.acting.set(None);
                }
                asked.show();
            }
        }
    }

    /// Which Lemma a question goes to. That is the one which has its conversation already, or
    /// the first that has nothing to do. If none is free it is the first one, and the
    /// question waits for it.
    fn seat_for(&self, thread: &Thread) -> u8 {
        let works = |one: &Rc<Asked>| {
            let now = one.now.borrow();
            now.is_bound()
                || !now.is_over() && (now.is_active() || one.acting.get_untracked().is_some() || now.run.is_empty())
        };
        let taken: Vec<(u64, u8)> = self.threads.with_untracked(|all| {
            let all = all.iter().filter(|one| one.provider == thread.provider);
            all.flat_map(|one| {
                let busy: Vec<_> = one.asked.get_untracked().iter().filter(|one| works(one)).cloned().collect();
                busy.into_iter().map(|asked| (one.number, asked.seat.get()))
            })
            .collect()
        });
        if let Some((_, seat)) = taken.iter().find(|(number, _)| *number == thread.number) {
            return *seat;
        }
        (0..SEATS).find(|seat| taken.iter().all(|(_, one)| one != seat)).unwrap_or(0)
    }

    /// A question that waits belongs to nobody. Whoever is free goes on with it.
    fn take_a_seat(&self, asked: &Rc<Asked>) {
        let is_settled = {
            let now = asked.now.borrow();
            now.is_active() || now.is_bound()
        };
        if let Some(thread) = self.thread_of(asked).filter(|_| !is_settled) {
            asked.seat.set(self.seat_for(&thread));
        }
    }

    pub(super) fn thread_of(&self, asked: &Asked) -> Option<Rc<Thread>> {
        let has = |one: &&Rc<Thread>| one.asked.with_untracked(|all| all.iter().any(|one| one.number == asked.number));
        self.threads.with_untracked(|all| all.iter().find(has).cloned())
    }

    /// Something waits for an answer, and it may be in a conversation that is not shown.
    fn point_at(&self, thread: &Rc<Thread>) {
        if self.thread().number != thread.number
            && let Some(shell) = self.shell()
        {
            let title = thread.title.get_untracked();
            shell.note.set(Some(format!("Lemma waits for your answer in “{title}”.")));
        }
    }

    fn show_soon(self: &Rc<Self>, asked: &Rc<Asked>) {
        let mut unshown = self.unshown.borrow_mut();
        if !unshown.iter().any(|one| one.number == asked.number) {
            unshown.push(asked.clone());
        }
        if !self.is_painting.replace(true) {
            let this = Rc::downgrade(self);
            Timer::after(PAINT, move || {
                if let Some(assistant) = this.upgrade() {
                    assistant.is_painting.set(false);
                    assistant.unshown.take().iter().for_each(|one| one.show());
                }
            });
        }
    }

    // What there is

    /// See who can pay. This asks nobody but Lemma.
    pub fn look_at_accounts(self: &Rc<Self>, provider: Provider) {
        self.with_accounts(provider, |_| {});
    }

    pub fn with_accounts(self: &Rc<Self>, provider: Provider, then: impl FnOnce(Result<Accounts, Fault>) + 'static) {
        let known = self.known(provider).accounts;
        self.engines.ask(provider, "accounts", json!({}), move |answer| {
            let accounts = answer.map(|said| Accounts::read(&said));
            if let Ok(accounts) = &accounts {
                known.set(Some(accounts.clone()));
            }
            then(accounts);
        });
    }

    /// Take the accounts from an answer that has them.
    pub fn note_accounts(&self, provider: Provider, said: &Value) {
        if said["accounts"].is_object() {
            self.known(provider).accounts.set(Some(Accounts::read(said)));
        }
    }

    pub fn look_at_models(&self, provider: Provider) {
        let models = self.known(provider).models;
        if models.with_untracked(|models| !models.is_empty()) {
            return;
        }
        self.engines.ask(provider, "models", json!({}), move |answer| {
            if let Ok(said) = answer {
                models.set(Rc::new(serde_json::from_value(said["models"].clone()).unwrap_or_default()));
            }
        });
    }

    pub fn look_at_services(&self, provider: Provider) {
        let services = self.known(provider).services;
        self.engines.ask(provider, "services", json!({}), move |answer| services.set(answer.ok()));
    }

    pub fn look_at_tools(&self, provider: Provider) {
        let tools = self.known(provider).tools;
        self.engines.ask(provider, "tools", json!({}), move |answer| {
            if let Ok(said) = answer {
                tools.set(Some(said));
            }
        });
    }

    // What the researcher does about a question

    /// Say something about a question, and show what comes of it.
    fn act(
        self: &Rc<Self>,
        asked: &Rc<Asked>,
        op: &str,
        fields: Value,
        doing: &'static str,
        then: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        // What is being done counts as work, so a seat is looked for before that.
        self.take_a_seat(asked);
        asked.acting.set(Some(doing));
        asked.trouble.set(None);
        let mut fields = fields;
        fields["run"] = asked.run().into();
        let (this, one) = (Rc::downgrade(self), asked.clone());
        self.engines.ask(asked.lane(), op, fields, move |answer| {
            let Some(assistant) = this.upgrade() else { return };
            match answer {
                Ok(said) => {
                    // An answer can come behind what it is about.
                    if matches!(said["state"].as_str(), Some("active" | "held" | "queued" | "finished" | "paused")) {
                        one.take(&said);
                        one.acting.set(None);
                    }
                    one.show();
                    then(&assistant, &said);
                }
                Err(fault) => {
                    one.acting.set(None);
                    if matches!(fault.code.as_str(), engines::LOST | "approval_outdated") {
                        assistant.catch_up(&one);
                    }
                    if fault.code == engines::LOST {
                        return;
                    }
                    one.trouble.set(Some(assistant.explain(&fault, one.provider)));
                    let thread = assistant.find(one.provider, &one.run()).map(|(thread, _)| thread);
                    // It has come to nobody, so it is there to be said again.
                    if let (Some(text), Some(thread)) = (one.adding.get_untracked(), &thread) {
                        one.adding.set(None);
                        let draft = thread.draft_text();
                        let both = if draft.is_empty() { text } else { format!("{text}\n{draft}") };
                        thread.set_draft(&both);
                    }
                    if let (true, Some(thread)) = (fault.code == "payer_changed", thread) {
                        thread.notice.set(Some(Notice::Payer));
                    }
                }
            }
        });
    }

    /// Whether this Lemma asks before it downloads something for a program.
    pub(super) fn asks_to_download(&self, provider: Provider) -> bool {
        Effect::untrack(|| self.engines.side(provider).has("acquisition"))
    }

    /// What a fault means, for somebody who reads it.
    pub fn explain(&self, fault: &Fault, provider: Provider) -> String {
        match fault.code.as_str() {
            engines::NO_ENGINE => fault.detail.clone(),
            engines::TOO_LONG => "This is too long for Lemma. Put long text in a file of the project, or bring the \
                                  file here, and ask about that."
                .into(),
            engines::LOST => {
                "Lemma ended before it had answered. Look whether it happened before you try again.".into()
            }
            code => {
                let is_absent =
                    matches!(code, "unsupported_operation" | "unsupported_capability" | "capability_missing");
                let no_programs = Effect::untrack(|| self.engines.side(provider).no_programs());
                match no_programs.filter(|_| is_absent) {
                    Some(why) => why.to_owned(),
                    None => exposition_workspace::lemma::said::why(code, &fault.detail, provider),
                }
            }
        }
    }

    pub fn stop(self: &Rc<Self>, asked: &Rc<Asked>) {
        self.act(asked, "stop", json!({}), "Stopping…", |_, _| {});
    }

    pub fn pause(self: &Rc<Self>, asked: &Rc<Asked>) {
        self.act(asked, "pause", json!({}), "Pausing after this step…", |_, _| {});
    }

    /// Stop what works on a project, before something else becomes of its files.
    pub fn pause_for(self: &Rc<Self>, root: &Path) {
        for thread in self.threads.get_untracked() {
            if thread.project.as_ref().is_some_and(|project| project.root == root) {
                for asked in thread.asked.get_untracked() {
                    if asked.now.borrow().is_active() {
                        self.pause(&asked);
                    }
                }
            }
        }
    }

    pub fn set_persist(self: &Rc<Self>, asked: &Rc<Asked>, on: bool) {
        self.act(asked, "set_persist", json!({ "on": on }), "Changing that…", move |assistant, _| {
            if let Some(shell) = assistant.shell() {
                let said = if on { "This question now goes on by itself." } else { "This question no longer goes on." };
                shell.say(said.to_owned());
            }
        });
    }

    /// While the application is ending, begin and accept nothing more.
    pub fn set_quitting(&self, is_quitting: bool) {
        self.is_quitting.set(is_quitting);
    }

    /// Let what is at work go on for a while although nobody is there. `then` is called
    /// once all of it knows.
    pub fn allow_background(self: &Rc<Self>, seconds: u64, then: impl Fn() + 'static) {
        let all = Provider::ALL.into_iter().flat_map(|provider| self.open_questions(provider));
        let all: Vec<Rc<Asked>> = all.filter(|one| one.now.borrow().is_active()).collect();
        if all.is_empty() {
            return then();
        }
        let (left, then) = (Rc::new(Cell::new(all.len())), Rc::new(then));
        for asked in all {
            let (left, then) = (left.clone(), then.clone());
            let fields = json!({ "run": asked.run(), "seconds": seconds });
            // One that cannot pauses when the window is gone, which is all right as well.
            self.engines.ask(asked.lane(), "allow_background", fields, move |_| {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    then();
                }
            });
        }
    }

    // Files that go elsewhere

    /// Something in the project has another path now. What Lemma calls it stays.
    pub fn moved(&self, root: &Path, from: &Path, to: &Path) {
        if let Some(project) = self.project.get_untracked().filter(|one| one.root == root) {
            let _ = self.state.document_moved(&project.name, &shown(root, from), &shown(root, to));
        }
    }

    pub fn gone(&self, root: &Path, path: &Path) {
        if let Some(project) = self.project.get_untracked().filter(|one| one.root == root) {
            let _ = self.state.document_gone(&project.name, &shown(root, path));
        }
    }

    /// This window goes.
    pub fn leave(&self) {
        self.is_quitting.set(true);
        self.engines.link.leave();
    }

    // Trust

    /// Whether the researcher trusts a project. A folder that took the place of one that
    /// was trusted is another one.
    pub fn trusts(&self, project: &Scoped) -> Option<bool> {
        self.most_in(project).map(|most| most != choices::Leave::Off)
    }

    /// What was chosen in the conversation of a question.
    pub(super) fn choices_of(&self, asked: &Asked) -> choices::Choices {
        self.thread_of(asked).map_or_else(|| self.choices.get_untracked(), |thread| thread.choices.get_untracked())
    }

    /// How far the researcher lets Lemma go in a project at most. Nothing if they were
    /// not asked yet.
    pub fn most_in(&self, project: &Scoped) -> Option<choices::Leave> {
        let note = self.state.note(&format!("lemma trust {}", project.name)).ok().flatten()?;
        let (answer, folder) = note.split_once(' ')?;
        let most = match answer {
            "yes" => choices::Leave::Auto,
            "ask" => choices::Leave::Ask,
            _ => choices::Leave::Off,
        };
        (folder == identity(&project.root)?).then_some(most)
    }

    pub fn set_trust(self: &Rc<Self>, project: &Scoped, most: choices::Leave) {
        let Some(folder) = identity(&project.root) else { return };
        let answer = match most {
            choices::Leave::Off => "no",
            choices::Leave::Ask => "ask",
            choices::Leave::Auto => "yes",
        };
        let kept = self.state.set_note(&format!("lemma trust {}", project.name), &format!("{answer} {folder}"));
        if let (Err(error), Some(shell)) = (kept, self.shell()) {
            shell.trouble.set(Some(format!("That could not be kept. {error}")));
        }
        self.hold_back(project, most);
        self.trust.notify();
    }

    /// Nothing goes further there than this, and what is at work does not either.
    fn hold_back(self: &Rc<Self>, project: &Scoped, most: choices::Leave) {
        for thread in self.threads.get_untracked() {
            if thread.project.as_ref().is_none_or(|one| one.name != project.name) {
                continue;
            }
            for asked in thread.asked.get_untracked().into_iter().filter(|one| one.is_open_question()) {
                let is_trusted = most != choices::Leave::Off;
                let had_more = {
                    let mut grants = asked.grants.borrow_mut();
                    grants.workspace.as_mut().is_some_and(|workspace| {
                        workspace.2 &= is_trusted;
                        let before = workspace.1;
                        workspace.1 = before.min(most);
                        before != workspace.1
                    })
                };
                if had_more && asked.now.borrow().is_active() {
                    let fields = json!({ "permission": most.permission(), "trusted": is_trusted.then_some(true) });
                    self.act(&asked, "set_permission", fields, "Taking that back…", |_, _| {});
                }
            }
        }
    }

    /// Everything that was given out about a project counts no longer, as after an
    /// earlier version was put in its place.
    pub fn forget_revisions(&self, root: &Path) {
        for desk in self.desks.borrow_mut().values_mut().filter(|desk| desk.root == root) {
            desk.forget();
        }
    }

    pub fn namespace(provider: Provider) -> String {
        namespace(provider)
    }
}

fn is_about_a_helper(part: &Part) -> bool {
    matches!(part, Part::Did(did) if did.kind == Deed::Helper)
}

/// What tells a folder from another one that has its path later.
fn identity(root: &Path) -> Option<String> {
    let made = std::fs::metadata(root).ok()?.created().ok()?;
    let since = made.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_nanos().to_string())
}

/// Whether a question can be gone on with.
pub fn can_resume(said: &Exchange) -> bool {
    match &said.stands {
        Stands::Held(_) => true,
        Stands::Paused(end) => end.code != "approval_required" || said.approval.is_none(),
        _ => false,
    }
}

fn is_about_the_web(part: &Part) -> bool {
    matches!(part, Part::Did(did) if did.kind == Deed::LookUp)
}

/// A path for whoever reads it, below the folder of its project.
pub fn shown(root: &Path, path: &Path) -> String {
    exposition_workspace::project::relative(root, path)
}
