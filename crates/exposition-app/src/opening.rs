//! Opening a project and going from one to another.
//!
//! One project is open at a time. Before it is left, everything in it is saved
//! and how it was is kept. What comes next is read first, so if that fails the
//! researcher stays where they are. Only then is anything put away: the draft,
//! the paper, its pages and its conversation never come along.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::arrange::PLACE_TO_WRITE;
use exposition_workspace::lean::project::root_of;
use exposition_workspace::project::{self, Kind, Main};
use floem::prelude::*;

use crate::demo;
use crate::file::{OpenError, OpenFile, Report, SaveState, Saving};
use crate::manuscript;
use crate::over::Question;
use crate::panes::OpenDocument;
use crate::projects::{Project, Tab};
use crate::reader::is_same;
use crate::reader::reference::Reference;
use crate::restoring::were;
use crate::session::Session;
use crate::shell::{Region, Shell};
use crate::source::SourceView;
use crate::sources::OnReport;

/// What to do in a folder once it is open.
#[derive(Clone, Default)]
pub struct Wanted {
    /// The main document, if it is known already.
    pub main: Option<PathBuf>,
    /// What to bring to the front.
    pub file: Option<PathBuf>,
    /// Look for no main document. A Lean file needs none.
    pub without_main: bool,
    /// The paper is new, so writing can begin.
    pub is_new: bool,
}

impl Shell {
    // What to open

