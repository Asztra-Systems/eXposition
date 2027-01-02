//! Which conversations are in the window, where each of them is, and how that and what is
//! being written in them is kept until the next time.
//!
//! What is kept is read again without asking a model anything. A conversation reads its
//! earlier questions from Lemma once somebody sees it.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lemma::attached;
use floem::prelude::*;
use floem::views::editor::text::Document;
use serde::{Deserialize, Serialize};
use xvc_core::{GAP, GroupKey, Side, Target};

use super::choices::Choices;
use super::materials::{Card, needed};

use super::thread::{Origin, Passage, Refused, Thread};
use super::{Assistant, Scoped};
use crate::talks;

/// What is written is on record this long after it, at the latest.
const SOON: Duration = Duration::from_millis(400);

/// What there was of the conversations of one project.
#[derive(Default, Serialize, Deserialize)]
struct Noted {
    /// Where they are, with their keys as names.
    layout: String,
    talks: Vec<Talk>,
}

#[derive(Serialize, Deserialize)]
struct Talk {
    key: String,
    #[serde(default)]
    conversation: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    is_public: bool,
    /// It was begun about the project.
    #[serde(default)]
    has_project: bool,
    /// The next question is about it.
    #[serde(default)]
    with_project: bool,
    #[serde(default)]
    draft: String,
    #[serde(default)]
    cards: Vec<Card>,
    /// The one of them that came along by itself.
    #[serde(default)]
    offered: Option<PathBuf>,
    #[serde(default)]
    about: Option<About>,
    choices: Choices,
}

/// What was pointed at for the next question.
#[derive(Serialize, Deserialize)]
struct About {
    path: PathBuf,
    file: String,
    text: String,
    range: Option<Range<usize>>,
    /// In a PDF: its bytes, the pages and what is printed on the first.
    #[serde(default)]
    paper: Option<(String, (usize, usize), Option<String>)>,
}

/// So that a conversation can be found where the last one that used the same note has it.
fn note_of(project: Option<&str>) -> String {
    format!("lemma talks {}", project.unwrap_or_default())
}

impl Talk {
    fn of(thread: &Thread) -> Self {
        let mut choices = thread.choices.get_untracked();
        // The cards say what programs get.
        choices.programs.inputs.clear();
        let about = thread.attached.get_untracked().map(|one| About {
            paper: match one.origin {
                Origin::Paper { hash, pages, label } => Some((hash.to_string(), pages, label)),
                _ => None,
            },
            path: one.path,
            file: one.file,
            text: one.text,
            range: one.range,
        });
        // A PDF that came along by itself comes along again.
        let cards: Vec<Card> = Effect::untrack(|| {
            let is_bare = thread.draft_text().trim().is_empty();
            let all = thread.materials.get();
            all.iter().filter(|one| !is_bare || !thread.is_offered(one)).map(|one| one.card()).collect()
        });
        let offered = thread.offered.borrow().clone().filter(|path| cards.iter().any(|one| one.path() == path));
        Self {
            key: thread.key.borrow().clone(),
            conversation: thread.conversation.get_untracked(),
            title: thread.title.get_untracked(),
            is_public: thread.is_public,
            has_project: thread.project.is_some(),
            with_project: thread.with_project.get_untracked(),
            draft: String::from(&thread.draft.text()),
            cards,
            offered,
            about,
            choices,
        }
    }

    fn is_nothing(&self) -> bool {
        self.conversation.is_none() && self.draft.trim().is_empty() && self.cards.is_empty()
    }
}

/// The passage as it is in the saved file now, or why it is not meant any more.
fn found_again(about: About) -> Result<Passage, Refused> {
    let refused = || Refused {
        reason: format!("What you had selected in {} has changed since. Select it again.", about.file),
        parts: Vec::new(),
    };
    if let Some((hash, pages, label)) = about.paper {
        // Whether these are still its bytes is looked at when it is sent.
        let hash = ContentHash::try_from(hash).map_err(|_| refused())?;
        let origin = Origin::Paper { hash, pages, label };
        return Ok(Passage { path: about.path, file: about.file, text: about.text, range: None, origin });
    }
    let text = files::load(&about.path).map_err(|_| refused())?.text;
    let is_there = about.range.as_ref().is_none_or(|range| text.get(range.clone()).is_some());
    if !is_there {
        return Err(refused());
    }
    let origin = Origin::Page { hash: ContentHash::of(text.as_bytes()) };
    Ok(Passage { path: about.path, file: about.file, text: about.text, range: about.range, origin })
}

