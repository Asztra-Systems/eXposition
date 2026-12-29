//! From a statement of the paper to the Lean declaration that its author linked it to,
//! and back.
//!
//! Before anybody is led anywhere, both sides are read again as they are now, on the
//! screen or on disk: the statement under its label in all sources of the paper, and the
//! declaration in its file. Only if both still say what they said when they were linked
//! does a link simply lead there. Otherwise the author is shown what it was and what it
//! is, and decides. That the two say the same is their judgement, and it is not made
//! here.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::language::session::Place;
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::lean::project::root_of;
use exposition_workspace::markup::{self, Labelled};
use exposition_workspace::project::{self, Kind};
use exposition_workspace::proofs::{self, Declaration, Link, Listed, New, Statement, Under};
use exposition_workspace::research::shelf;
use floem::prelude::*;

use crate::lean::LeanFile;
use crate::lean_ways::{READING, declarations};
use crate::menu::Menu;
use crate::over::Question;
use crate::places::Hit;
use crate::reader::{Document, Pointed, is_same};
use crate::session::Session;
use crate::shell::Shell;
use crate::source::SourceView;
use crate::statements::{self, OLDER};
use crate::wayfinding::BeforeProof;

const KEYS: &str = "Ctrl+Shift+L";
const NO_LABEL: &str = "There is no labelled statement here. A link to Lean is kept under a label, so give the theorem \
                        one first.";

/// What there is of a statement and of its link, as both are now.
#[derive(Clone)]
struct Checked {
    key: String,
    /// The main document.
    paper: PathBuf,
    under: Under,
    /// Where all of the statement is, if there is one.
    range: Option<Range<usize>>,
    /// Some source is read by a name that only TeX can make out.
    has_unknown: bool,
    link: Option<Link>,
    lean: Option<(Declaration, Option<Listed>)>,
}

/// The text of a Lean file as it is now, or why there is none.
fn lean_text(file: &Path, open: &[(PathBuf, String)]) -> Result<String, String> {
    let known = open.iter().find(|(path, _)| is_same(path, file)).map(|(_, text)| text.clone());
    known.map_or_else(|| Ok(exposition_workspace::files::load(file).map_err(|error| error.to_string())?.text), Ok)
}

impl Checked {
    fn read(desk: &Desk, key: &str, link: Option<Link>) -> Self {
        let sources = desk.sources.sources();
        let under = proofs::under(&sources.files, key);
        let range = match &under {
            Under::One(stated) => {
                let text =
                    sources.files.iter().find(|(file, _)| *file == stated.file).and_then(|(_, text)| text.as_ref());
                text.and_then(|text| markup::stated(Kind::of(&stated.file), text, &stated.label))
            }
            _ => None,
        };
        let lean = link.as_ref().map(|link| {
            let text = lean_text(&link.file, &desk.lean);
            link.lean_now(text.as_deref().map_err(Clone::clone))
        });
        let paper = desk.paper.clone();
        Self { key: key.to_owned(), paper, under, range, has_unknown: sources.has_unknown, link, lean }
    }

    fn statement(&self) -> Option<Statement> {
        self.link.as_ref().map(|link| link.paper_now(&self.under))
    }

    /// The declaration, if the link may be followed without a word.
    fn is_good(&self) -> Option<&Listed> {
        let (declaration, now) = self.lean.as_ref()?;
        let is_same = matches!(declaration, Declaration::Same | Declaration::OtherProof(_));
        let is_certain = self.statement() == Some(Statement::Same) && !self.has_unknown;
        now.as_ref().filter(|_| is_same && is_certain)
    }

    /// Where the statement is, if one may go there from Lean without a word. What became
    /// of the declaration is seen there.
    fn way_back(&self) -> Option<(&proofs::Stated, &Range<usize>)> {
        let is_same = self.statement().is_none_or(|statement| statement == Statement::Same);
        match (&self.under, &self.range) {
            (Under::One(stated), Some(range)) if is_same && !self.has_unknown => Some((stated, range)),
            _ => None,
        }
    }