    /// Open whatever this is: a project folder, a paper, one of its files, a PDF
    /// or a Lean file.
    pub fn open(self: &Rc<Self>, path: &Path) {
        self.trouble.set(None);
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if path.is_dir() {
            return self.enter(&path, Wanted::default());
        }
        let kind = Kind::of(&path);
        let is_here = self
            .sources
            .folder
            .with_untracked(|folder| folder.as_ref().is_some_and(|folder| project::is_within(folder, &path)));
        let parent = path.parent().unwrap_or(&path).to_path_buf();
        let file = Some(path.clone());
        match kind {
            _ if !path.is_file() => self.trouble.set(Some(format!("{} is no longer there.", path.display()))),
            Kind::Pdf => {
                let is_alone = Effect::untrack(|| self.is_start());
                self.open_reference(&path);
                if is_alone {
                    self.show_alone();
                }
            }
            _ if is_here => self.open_entry(&path, kind),
            Kind::Lean => {
                let folder = root_of(&path).unwrap_or(parent);
                self.enter(&folder, Wanted { file, without_main: true, ..Wanted::default() });
            }
            Kind::Tex | Kind::Typst | Kind::Text => {
                let around = self.projects.around(&path);
                let is_its_main = |project: &Project| {
                    let main = project.main.as_deref().and_then(|main| project.path(main));
                    main.is_some_and(|main| is_same(&main, &path))
                };
                if kind.is_manuscript() && project::is_document(&path) {
                    let folder = around.filter(is_its_main).map_or(parent, |project| project.folder);
                    self.enter(&folder, Wanted { main: file.clone(), file, ..Wanted::default() });
                } else {
                    // A chapter is not a paper, so it opens in what it belongs to.
                    let includer = || project::included_from(&path).and_then(|one| Some(one.parent()?.to_path_buf()));
                    let folder = around.map(|project| project.folder).or_else(includer).unwrap_or(parent);
                    self.enter(&folder, Wanted { file, ..Wanted::default() });
                }
            }
            Kind::Folder | Kind::Other | Kind::Link => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.trouble
                    .set(Some(format!("eXposition cannot open {name}. It opens LaTeX, Typst, PDF, Lean and text.")));
            }
        }
    }

    /// Open something of the project, or bring it to the front.
    pub fn open_entry(self: &Rc<Self>, path: &Path, kind: Kind) {
        self.close_history();
        self.trouble.set(None);
        self.note.set(None);
        match kind {
            Kind::Pdf => self.open_reference(path),
            Kind::Lean => _ = self.lean.open(path),
            Kind::Tex | Kind::Typst | Kind::Text => self.open_source(path),
            Kind::Folder => {}
            Kind::Other | Kind::Link => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let what = if kind == Kind::Link { "leads to another place" } else { "is not opened here" };
                self.say(format!("{name} {what}. Right-click it to reveal it in File Explorer."));
            }
        }
    }

    fn open_source(self: &Rc<Self>, path: &Path) {
        let source = match self.sources.open(path) {
            Ok(source) => source,
            Err(error) => return self.trouble.set(Some(error.to_string())),
        };
        self.panes.show(self.front_of(&source));
        self.focus(Region::Tabs);
    }

    /// How `Panes::show` is asked for a source.
    pub fn front_of(&self, source: &Rc<SourceView>) -> Option<u64> {
        Some(source.file.number)
    }

    /// Say something about the files for a while.
    pub fn say(&self, note: String) {
        say_for_a_while(self.note, note);
    }

    // Going from one project to another

    /// Open a folder. The project that is open is left for it, unless it is the
    /// same.
    pub fn enter(self: &Rc<Self>, folder: &Path, wanted: Wanted) {
        // Without a slash at the end, so that it is one folder however it was given.
        let folder: PathBuf = folder.components().collect();
        let is_here =
            self.sources.folder.with_untracked(|known| known.as_ref().is_some_and(|known| is_same(known, &folder)));
        if !is_here {
            return self.leave_then(move |shell| shell.arrive(&folder, wanted.clone()));
        }
        match wanted.main {
            Some(main) => self.set_main(&main),
            None => {
                if let Some(file) = wanted.file {
                    self.open_entry(&file, Kind::of(&file));
                }
            }
        }
    }

    pub fn close_project(self: &Rc<Self>) {
        self.leave_then(|shell| {
            Effect::batch(|| {
                shell.put_away(None);
                shell.sources.folder.set(None);
                shell.tree.show(None, BTreeSet::new());
            });
            shell.track(None);
            shell.load_recents();
        });
    }

    /// Close everything of the project except `kept`, after noting how it was.
    fn put_away(self: &Rc<Self>, kept: Option<&Rc<SourceView>>) {
        // What lies over the window is about the project that is left. A folder can be opened
        // from outside meanwhile.
        self.close_over_unless_writing();
        self.close_history();
        self.end_stretch();
        self.save_places();
        self.record();
        self.discard(kept);
        self.last_source.take();
        self.busy.take();
        self.unread.take();
        self.forget_trail();
        Effect::batch(|| {
            self.panes.settings.set(false);
            self.panes.revealed.set(false);
            if let Some(session) = self.session.get_untracked() {
                self.session.set(None);
                session.close();
            }
            self.sources.close_all_but(kept);
            self.lean.close_all();
            for reference in self.references.get_untracked() {
                self.panes.give_up(&OpenDocument::Reference(reference));
            }
            self.vanished.set(None);
            self.candidates.set(Vec::new());
            self.note.set(None);
            self.trouble.set(None);
        });
    }

    /// Open a project once what was open may be left.
    pub fn arrive(self: &Rc<Self>, folder: &Path, wanted: Wanted) {
        if let Err(error) = project::list(folder) {
            return self.trouble.set(Some(format!("{} cannot be opened: {error}", folder.display())));
        }
        let known = self.projects.find(folder).unwrap_or_default();
        let remembered = known.main.as_deref().and_then(|main| known.path(main));
        let (mut vanished, mut candidates) = (None, Vec::new());
        let main = match (wanted.main.clone(), remembered) {
            (Some(main), _) => Some(main),
            (None, Some(main)) if main.is_file() => Some(main),
            (None, Some(main)) => {
                vanished = Some(main);
                None
            }
            (None, None) if wanted.without_main => None,
            (None, None) => match project::main_document(folder) {
                Main::One(main) => Some(main),
                Main::Several(several) => {
                    candidates = several;
                    None
                }
                Main::None => None,
            },
        };
        let (mut trouble, mut unread) = (None, None);
        // One that is open here already comes along.
        let source =
            match main.as_deref().map(|main| self.sources.find(main).map_or_else(|| self.sources.load(main, true), Ok))
            {
                Some(Ok(source)) => Some(source),
                Some(Err(error @ OpenError::InUse(_))) => return self.trouble.set(Some(error.to_string())),
                Some(Err(error)) => {
                    trouble = Some(error.to_string());
                    unread = main.clone();
                    None
                }
                None => None,
            };
        let open: BTreeSet<PathBuf> =
            known.open.iter().filter_map(|path| known.path(path)).filter(|p| p.is_dir()).collect();
        Effect::batch(|| {
            self.put_away(source.as_ref());
            self.unread.replace(unread);
            self.sources.folder.set(Some(folder.to_path_buf()));
            self.tree.show(Some(folder), open);
            self.vanished.set(vanished);
            self.candidates.set(candidates);
            self.trouble.set(trouble);
            self.bring_back(&known, source.as_ref());
            if let Some(source) = &source {
                if wanted.is_new
                    && let Some(at) = source.file.text().find(PLACE_TO_WRITE)
                {
                    source.start_with(at..at + PLACE_TO_WRITE.len());
                }
                self.begin(source);
            }
            let front = known.front.as_deref().and_then(|front| known.path(front));
            let front = front.and_then(|front| self.sources.find(&front)).or(source);
            // While a paper is worked with, nothing else tells which text was the last.
            self.last_source.replace(front.as_ref().map(|front| front.file.path()));
            let paper = self.panes.paper_in_use();
            self.panes.bring_forward(paper.or(front.map(|front| front.file.number)));
            if let Some(paper) = paper {
                self.panes.draw(paper);
            }
        });
        self.track(Some(folder));
        self.look_for_lost_notes(folder);
        if self.is_recorded(folder) {
            self.projects.opened(folder);
            self.record();
        }
        self.load_recents();
        if let Some(file) = &wanted.file {
            self.open_entry(file, Kind::of(file));
        }
        self.focus(self.main_region());
    }

    /// Open the sources and the PDFs that were open, as they were left and where they were. What is gone is passed over,
    /// and so is a source that another window has. Lean files stay closed, since each would start its server.
    fn bring_back(self: &Rc<Self>, known: &Project, main: Option<&Rc<SourceView>>) {
        if let Some(main) = main.filter(|main| self.sources.find(&main.file.path()).is_none()) {
            self.panes.open(OpenDocument::Source(main.clone()));
        }
        for tab in &known.tabs {
            let Some(path) = known.path(&tab.path) else { continue };
            if let Some(main) = main.filter(|main| is_same(&main.file.path(), &path)) {
                main.start_at(tab.left);
            } else if path.is_file() && Kind::of(&path).is_source() && self.sources.find(&path).is_none() {
                match self.sources.open_own(&path) {
                    Ok(source) => source.start_at(tab.left),
                    Err(_) => self.busy.borrow_mut().push((path, tab.left)),
                }
            }
        }
        for path in known.work_area.pdfs.iter().filter_map(|name| known.path_anywhere(name)) {
            if self.document_at(&path).is_none() {
                self.bring_back_paper(&path);
            }
        }
        let number = |name: &str| Some(self.document_at(&known.path_anywhere(name)?)?.number());
        let others = self.panes.arrange(&known.work_area.layout, number);
        // The main document comes first, unless it has the place that it had as the main document.
        let was_main = known.main.as_deref().and_then(|main| known.path(main));
        let has_place = |main: &Rc<SourceView>| {
            !others.contains(&main.file.number) && was_main.is_some_and(|was| is_same(&was, &main.file.path()))
        };
        if let Some(main) = main.filter(|main| !has_place(main)) {
            self.panes.order_sources(|one| !Rc::ptr_eq(one, main));
        }
    }

    /// Give a PDF its tab again. Nothing of it is read before it is seen, and nobody waits to hear whether it is there:
    /// if it is not, the tab goes once that is known.
    fn bring_back_paper(self: &Rc<Self>, path: &Path) {
        let paper = Reference::unread(self.scope, self.desk.clone(), path, self.keep());
        self.host_reference(&paper);
        self.panes.open(OpenDocument::Reference(paper.clone()));
        let (shell, number) = (Rc::downgrade(self), paper.number);
        paper.when_gone(move || {
            let Some(shell) = shell.upgrade() else { return };
            let Some(paper) = shell.panes.document(number) else { return };
            let was_used = Effect::untrack(|| shell.panes.in_use()) == Some(number);
            shell.panes.give_up(&paper);
            // What lies over the window gives the keyboard back by itself.
            if was_used && !shell.is_covered() {
                shell.keep_keyboard();
            }
        });
    }

    /// Build the paper from this source from now on.
    pub fn begin(self: &Rc<Self>, source: &Rc<SourceView>) {
        let (state, sources) = (self.state.clone(), self.sources.clone());
        let session = Session::open(state, source.clone(), sources, self.panes, self.desk.clone(), &self.lean);
        manuscript::follow(self, &session);
        // The paper has a scope of its own, which can outlive the window.
        let (shell, asked) = (Rc::downgrade(self), session.conversation.quit_asked);
        session.paper.scope.create_effect(move |before: Option<()>| {
            asked.track();
            if let (Some(()), Some(shell)) = (before, shell.upgrade()) {
                Effect::untrack(|| shell.quit());
            }
        });
        self.vanished.set(None);
        self.candidates.set(Vec::new());
        self.session.set(Some(session));
    }

    // The main document

    /// Build the paper from another file. What is open stays open.
    pub fn set_main(self: &Rc<Self>, path: &Path) {
        self.close_history();
        self.trouble.set(None);
        let Some(session) = self.session.get_untracked() else { return self.change_main(path) };
        if is_same(&session.paper.path(), path) {
            return self.panes.show(Some(session.source.file.number));
        }
        if session.conversation.busy.get_untracked() {
            let name = &session.paper.name();
            let reason = format!("Lemma is working on {name}. Choose another main document when it is done.");
            return self.trouble.set(Some(reason));
        }
        if !session.has_draft() {
            return self.change_main(path);
        }
        let question = Question::new(
            "Leave the message to Lemma unsent?",
            format!("Lemma works on the main document. What you wrote about {} is not kept.", session.paper.name()),
            "Stay",
        );
        let path = path.to_path_buf();
        self.ask(question.or("Change the main document", move |shell| shell.change_main(&path)));
    }

    fn change_main(self: &Rc<Self>, path: &Path) {
        let known = self.sources.find(path);
        let is_open = known.is_some();
        let source = match known.map_or_else(|| self.sources.load(path, true), Ok) {
            Ok(source) => source,
            Err(error) => return self.trouble.set(Some(error.to_string())),
        };
        if !source.file.settle() {
            let name = self.sources.name(path);
            return self.trouble.set(Some(format!("{name} could not be saved, so it is not the main document yet.")));
        }
        self.save_places();
        Effect::batch(|| {
            if let Some(session) = self.session.get_untracked() {
                self.session.set(None);
                session.close();
            }
            if !is_open {
                self.panes.open(OpenDocument::Source(source.clone()));
            }
            self.panes.order_sources(|one| !Rc::ptr_eq(one, &source));
            self.begin(&source);
        });
        self.record();
        self.focus(self.main_region());
    }

    /// See what other programs changed: in the folders, and in what the pages are
    /// made of.
    pub fn look_again(self: &Rc<Self>) {
        self.tree.refresh(self.scope);
        self.look_through();
        for file in self.open_files() {
            // Whoever comes back may have seen to what was in the way.
            if matches!(file.save_state.get_untracked(), SaveState::Failed(_)) {
                file.save();
            }
            file.look_at_disk();
        }
        for paper in self.references.get_untracked() {
            paper.look();
        }
        if let Some(session) = self.session.get_untracked() {
            session.paper.see_whether_current();
        } else if let Some(main) = self.vanished.get_untracked().filter(|main| main.is_file()) {
            // It is back, and it is still the one that was chosen.
            self.change_main(&main);
        }
        if Effect::untrack(|| self.is_start()) {
            self.load_recents();
        }
    }

    /// Tell the paper of everything that is saved in the project.
    pub fn hear_of_writes(self: &Rc<Self>) {
        let shell = Rc::downgrade(self);
        self.sources.on_saving(move |path, step| {
            let session = shell.upgrade().and_then(|shell| shell.session.get_untracked());
            if let Some(session) = session.filter(|_| is_typeset(path)) {
                match step {
                    Saving::Begins => session.paper.make_way(),
                    Saving::Failed => session.paper.resume(),
                }
            }
        });
        let shell = Rc::downgrade(self);
        self.sources.on_edited(move |_, _, _, _| {
            if let Some(session) = shell.upgrade().and_then(|shell| shell.session.get_untracked()) {
                session.paper.edited();
            }
        });
        let shell = Rc::downgrade(self);
        self.sources.on_written(move |file, revision, text, hash| {
            let Some(shell) = shell.upgrade() else { return };
            if shell.tree.misses(&file.path()) {
                // It was gone, and is written again.
                shell.tree.refresh(shell.scope);
            }
            if let Some(past) = shell.past.get_untracked() {
                past.refresh();
            }
            match shell.session.get_untracked() {
                Some(session) if Rc::ptr_eq(&session.source.file, file) => {
                    session.paper.main_written(revision, text, hash);
                }
                Some(session) => session.paper.other_written(is_typeset(&file.path())),
                None => shell.see_whether_it_is_a_paper(&file.path()),
            }
        });
        let shell = Rc::downgrade(self);
        let reported: OnReport =
            Rc::new(move |file, report| shell.upgrade().is_some_and(|shell| shell.heard_of(file, report)));
        self.sources.on_report(reported.clone());
        self.lean.on_report(reported);
    }

    /// See to what a file reports. Returns whether that could be done.
    fn heard_of(self: &Rc<Self>, file: &Rc<OpenFile>, report: Report) -> bool {
        let (name, path) = (file.name(), file.path());
        match report {
            Report::Followed => self.say_that_it_follows(name),
            Report::OtherLineEnds => {
                let session = self.session.get_untracked();
                let is_main = session.as_ref().is_some_and(|session| Rc::ptr_eq(&session.source.file, file));
                if let Some(session) = session.as_ref().filter(|_| is_main)
                    && session.conversation.busy.get_untracked()
                {
                    let reason = "It can be read again when Lemma is done.";
                    self.trouble.set(Some(format!("The lines of {name} end otherwise on disk now. {reason}")));
                    return false;
                }
                if !self.open_anew(&path) {
                    return false;
                }
                if let Some(session) = session.filter(|_| !is_main) {
                    session.paper.other_written(is_typeset(&path));
                }
                self.say_that_it_follows(name);
            }
            Report::OldLineEnds => {
                let shell = self.clone();
                // Its project may still be on its way.
                Timer::next_frame(move || {
                    let is_kept = shell.state.tracked().is_some_and(|timeline| timeline.keeps(&path));
                    let kept = if is_kept { " The version before stays in the history." } else { "" };
                    let text = format!("The first save will change how the lines of {name} end.{kept}");
                    if shell.following.borrow().is_empty() {
                        shell.say(text);
                    } else {
                        shell.also.borrow_mut().push(text);
                    }
                });
            }
            Report::Copied(text) => {
                self.tree.refresh(self.scope);
                self.say(text);
            }
            Report::Trouble(text) => self.trouble.set(Some(text)),
        }
        true
    }

    /// Say for a while which files follow another program, all of them at once.
    fn say_that_it_follows(self: &Rc<Self>, name: String) {
        const TOGETHER: Duration = Duration::from_millis(300);
        let mut following = self.following.borrow_mut();
        if !following.contains(&name) {
            following.push(name);
        }
        if following.len() == 1 {
            let shell = self.clone();
            Timer::after(TOGETHER, move || {
                let names = shell.following.take();
                let mut text = format!("{} changed by another program. You see what is there now.", were(&names));
                for also in shell.also.take() {
                    text += &format!(" {also}");
                }
                shell.say(text);
            });
        }
    }

    /// Where nothing was a paper yet, the first document at the top is one.
    fn see_whether_it_is_a_paper(self: &Rc<Self>, path: &Path) {
        let Some(folder) = self.sources.folder.get_untracked() else { return };
        let is_open_question = self.vanished.with_untracked(Option::is_none)
            && self.candidates.with_untracked(Vec::is_empty)
            && path.parent() == Some(&folder);
        if is_open_question
            && self.can_be_main(path)
            && matches!(project::main_document(&folder), Main::One(main) if is_same(&main, path))
        {
            let (shell, path) = (self.clone(), path.to_path_buf());
            Timer::next_frame(move || shell.change_main(&path));
        }
    }

    // What is kept

    /// The sample is no research of anyone's.
    fn is_recorded(&self, folder: &Path) -> bool {
        !demo::is_demo(folder)
    }

    /// Follow what is open, and keep it once nothing has changed for a moment.
    pub fn record_changes(self: &Rc<Self>) {
        let (session, open, tabs) = (self.session, self.tree.open, self.panes.dock.layout);
        let shell = Rc::downgrade(self);
        let (folder, asked, seen) = (self.sources.folder, self.panes.asked, shell.clone());
        // Only another file that was asked for moves the list, not one beside it that is worked with again. A folder
        // that the researcher closes over it stays closed.
        self.scope.create_effect(move |before: Option<(_, u64, Option<PathBuf>)>| {
            let (folder, asked) = (folder.get(), asked.get());
            let path = seen.upgrade().and_then(|shell| shell.front_path());
            let known = before.filter(|before| before.0 == folder);
            let is_known = known.as_ref().is_some_and(|known| known.2 == path);
            let is_wanted = !is_known && known.is_none_or(|known| known.1 != asked);
            if let (Some(shell), Some(path), true) = (seen.upgrade(), &path, is_wanted) {
                Effect::untrack(|| shell.tree.reveal(path));
            }
            (folder, asked, path.filter(|_| is_known || is_wanted))
        });
        self.scope.create_effect(move |_| {
            session.track();
            open.track();
            tabs.track();
            let Some(shell) = shell.upgrade() else { return };
            // Also when that gets another path.
            if let Some(source) = shell.front_source() {
                shell.last_source.replace(Some(source.file.follow_path()));
            }
            // One that is opened after all is like any other from then on, and can be closed for good.
            shell.busy.borrow_mut().retain(|(path, _)| shell.sources.find(path).is_none());
            let count = shell.recording.get() + 1;
            shell.recording.set(count);
            Timer::after(Duration::from_millis(800), move || {
                if shell.recording.get() == count {
                    shell.record();
                }
            });
        });
    }

    /// Keep how the project is now.
    pub fn record(&self) {
        let Some(folder) = self.sources.folder.get_untracked().filter(|folder| self.is_recorded(folder)) else {
            return;
        };
        let name = |path: &Path| project::relative(&folder, path);
        let main = self.session.get_untracked().map(|session| session.paper.path());
        let last = self.last_source.borrow().clone();
        let tabs = self.panes.sources_by_tab().into_iter().map(|one| (one.file.path(), one.left()));
        let tabs = tabs.chain(self.busy.borrow().clone());
        self.projects.keep(Project {
            main: main
                .clone()
                .or_else(|| self.vanished.get_untracked())
                .or_else(|| self.unread.borrow().clone())
                .map(|main| name(&main)),
            tabs: tabs.map(|(path, left)| Tab { path: name(&path), left }).collect(),
            front: last.filter(|last| main.as_ref() != Some(last)).map(|last| name(&last)),
            open: self.tree.open_folders().iter().map(|path| name(path)).collect(),
            work_area: self.panes.write(|path| name(path)),
            folder,
        });
    }
}

/// Whether a file is of a kind that most manuscripts are made of. Others can be
/// read too, but only a build knows.
pub fn is_typeset(path: &Path) -> bool {
    Kind::of(path).is_manuscript() || path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("bib"))
}

/// Say something where it is `shown`, and take it back after a while.
pub fn say_for_a_while(shown: RwSignal<Option<String>>, text: String) {
    shown.set(Some(text.clone()));
    Timer::after(Duration::from_secs(12), move || {
        if shown.get_untracked().as_ref() == Some(&text) {
            shown.set(None);
        }
    });
}