impl Assistant {
    // Where they are

    /// The conversations that can be seen, one for each part of the dock.
    pub fn in_window(&self) -> Vec<Rc<Thread>> {
        let shown = self.dock.layout.with_untracked(|layout| layout.in_front());
        shown.into_iter().filter_map(|tab| self.numbered(tab)).collect()
    }

    /// The one with this number, which its tab has as well.
    pub fn numbered(&self, number: u64) -> Option<Rc<Thread>> {
        self.threads.with_untracked(|all| all.iter().find(|one| one.number == number).cloned())
    }

    fn has_tab(&self, thread: &Thread) -> bool {
        self.dock.layout.with_untracked(|layout| layout.group_of(thread.number).is_some())
    }

    /// One of those in the window is used now.
    pub fn turn_to(&self, thread: &Rc<Thread>) {
        self.show(thread);
    }

    /// Have a conversation in view, and make it the one that is used. One in which nothing
    /// was written makes room for it.
    pub fn show(&self, thread: &Rc<Thread>) {
        Effect::batch(|| {
            if self.has_tab(thread) {
                self.dock.show(thread.number);
            } else {
                let front = self.thread();
                thread.home.replace(self.project.get_untracked().map(|one| one.name));
                if self.has_tab(&front) && Effect::untrack(|| front.is_new()) && !front.has_draft() {
                    self.dock.swap(front.number, thread.number);
                    self.dock.show(thread.number);
                } else {
                    let place = self.dock.layout.with_untracked(|layout| {
                        let group = layout.in_use();
                        let at = group.tabs.iter().position(|tab| Some(*tab) == group.front).map_or(0, |at| at + 1);
                        Target::In(group.key, at)
                    });
                    self.dock.add(thread.number, place, true);
                }
            }
            self.current.set(thread.clone());
        });
        self.drop_empty();
    }

    /// Forget conversations in which nothing was written and that are nowhere.
    fn drop_empty(&self) {
        self.threads.update(|all| {
            all.retain(|one| self.has_tab(one) || !Effect::untrack(|| one.is_new()) || one.has_words());
        });
    }

    /// Whether the part of the dock that is used is large enough to be divided like this.
    pub fn has_room_for(&self, side: Side) -> bool {
        let key = self.dock.layout.with_untracked(|layout| layout.in_use().key);
        let Some(place) = self.dock.places.with_untracked(|places| places.group(key)) else { return false };
        match side {
            Side::Left | Side::Right => place.width() >= 2.0 * talks::RULES.least.width + GAP,
            Side::Above | Side::Below => place.height() >= 2.0 * talks::RULES.least.height + GAP,
        }
    }

    /// Begin another conversation beside the one that is used.
    pub fn begin_beside(self: &Rc<Self>, side: Side) -> Rc<Thread> {
        let project = self.project.get_untracked();
        let thread = Thread::new(self.scope, project.clone(), false, None, self.choices.get_untracked());
        thread.home.replace(project.map(|one| one.name));
        Effect::batch(|| {
            self.threads.update(|all| all.push(thread.clone()));
            let key: GroupKey = self.dock.layout.with_untracked(|layout| layout.in_use().key);
            self.dock.add(thread.number, Target::Beside(key, side), true);
            self.current.set(thread.clone());
        });
        thread
    }