    /// How it stands, in a few words.
    fn state(&self) -> &'static str {
        match (self.statement(), self.lean.as_ref().map(|(declaration, _)| declaration)) {
            (None, _) | (_, None) => "Not linked",
            (Some(Statement::Missing), _) => "The label is not there",
            (Some(Statement::Several(_)), _) => "The label is given more than once",
            (Some(Statement::Unread(_)), _) => "A source cannot be read",
            (_, Some(Declaration::Missing)) => "The declaration is not there",
            (_, Some(Declaration::Several(_))) => "The declaration is there more than once",
            (_, Some(Declaration::Unread(_))) => "The Lean file cannot be read",
            (Some(Statement::Changed(_)), Some(Declaration::Changed(_))) => "Both statements changed",
            (Some(Statement::Changed(_)), _) => "The statement changed",
            (_, Some(Declaration::Changed(_))) => "The Lean statement changed",
            (_, Some(Declaration::Unsure(_))) => "The Lean declaration changed",
            _ if self.has_unknown => "Not certain",
            (_, Some(Declaration::OtherProof(_))) => "The proof changed",
            _ => "As it was linked",
        }
    }

    /// What that means, in full.
    fn told(&self, name: impl Fn(&Path) -> String) -> String {
        let Some(link) = &self.link else { return String::new() };
        let mut said = Vec::new();
        match self.statement() {
            Some(Statement::Changed(_)) => {
                said.push(format!("The statement under {} is not what it was when you linked it.", self.key));
            }
            Some(Statement::Missing) => said.push(format!("No statement of the paper has the label {} now.", self.key)),
            Some(Statement::Several(count)) => said.push(format!(
                "The label {} is given {count} times, so it is not certain which statement is meant. Give the others \
                 a different one.",
                self.key
            )),
            Some(Statement::Unread(file)) => {
                said.push(format!("{} cannot be read, and the label could be there as well.", name(&file)))
            }
            Some(Statement::Same) if self.has_unknown => said.push(
                "Some of the paper is read by a name that only TeX can make out, so it is not certain that no other \
                 statement has this label."
                    .into(),
            ),
            _ => {}
        }
        let file = name(&link.file);
        match self.lean.as_ref().map(|(declaration, _)| declaration) {
            Some(Declaration::Changed(_)) => {
                said.push(format!("What {} says in {file} is not what it was when you linked it.", link.name));
            }
            Some(Declaration::Unsure(_)) => said.push(format!(
                "{} was changed in {file}, and it cannot be told whether that was its proof only.",
                link.name
            )),
            Some(Declaration::Missing) => said.push(format!("{file} does not declare {} any more.", link.name)),
            Some(Declaration::Several(count)) => said.push(format!("{file} declares {} {count} times.", link.name)),
            Some(Declaration::Unread(reason)) => said.push(format!("{file} cannot be read: {}", reason)),
            Some(Declaration::OtherProof(_)) => said.push(format!(
                "The proof of {} was changed, and what it says was not. Whether it still holds is for Lean to check.",
                link.name
            )),
            _ => {}
        }
        if said.is_empty() {
            said.push(format!("{} is linked to {} in {file}. Both say what they said then.", self.key, link.name));
        }
        said.join(" ")
    }
}

/// Everything that is to be read, for a thread.
struct Desk {
    paper: PathBuf,
    sources: shelf::Desk,
    /// The Lean files that are open, as they are on the screen.
    lean: Vec<(PathBuf, String)>,
}

impl Shell {
    fn proof_desk(&self) -> Option<Desk> {
        let sources = self.shelf_desk()?;
        let lean = self.lean.files.with_untracked(|all| all.iter().map(|one| one.file.clone()).collect::<Vec<_>>());
        let lean = lean.into_iter().map(|file| (file.path(), file.text())).collect();
        Some(Desk { paper: sources.main.clone()?, sources, lean })
    }

    /// Read what there is of a statement now. `then` hears of it unless something else
    /// was asked for meanwhile.
    fn check(self: &Rc<Self>, key: &str, then: impl FnOnce(&Rc<Self>, Checked) + 'static) {
        let Some(desk) = self.proof_desk() else { return self.tell("Open the paper first, whose statement this is.") };
        let link = match self.link_of(&desk.paper, key) {
            Ok(link) => link,
            Err(reason) => return self.tell(reason),
        };
        let turn = self.asking.get() + 1;
        self.asking.set(turn);
        let (shell, root, key) = (self.clone(), self.folder.get_untracked(), key.to_owned());
        let then = Cell::new(Some(then));
        let read = self.scope.create_sender(move |checked: Checked| {
            let is_wanted = shell.asking.get() == turn && shell.folder.get_untracked() == root;
            if let Some(then) = then.take().filter(|_| is_wanted) {
                then(&shell, checked);
            }
        });
        std::thread::spawn(move || read(Checked::read(&desk, &key, link)));
    }

    fn link_of(&self, paper: &Path, key: &str) -> Result<Option<Link>, String> {
        let found = self.state.proofs().and_then(|proofs| proofs.of(&self.notes_scope(), paper, key));
        found.map_err(|error| error.to_string())
    }

    /// Say something where it is seen.
    fn tell(&self, said: impl Into<String>) {
        let said = said.into();
        let front = Effect::untrack(|| self.front_source());
        match (
            Effect::untrack(|| self.lean.front_file().filter(|_| self.is_lean())),
            front,
            self.session.get_untracked(),
        ) {
            (Some(file), ..) if self.is_in_tabs() => file.view.say(&said),
            (_, Some(source), _) if self.is_in_tabs() => source.writing.say(source.caret()..source.caret(), said),
            (.., Some(session)) => session.tell(said),
            _ => self.trouble.set(Some(said)),
        }
    }

    // From the paper

    /// The labels of the statements that an offset of a source is in.
    fn statements_at(&self, source: &SourceView, offset: usize) -> Vec<String> {
        labels_around(source.kind.get_untracked(), &source.file.text(), offset)
    }

    /// Go to the proof of the statement at the caret, or link it to one.
    pub fn proof_at_caret(self: &Rc<Self>, source: &Rc<SourceView>) {
        self.proof_of_one(self.statements_at(source, source.caret()));
    }

    fn proof_of_one(self: &Rc<Self>, keys: Vec<String>) {
        match &keys[..] {
            [] => self.tell(NO_LABEL),
            [key] => self.view_proof(key),
            _ => self.tell(format!(
                "Several labels are here: {}. Put the caret into the one that is meant.",
                keys.join(", ")
            )),
        }
    }

    /// The labels of what is pointed at on the pages, as the sources have them now.
    fn statements_on_page(&self, document: &Document, pointed: &Pointed) -> Result<Vec<String>, String> {
        let Some(build) = document.build() else { return Ok(Vec::new()) };
        if build.detached {
            return Err(OLDER.into());
        }
        let labels = statements::labels_of(build, &statements::sources_of(document, build, pointed));
        let mut keys = Vec::new();
        for label in labels {
            let label = self.label_now(&build.sources[label.file], label.range)?;
            if markup::stated(Kind::of(&label.file), &label.text, &label.range).is_some() {
                keys.push(label.key().to_owned());
            }
        }
        Ok(keys)
    }

    pub fn proof_on_page(self: &Rc<Self>, session: &Rc<Session>, document: &Document, pointed: &Pointed) {
        session.viewer.reader.leave_full();
        match self.statements_on_page(document, pointed) {
            Ok(keys) => self.proof_of_one(keys),
            Err(reason) => session.tell(reason),
        }
    }

    /// Go to the declaration that a statement is linked to. Without one, ask for it.
    fn view_proof(self: &Rc<Self>, key: &str) {
        let left = self.before_proof();
        self.check(key, move |shell, checked| {
            if checked.link.is_none() {
                return shell.choose_declaration(checked);
            }
            match checked.is_good() {
                Some(listed) => {
                    let is_other = matches!(checked.lean, Some((Declaration::OtherProof(_), _)));
                    shell.show_declaration(&checked, listed, left, is_other);
                }
                None => shell.review(checked, left),
            }
        });
    }

    fn show_declaration(self: &Rc<Self>, checked: &Checked, listed: &Listed, left: BeforeProof, is_other: bool) {
        let from_lean = Effect::untrack(|| self.is_lean());
        if !from_lean {
            self.leave_spot();
        }
        let Some(file) = self.lean.open(&listed.file) else { return };
        // From here on, the way back is the way to the statement.
        self.lean.trail.update(Vec::clear);
        self.followed.replace(Some((checked.key.clone(), left)));
        // It was found in the text that is open, or in the one that has just been opened.
        let text = file.file.text();
        let now = proofs::declared(&file.workspace.root, &listed.file, &text);
        let mut now = now.into_iter().filter(|one| one.name == listed.name);
        match (now.next(), now.next()) {
            (Some(one), None) => {
                file.view.reveal(one.place.start);
                if is_other {
                    const OTHER: &str = "This proof was changed since you linked it. What it says was not. Lean checks the file as it is.";
                    let view = file.view.clone();
                    Timer::after(std::time::Duration::from_millis(120), move || view.say(OTHER));
                }
            }
            _ => file.view.say("This file has changed. Look at the link again."),
        }
    }

    /// Have the author choose the declaration that a statement corresponds to.
    fn choose_declaration(self: &Rc<Self>, checked: Checked) {
        let stated = match &checked.under {
            Under::One(stated) if !checked.has_unknown => stated.clone(),
            Under::One(_) => return self.tell(checked_unknown()),
            Under::NoStatement => return self.tell(NO_LABEL),
            Under::Nothing => {
                return self.tell(format!("The paper does not read a source with the label {}.", checked.key));
            }
            Under::Several(count) => {
                return self.tell(format!(
                    "The label {} is given {count} times, so a link could not tell which statement is meant. Give the \
                     others a different one first.",
                    checked.key
                ));
            }
            Under::Unread(file) => {
                return self.tell(format!(
                    "{} cannot be read, and the label could be there as well.",
                    self.sources.name(file)
                ));
            }
        };
        let Some(folder) = self.folder.get_untracked() else { return };
        let open = Effect::untrack(|| self.open_texts());
        // What was looked at last is likely meant, so it comes first.
        let front = self.lean.files.with_untracked(|all| all.last().map(|file| file.file.path()));
        let about = (format!("{} in {}", checked.key, self.sources.name(&stated.file)), stated.text.clone());
        let known: Rc<RefCell<Vec<(Listed, PathBuf)>>> = Rc::default();
        let listed = known.clone();
        let choose = move |shell: &Rc<Self>, at: usize| {
            let chosen = listed.borrow().get(at).cloned();
            if let Some((listed, root)) = chosen {
                shell.link(&checked, &stated.text, listed, root);
            }
        };
        let title = "Which Lean declaration corresponds to it?".to_owned();
        let list = self.show_in_lean(title, Vec::new(), READING.into(), Some(about), Some(Rc::new(choose)));
        let read = self.scope.create_sender(move |found: Vec<(Listed, Hit, PathBuf)>| {
            const SAID: &str =
                "You say that the two correspond. It is not checked, and nothing is written to the paper.";
            const NONE: &str = "This folder has no Lean project with a declaration that could be linked.";
            let said = if found.is_empty() { NONE } else { SAID };
            let (hits, all) = found.into_iter().map(|(listed, hit, root)| (hit, (listed, root))).unzip();
            known.replace(all);
            list.add(hits, said.into());
        });
        std::thread::spawn(move || {
            let mut found: Vec<(Listed, Hit, PathBuf)> = Vec::new();
            for root in lean_roots(&folder) {
                found.extend(declarations(&root, &open).into_iter().map(|(listed, hit)| (listed, hit, root.clone())));
            }
            found.sort_by_key(|(listed, ..)| front.as_ref() != Some(&listed.file));
            // The list has every place once, and a choice is told by its number in it.
            let mut seen = HashSet::new();
            found.retain(|(_, hit, _)| seen.insert(hit.place.clone()));
            read(found);
        });
    }