    /// Take a conversation out of view. What is at work in it goes on, and what was written
    /// in it stays. Returns what there is to say about that.
    pub fn put_away(self: &Rc<Self>, number: u64) -> Option<&'static str> {
        let thread = self.numbered(number)?;
        let is_only = self.dock.layout.with_untracked(|layout| layout.tabs() == [number]);
        let (is_busy, has_words) = (Effect::untrack(|| thread.is_busy()), thread.has_words());
        if is_only && Effect::untrack(|| thread.is_new()) && !has_words {
            return None;
        }
        Effect::batch(|| {
            if is_only {
                let new =
                    Thread::new(self.scope, self.project.get_untracked(), false, None, self.choices.get_untracked());
                new.home.replace(self.project.get_untracked().map(|one| one.name));
                self.threads.update(|all| all.push(new.clone()));
                self.dock.swap(number, new.number);
            } else {
                self.dock.remove(&[number]);
            }
            if !is_busy && !has_words {
                self.threads.update(|all| all.retain(|one| one.number != number));
            }
            self.follow_dock();
        });
        match (is_busy, has_words) {
            (true, _) => Some("Lemma goes on with that. You find it under Conversations."),
            (_, true) => Some("What you wrote there is kept. You find it under Conversations."),
            _ => None,
        }
    }

    /// The one in front of the part that was used last is the one that is used.
    pub(super) fn follow_dock(&self) {
        let front = self.dock.layout.with_untracked(|layout| layout.in_use().front);
        if let Some(thread) = front.and_then(|tab| self.numbered(tab))
            && !Rc::ptr_eq(&self.current.get_untracked(), &thread)
        {
            self.current.set(thread);
        }
    }

    /// Read what a conversation consists of, now that somebody sees it.
    pub fn come_into_view(self: &Rc<Self>, thread: &Rc<Thread>) {
        if thread.is_unread.replace(false) {
            self.load(thread, None);
        }
    }

    // Projects

    /// Another project is open here, or none. Its conversations take the place of those that
    /// were shown. What is going on elsewhere goes on.
    pub(super) fn arrange(self: &Rc<Self>, project: Option<Scoped>) {
        let noted = self.noted(project.as_ref().map(|one| one.name.as_str()));
        Effect::batch(|| {
            let tabs = self.dock.layout.with_untracked(|layout| layout.tabs());
            self.dock.remove(&tabs);
            for talk in noted.talks {
                self.take_up(talk, project.as_ref());
            }
            let threads = self.threads.get_untracked();
            let home = project.as_ref().map(|one| one.name.clone());
            let known = |key: &str| {
                let own = threads.iter().filter(|one| *one.home.borrow() == home);
                own.into_iter().find(|one| *one.key.borrow() == key).map(|one| one.number)
            };
            self.dock.read(&noted.layout, known);
            if self.dock.layout.with_untracked(|layout| layout.tabs().is_empty()) {
                let last = threads.iter().rev().find(|one| one.project == project && !one.is_public).cloned();
                let thread = last.unwrap_or_else(|| {
                    let new = Thread::new(self.scope, project.clone(), false, None, self.choices.get_untracked());
                    self.threads.update(|all| all.push(new.clone()));
                    new
                });
                thread.home.replace(home);
                let key = self.dock.layout.with_untracked(|layout| layout.in_use().key);
                self.dock.add(thread.number, Target::In(key, 0), true);
            }
            self.follow_dock();
        });
        self.drop_empty();
    }

    /// Have a conversation here that was written down, unless it is here already.
    fn take_up(self: &Rc<Self>, talk: Talk, project: Option<&Scoped>) {
        let is_it = |one: &Rc<Thread>| {
            *one.key.borrow() == talk.key
                || talk.conversation.is_some()
                    && one.provider == talk.choices.provider
                    && one.conversation.get_untracked() == talk.conversation
        };
        self.met.borrow_mut().insert(talk.key.clone());
        if self.threads.with_untracked(|all| all.iter().any(is_it)) {
            return;
        }
        let own = project.filter(|_| talk.has_project).cloned();
        let thread = Thread::new(self.scope, own, talk.is_public, talk.conversation.clone(), talk.choices);
        thread.key.replace(talk.key);
        thread.home.replace(project.map(|one| one.name.clone()));
        thread.offered.replace(talk.offered);
        thread.title.set(talk.title);
        thread.with_project.set(talk.with_project && thread.project.is_some());
        thread.is_unread.set(talk.conversation.is_some());
        thread.set_draft(&talk.draft);
        match talk.about.map(found_again) {
            Some(Ok(passage)) => thread.attach(passage),
            Some(Err(refused)) => thread.refuse(refused),
            None => {}
        }
        self.threads.update(|all| all.push(thread.clone()));
        self.restore_materials(&thread, talk.cards);
    }

    // Keeping

    fn noted(&self, project: Option<&str>) -> Noted {
        let note = self.state.note(&note_of(project)).ok().flatten().unwrap_or_default();
        serde_json::from_str(&note).unwrap_or_default()
    }

    /// Put on record which conversations are here and what is written in them. Returns
    /// whether that could be done.
    pub fn keep(&self) -> bool {
        let project = self.project.get_untracked();
        let home = project.as_ref().map(|one| one.name.clone());
        let own: Vec<Rc<Thread>> = self.threads.with_untracked(|all| {
            let is_kept = |one: &&Rc<Thread>| *one.home.borrow() == home && (self.has_tab(one) || one.has_words());
            all.iter().filter(is_kept).cloned().collect()
        });
        let mut talks: Vec<Talk> = own.iter().map(|one| Talk::of(one)).collect();
        // One that is empty is there again by itself, unless it has a part of the dock.
        let is_plain = self.dock.layout.with_untracked(|layout| layout.groups().len() == 1);
        talks.retain(|talk| !is_plain || !talk.is_nothing());
        let keys: HashSet<String> = talks.iter().map(|talk| talk.key.clone()).collect();
        let name = |tab| Some(self.numbered(tab)?.key.borrow().clone()).filter(|key| keys.contains(key));
        let layout = self.dock.write(name);
        // Another window can have written down others meanwhile, which are not for this one to lose.
        let others = self.noted(home.as_deref()).talks;
        let mut met = self.met.borrow_mut();
        met.extend(keys);
        met.extend(
            self.threads.with_untracked(|all| all.iter().map(|one| one.key.borrow().clone()).collect::<Vec<_>>()),
        );
        talks.extend(others.into_iter().filter(|one| !met.contains(&one.key) && !one.is_nothing()));
        drop(met);
        let Ok(note) = serde_json::to_string(&Noted { layout, talks }) else { return false };
        let is_elsewhere_kept = self.keep_elsewhere(home.as_ref());
        let mut last = self.last_note.borrow_mut();
        if *last == note {
            return is_elsewhere_kept;
        }
        let is_kept = self.state.set_note(&note_of(home.as_deref()), &note).is_ok();
        if is_kept {
            *last = note;
        }
        is_kept && is_elsewhere_kept
    }

    /// Conversations of other projects go on, and a question that was refused there is a draft
    /// again. It is written down where it belongs.
    fn keep_elsewhere(&self, shown: Option<&String>) -> bool {
        let away: Vec<Rc<Thread>> = self
            .threads
            .with_untracked(|all| all.iter().filter(|one| one.home.borrow().as_ref() != shown).cloned().collect());
        let mut homes: Vec<Option<String>> = away.iter().map(|one| one.home.borrow().clone()).collect();
        homes.sort();
        homes.dedup();
        homes.iter().fold(true, |is_kept, home| {
            let mut noted = self.noted(home.as_deref());
            let before = serde_json::to_string(&noted).ok();
            for thread in away.iter().filter(|one| *one.home.borrow() == *home) {
                let talk = Talk::of(thread);
                match noted.talks.iter_mut().find(|one| one.key == talk.key) {
                    Some(known) => *known = talk,
                    None if thread.has_words() => noted.talks.push(talk),
                    None => {}
                }
            }
            let now = serde_json::to_string(&noted).ok();
            let is_same = now == before;
            is_kept && now.is_some_and(|now| is_same || self.state.set_note(&note_of(home.as_deref()), &now).is_ok())
        })
    }

    /// Keep everything soon after it has changed.
    pub(super) fn keep_up(self: &Rc<Self>) {
        let (this, waits) = (Rc::downgrade(self), Rc::new(std::cell::Cell::new(false)));
        self.scope.create_effect(move |before: Option<()>| {
            let Some(assistant) = this.upgrade() else { return };
            assistant.dock.layout.track();
            for thread in assistant.threads.get() {
                thread.draft.cache_rev().track();
                thread.title.track();
                thread.conversation.track();
                thread.choices.track();
                thread.with_project.track();
                thread.attached.track();
                thread.materials.get().iter().for_each(|one| _ = one.card());
            }
            if before.is_none() || waits.replace(true) {
                return;
            }
            let (this, waits) = (this.clone(), waits.clone());
            Timer::after(SOON, move || {
                waits.set(false);
                if let Some(assistant) = this.upgrade() {
                    assistant.keep();
                }
            });
        });
        // What the pointer does to the tabs is followed.
        let this = Rc::downgrade(self);
        self.scope.create_effect(move |_| {
            let Some(assistant) = this.upgrade() else { return };
            assistant.dock.current.track();
            Effect::untrack(|| assistant.follow_dock());
        });
        // Copies of attached files that nobody has any use for go.
        let (state, needed) = (self.state.clone(), needed(&self.threads.get_untracked()));
        std::thread::spawn(move || {
            let noted = state.notes("lemma talks ").unwrap_or_default();
            let all: Vec<Noted> = noted.iter().filter_map(|note| serde_json::from_str(note).ok()).collect();
            let cards = all.iter().flat_map(|one| &one.talks).flat_map(|one| &one.cards);
            let needed = needed.into_iter().chain(cards.map(|card| card.path().to_path_buf())).collect();
            attached::sweep(&state, &needed);
        });
    }
}