    /// Keep what the author chose, if both are still what they were shown.
    fn link(self: &Rc<Self>, shown: &Checked, stated: &str, listed: Listed, root: PathBuf) {
        let (stated, over) = (stated.to_owned(), shown.link.as_ref().map(|link| (link.number, link.revision)));
        let open = Effect::untrack(|| self.open_texts());
        self.check(&shown.key, move |shell, now| {
            let is_same = matches!(&now.under, Under::One(one) if one.text == stated) && !now.has_unknown;
            if !is_same {
                return shell.tell("The statement has changed since the list was made. Nothing was linked.");
            }
            let text = lean_text(&listed.file, &open);
            let own = text.map(|text| proofs::declared(&root, &listed.file, &text)).unwrap_or_default();
            let mut own = own.into_iter().filter(|one| one.name == listed.name);
            let (Some(one), None) = (own.next(), own.next()) else {
                return shell.tell(format!("{} is not declared once in its file. Nothing was linked.", listed.name));
            };
            if one.said != listed.said {
                return shell.tell(format!("{} has changed since the list was made. Nothing was linked.", listed.name));
            }
            let new = New { paper: &now.paper, label: &now.key, statement: &stated, lean: &root, listed: &one };
            let done = shell.state.proofs().and_then(|proofs| proofs.link(&shell.notes_scope(), &new, over));
            match done {
                Ok(link) => shell.tell(format!("{} is linked to {}. {KEYS} leads there and back.", now.key, link.name)),
                Err(error) => shell.tell(format!("Nothing was linked: {error}")),
            }
        });
    }

    // What became of a link

    /// Look at the link of a statement, whatever became of it.
    fn review_of(self: &Rc<Self>, key: &str) {
        let left = self.before_proof();
        self.check(key, move |shell, checked| match checked.link {
            Some(_) => shell.review(checked, left),
            None => shell.tell(format!("{} is not linked to Lean.", checked.key)),
        });
    }

    /// Show what was linked and what it is now. The author decides.
    fn review(self: &Rc<Self>, checked: Checked, left: BeforeProof) {
        let (Some(link), Some((declaration, now))) = (checked.link.clone(), checked.lean.clone()) else { return };
        let title = match checked.is_good() {
            Some(_) => format!("{} and {}", checked.key, link.name),
            None => format!("Look at the link of {} again", checked.key),
        };
        let told = checked.told(|path| self.sources.name(path));
        let mut question = Question::new(title, told, "Leave it");
        let statement = checked.statement();
        if let Some(Statement::Changed(text)) = &statement {
            question = question.quoting("The paper said", &*link.statement).quoting("It says now", text);
        } else {
            question = question.quoting("The paper said when it was linked", &*link.statement);
        }
        let with = |said: &proofs::Said| match said.context.is_empty() {
            true => said.statement.clone(),
            false => format!("{}\n\nwith {}", said.statement, said.context.join("\n")),
        };
        match &declaration {
            Declaration::Changed(new) | Declaration::Unsure(new) => {
                question = question.quoting("Lean said", with(&link.said)).quoting("It says now", with(&new.said));
            }
            _ => question = question.quoting("Lean said when it was linked", with(&link.said)),
        }
        let unlinked = link.clone();
        question = question.also("Unlink", move |shell| {
            match shell.state.proofs().and_then(|proofs| proofs.unlink(&unlinked)) {
                Ok(()) => shell.tell(format!("{} is not linked to Lean any more.", unlinked.label)),
                Err(error) => shell.tell(error.to_string()),
            }
        });
        // Without the statement there is nothing that could be linked again.
        if matches!(checked.under, Under::One(_)) {
            let again = checked.clone();
            question = question.also("Link another", move |shell| {
                // Everything is read again, since the question may have waited long.
                let shown = again.clone();
                shell.check(&again.key, move |shell, now| {
                    if now.link == shown.link {
                        shell.choose_declaration(now)
                    } else {
                        shell.review(now, shell.before_proof())
                    }
                });
            });
        }
        // From Lean, the other side is the paper, whatever became of the declaration.
        let is_in_lean = Effect::untrack(|| self.is_lean());
        if matches!(checked.under, Under::One(_)) && is_in_lean {
            let key = checked.key.clone();
            question = question.also("Show in the paper", move |shell| {
                shell.check(&key, |shell, now| match &now.under {
                    Under::One(stated) => shell.go_to_stated(stated),
                    _ => shell.review(now, shell.before_proof()),
                });
            });
        }
        if let Some(listed) = now {
            let (shown, there) = (checked.clone(), listed.clone());
            if !is_in_lean {
                question = question.also("Show in Lean", move |shell| {
                    shell.show_declaration(&shown, &there, left.clone(), false);
                });
            }
            let is_other = matches!(statement, Some(Statement::Changed(_))) || declaration != Declaration::Same;
            if let Under::One(stated) = &checked.under
                && is_other
                && !checked.has_unknown
            {
                let (shown, stated, root) = (checked.clone(), stated.text.clone(), link.lean.clone());
                question = question.or("They still correspond", move |shell| {
                    shell.link(&shown, &stated, listed.clone(), root.clone());
                });
            }
        }
        self.ask(question);
    }

    /// List all statements of the paper that are linked, and how each stands.
    pub fn list_links(self: &Rc<Self>) {
        let Some(desk) = self.proof_desk() else { return };
        let links = self.state.proofs().and_then(|proofs| proofs.of_paper(&self.notes_scope(), &desk.paper));
        let links = match links {
            Ok(links) if links.is_empty() => return self.tell("No statement of this paper is linked to Lean yet."),
            Ok(links) => links,
            Err(error) => return self.tell(error.to_string()),
        };
        let turn = self.asking.get() + 1;
        self.asking.set(turn);
        let shell = self.clone();
        let read = self.scope.create_sender(move |all: Vec<Checked>| {
            if shell.asking.get() != turn {
                return;
            }
            let hit = |checked: &Checked| {
                let link = checked.link.as_ref()?;
                // Where the statement is now, or the paper if it is nowhere.
                let (file, span) = match (&checked.under, &checked.range) {
                    (Under::One(stated), Some(_)) => {
                        let text = desk_text(&shell, &stated.file)?;
                        let lines = Lines::of(&text);
                        let span =
                            Span { start: lines.position(stated.label.start), end: lines.position(stated.label.end) };
                        (stated.file.clone(), span)
                    }
                    _ => (checked.paper.clone(), Span::default()),
                };
                let name = shell.sources.name(&file);
                let whole = format!("{}\n\n{}", link.statement, link.said.statement);
                let title = format!("{} ↔ {}", checked.key, link.name);
                Some(Hit::named(Place { file, span }, String::new(), title, &name, checked.state().into(), whole))
            };
            let (hits, keys): (Vec<_>, Vec<_>) =
                all.iter().filter_map(|one| Some((hit(one)?, one.key.clone()))).unzip();
            let good = all.iter().filter(|one| one.is_good().is_some()).count();
            let said = format!("{good} of {} are as they were linked.", keys.len());
            let choose = move |shell: &Rc<Self>, at: usize| shell.review_of(&keys[at]);
            shell.show_in_lean("Statements linked to Lean".into(), hits, said, None, Some(Rc::new(choose)));
        });
        std::thread::spawn(move || {
            read(links.into_iter().map(|link| Checked::read(&desk, &link.label.clone(), Some(link))).collect());
        });
    }

    fn has_links(&self) -> bool {
        let paper = self.session.get_untracked().map(|session| session.paper.path());
        paper.is_some_and(|paper| {
            let links = self.state.proofs().and_then(|proofs| proofs.of_paper(&self.notes_scope(), &paper));
            links.is_ok_and(|links| !links.is_empty())
        })
    }

    // Back from Lean

    /// The links that lead to the declaration at the caret of a Lean file.
    fn links_to(&self, file: &LeanFile) -> Vec<Link> {
        let (text, path) = (file.file.text(), file.file.path());
        let caret = text.floor_char_boundary(file.view.caret.get_untracked());
        let Some(here) = proofs::declared_at(&file.workspace.root, &path, &text, caret) else { return Vec::new() };
        let paper = self.session.get_untracked().map(|session| session.paper.path());
        let all = paper
            .and_then(|paper| self.state.proofs().and_then(|proofs| proofs.of_paper(&self.notes_scope(), &paper)).ok());
        let leads_here = |link: &Link| link.name == here.name && is_same(&link.file, &path);
        all.unwrap_or_default().into_iter().filter(leads_here).collect()
    }

    /// Go to the statement that the declaration at the caret is linked to or, from
    /// anywhere else in Lean, to the one whose proof was looked at last.
    pub fn back_to_statement(self: &Rc<Self>, file: &Rc<LeanFile>) {
        let links = self.links_to(file);
        let followed = self.followed.borrow().as_ref().map(|(key, _)| key.clone());
        match &links[..] {
            [link] => self.show_statement(&link.label.clone()),
            [] => match followed {
                Some(key) => self.show_statement(&key),
                None => file.view.say("No statement of the paper is linked to the declaration here."),
            },
            // It came from one of them.
            several if followed.as_ref().is_some_and(|key| several.iter().any(|link| link.label == *key)) => {
                self.show_statement(&followed.unwrap_or_default());
            }
            _ => self.list_links(),
        }
    }

    fn show_statement(self: &Rc<Self>, key: &str) {
        self.check(key, |shell, checked| {
            let Some((stated, range)) = checked.way_back() else {
                return match checked.link {
                    Some(_) => shell.review(checked, shell.before_proof()),
                    None => shell.tell(format!("It is not certain which statement {} is now.", checked.key)),
                };
            };
            let left =
                shell.followed.borrow().as_ref().filter(|(key, _)| *key == checked.key).map(|(_, left)| left.clone());
            shell.lean.trail.update(Vec::clear);
            if left.is_some_and(|left| shell.back_from_proof(&left, &stated.file, range)) {
                return;
            }
            shell.go_to_stated(stated);
        });
    }

    fn go_to_stated(self: &Rc<Self>, stated: &proofs::Stated) {
        let Some(text) = desk_text(self, &stated.file) else { return };
        let lines = Lines::of(&text);
        // The label is what is known of it, and its line is in the statement.
        let span = Span { start: lines.position(stated.label.start), end: lines.position(stated.label.end) };
        self.go_to(&Place { file: stated.file.clone(), span });
    }

    // Menus

    /// What can be done with the link of a statement, in the menu of its source.
    pub fn proof_rows(self: &Rc<Self>, mut menu: Menu, source: &Rc<SourceView>) -> Menu {
        let keys = self.statements_at(source, source.caret());
        let asked = source.clone();
        let act = move |shell: &Rc<Self>| shell.proof_at_caret(&asked);
        let has_lean =
            self.folder.with_untracked(|folder| folder.as_deref().is_some_and(|root| !near_roots(root).is_empty()));
        if !keys.is_empty() || has_lean {
            menu = self.rows_for(menu, &keys, act);
        }
        menu
    }

    fn rows_for(self: &Rc<Self>, mut menu: Menu, keys: &[String], act: impl Fn(&Rc<Self>) + 'static) -> Menu {
        let paper = self.session.get_untracked().map(|session| session.paper.path());
        let Some(paper) = paper else { return menu };
        let is_linked = |key: &String| self.link_of(&paper, key).is_ok_and(|link| link.is_some());
        let linked = keys.iter().find(|key| is_linked(key)).cloned();
        menu = menu.row(if linked.is_some() { "View Lean proof" } else { "Link Lean proof…" }, KEYS, act);
        if let Some(key) = linked {
            menu = menu.row("Look at the Lean link…", "", move |shell| shell.review_of(&key));
        }
        if self.has_links() {
            menu = menu.row("All Lean links…", "", Self::list_links);
        }
        menu
    }

    /// The same for what is pointed at on the pages.
    pub fn proof_rows_on_page(
        self: &Rc<Self>,
        menu: Menu,
        session: &Rc<Session>,
        document: &Arc<Document>,
        pointed: Pointed,
    ) -> Menu {
        let keys = self.statements_on_page(document, &pointed);
        if keys.as_ref().is_ok_and(Vec::is_empty) {
            return menu;
        }
        let (session, document) = (session.clone(), document.clone());
        self.rows_for(menu, &keys.unwrap_or_default(), move |shell| shell.proof_on_page(&session, &document, &pointed))
    }

    /// The way back from a Lean file, in its menu.
    pub fn linked_rows(self: &Rc<Self>, mut menu: Menu, file: &Rc<LeanFile>) -> Menu {
        let links = self.links_to(file);
        let followed = self.followed.borrow().as_ref().map(|(key, _)| key.clone());
        let key = if let [link] = &links[..] { Some(link.label.clone()) } else { followed };
        let is_any = key.is_some() || !links.is_empty();
        if is_any {
            let label = key.map_or_else(|| "Go to the statement".to_owned(), |key| format!("Go to {key} in the paper"));
            let file = file.clone();
            menu = menu.row(label, KEYS, move |shell| shell.back_to_statement(&file));
        }
        if self.has_links() {
            menu = menu.row("All Lean links…", "", Self::list_links);
        }
        menu
    }

    /// A file or a folder of the project was moved here.
    pub fn links_follow(&self, from: &Path, to: &Path) {
        let moved = self.state.proofs().and_then(|proofs| proofs.moved(&self.notes_scope(), from, to));
        if let Err(error) = moved {
            self.trouble.set(Some(format!("The links to Lean could not follow what was moved: {error}")));
        }
    }
}

fn checked_unknown() -> &'static str {
    "Some of the paper is read by a name that only TeX can make out, so it is not certain that no other statement has \
     this label. Nothing was linked."
}

fn desk_text(shell: &Shell, file: &Path) -> Option<String> {
    shell.sources.text_of(file).or_else(|| Some(exposition_workspace::files::load(file).ok()?.text))
}

/// The Lean projects at a folder and right below it. This looks at two levels only, so
/// it can be done while a menu opens.
fn near_roots(folder: &Path) -> Vec<PathBuf> {
    let is_root = |folder: &Path| root_of(&folder.join("x")).as_deref() == Some(folder);
    if is_root(folder) {
        return vec![folder.to_path_buf()];
    }
    let inside = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = inside.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path());
    let mut found: Vec<PathBuf> = folders.filter(|folder| is_root(folder)).collect();
    found.sort();
    found
}

/// All Lean projects in a folder, none of them inside of another one.
fn lean_roots(folder: &Path) -> Vec<PathBuf> {
    let mut found = near_roots(folder);
    if found.first().is_some_and(|root| root == folder) {
        return found;
    }
    const MOST: usize = 20_000;
    for entry in project::walk(folder, MOST, || false) {
        let path = entry.path;
        if path.extension().is_some_and(|ending| ending == "lean")
            && let Some(root) = root_of(&path).filter(|root| root.starts_with(folder))
            && !found.contains(&root)
        {
            found.push(root);
        }
    }
    found
}

/// The labels of the statement that an offset of a manuscript is in, or at the edge of.
fn labels_around(kind: Kind, text: &str, offset: usize) -> Vec<String> {
    if !kind.is_manuscript() {
        return Vec::new();
    }
    let labels = Labelled::of(kind, text).stated_at(offset);
    labels.into_iter().map(|label| text[label].trim().to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use exposition_workspace::proofs::Proofs;
    use exposition_workspace::research::library::Scope;

    use super::*;

    const LEAN: &str = "namespace Paper\ntheorem pair (n : Nat) (h : 0 < n) : n = n ∧ 0 < n := by\n  exact ⟨rfl, h⟩\n\
                        end Paper\nnamespace Other\ntheorem pair (n : Nat) : n = n := rfl\nend Other\n";

    #[test]
    fn a_statement_is_found_from_every_place_in_it() {
        let tex = "Words.\n\\begin{theorem}\\label{a}\nIf $𝔽$.\n\\end{theorem}\n\nMore.\n";
        let typst = "Words.\n#theorem[If $𝔽$.] <a>\n\nMore.\n";
        for (kind, text, first, last) in
            [(Kind::Tex, tex, "\\begin", "\\end{theorem}"), (Kind::Typst, typst, "#", "<a>")]
        {
            let range = text.find(first).unwrap()..text.find(last).unwrap() + last.len();
            for offset in (0..=text.len()).filter(|offset| text.is_char_boundary(*offset)) {
                let found = labels_around(kind, text, offset);
                let is_at = range.start <= offset && offset <= range.end;
                assert_eq!(found.is_empty(), !is_at, "{kind:?} at {offset}: {:?}", &text[offset..]);
            }
        }
    }

    /// A paper in two chapters, and what is not saved yet.
    struct Paper {
        folder: tempfile::TempDir,
        ending: &'static str,
        open: HashMap<PathBuf, String>,
        lean: Vec<(PathBuf, String)>,
    }

    impl Paper {
        fn new(ending: &'static str) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let main = match ending {
                "tex" => "\\input{four}\n\\input{five}\n",
                _ => "#include \"four.typ\"\n#include \"five.typ\"\n",
            };
            std::fs::write(folder.path().join(format!("main.{ending}")), main).unwrap();
            let paper = Self { folder, ending, open: HashMap::new(), lean: Vec::new() };
            paper.save("four", &format!("{}\n{}", paper.theorem("pair", "n > 0"), paper.theorem("near", "n > n - 1")));
            paper.save("five", "Two conclusions.\n");
            std::fs::write(paper.root().join("Study.lean"), LEAN).unwrap();
            paper
        }

        fn root(&self) -> &Path {
            self.folder.path()
        }

        fn theorem(&self, label: &str, says: &str) -> String {
            match self.ending {
                "tex" => format!("\\begin{{theorem}}\\label{{thm:{label}}}\nIf ${says}$.\n\\end{{theorem}}\n"),
                _ => format!("#theorem[If ${says}$.] <thm:{label}>\n"),
            }
        }

        fn save(&self, chapter: &str, text: &str) {
            std::fs::write(self.root().join(format!("{chapter}.{}", self.ending)), text).unwrap();
        }

        fn type_in(&mut self, chapter: &str, text: &str) {
            self.open.insert(self.root().join(format!("{chapter}.{}", self.ending)), text.into());
        }

        fn check(&self, key: &str, link: Option<Link>) -> Checked {
            let main = self.root().join(format!("main.{}", self.ending));
            let sources = shelf::Desk {
                root: self.root().into(),
                main: Some(main.clone()),
                open: Arc::new(self.open.clone()),
                known: shelf::Known::default(),
            };
            Checked::read(&Desk { paper: main, sources, lean: self.lean.clone() }, key, link)
        }
    }

    fn linked(paper: &Paper) -> Link {
        let checked = paper.check("thm:pair", None);
        let Under::One(stated) = &checked.under else { panic!("one statement") };
        let listed = proofs::declared(paper.root(), &paper.root().join("Study.lean"), LEAN).remove(0);
        assert_eq!(listed.name, "Paper.pair");
        let state = tempfile::tempdir().unwrap();
        let proofs = Proofs::open(state.path()).unwrap();
        let new = New {
            paper: &checked.paper,
            label: "thm:pair",
            statement: &stated.text,
            lean: paper.root(),
            listed: &listed,
        };
        proofs.link(&Scope::project(paper.root()), &new, None).unwrap()
    }

    #[test]
    fn a_link_leads_on_only_while_both_say_what_they_said() {
        for ending in ["tex", "typ"] {
            let mut paper = Paper::new(ending);
            let link = linked(&paper);
            let is_good = |paper: &Paper| paper.check("thm:pair", Some(link.clone())).is_good().is_some();
            assert!(is_good(&paper), "{ending}");
            assert!(paper.check("thm:pair", Some(link.clone())).way_back().is_some());

            // The theorem is moved to the next chapter, and nothing of it is saved yet.
            let (pair, near) = (paper.theorem("pair", "n > 0"), paper.theorem("near", "n > n - 1"));
            paper.type_in("four", &near);
            assert_eq!(paper.check("thm:pair", Some(link.clone())).statement(), Some(Statement::Missing));
            paper.type_in("five", &format!("Two conclusions.\n\n{pair}"));
            let now = paper.check("thm:pair", Some(link.clone()));
            assert!(now.is_good().is_some_and(|listed| listed.name == "Paper.pair"));
            assert!(matches!(&now.under, Under::One(stated) if stated.file.ends_with(format!("five.{ending}"))));

            // The one that has its number now gets its label, too, and then alone.
            let reused = near.replace("thm:near", "thm:pair");
            paper.type_in("four", &reused);
            assert_eq!(paper.check("thm:pair", Some(link.clone())).statement(), Some(Statement::Several(2)));
            paper.type_in("five", "Two conclusions.\n");
            let now = paper.check("thm:pair", Some(link.clone()));
            assert!(matches!(now.statement(), Some(Statement::Changed(_))) && now.is_good().is_none());
            assert_eq!(now.state(), "The statement changed");
            // The way back does not lead to it either.
            assert!(now.way_back().is_none());

            // A chapter is gone. What was in it is not known.
            paper.open.clear();
            std::fs::remove_file(paper.root().join(format!("five.{ending}"))).unwrap();
            assert!(!is_good(&paper));
        }
    }

    #[test]
    fn what_changed_in_lean_is_told_apart() {
        let mut paper = Paper::new("tex");
        let link = linked(&paper);
        let file = paper.root().join("Study.lean");
        let states = [
            (LEAN.replace("⟨rfl, h⟩", "by simp [h]"), "The proof changed", true),
            (LEAN.replace("0 < n)", "1 < n)"), "The Lean statement changed", false),
            (LEAN.replacen("theorem pair", "theorem couple", 1), "The declaration is not there", false),
            (LEAN.into(), "As it was linked", true),
        ];
        for (text, state, is_good) in states {
            paper.lean = vec![(file.clone(), text)];
            let checked = paper.check("thm:pair", Some(link.clone()));
            assert_eq!((checked.state(), checked.is_good().is_some()), (state, is_good));
            assert!(checked.way_back().is_some(), "{state}");
        }
    }

    #[test]
    fn a_source_that_only_tex_can_name_leaves_it_open() {
        let mut paper = Paper::new("tex");
        let link = linked(&paper);
        paper.type_in("five", "\\input{\\jobname-more}\n");
        let checked = paper.check("thm:pair", Some(link));
        assert!(checked.has_unknown && checked.is_good().is_none() && checked.way_back().is_none());
        assert_eq!(checked.state(), "Not certain");
    }

    #[test]
    fn lean_projects_are_found_at_the_folder_or_below_it() {
        let folder = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap();
        for name in ["proofs", "deep/er"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        assert_eq!(near_roots(&root), Vec::<PathBuf>::new());
        std::fs::write(root.join("deep/er/lean-toolchain"), "").unwrap();
        std::fs::write(root.join("deep/er/lakefile.toml"), "").unwrap();
        std::fs::write(root.join("deep/er/A.lean"), "").unwrap();
        assert_eq!(lean_roots(&root), [root.join("deep").join("er")]);
        std::fs::write(root.join("proofs/lean-toolchain"), "").unwrap();
        std::fs::write(root.join("proofs/lakefile.toml"), "").unwrap();
        assert_eq!(lean_roots(&root), [root.join("proofs"), root.join("deep").join("er")]);
    }
}
