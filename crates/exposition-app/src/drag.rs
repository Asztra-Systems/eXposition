//! Holding files of the list, or files from another program. Where they would go is worked out
//! from the place of the pointer alone, and is what a drop does: one place at a time.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use exposition_workspace::incoming::{self, Plan, Problem, Progress, Step};
use exposition_workspace::project;
use floem::kurbo::{Point, Rect};
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use xvc_core::{drop_mark, held_label};

use crate::assistant::thread::Thread;
use crate::explorer::{ROW, Spot, folder_name};
use crate::file::OpenFile;
use crate::over::Question;
use crate::shell::{Region, Shell};
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, file_icon, icon, text};

/// How often the list is moved on while something is held at its edge.
const TICK: Duration = Duration::from_millis(40);
/// A folder opens after the pointer has been on it for so many of these.
const PATIENCE: u32 = 17;
/// A copy is shown once it takes longer than this.
const SLOW: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Copy,
    Move,
}

#[derive(Clone, PartialEq)]
pub enum Held {
    Files(Rc<[PathBuf]>),
    /// They belong to another program, such as File Explorer.
    Visitors(Rc<[PathBuf]>),
}

impl Held {
    fn paths(&self) -> &Rc<[PathBuf]> {
        let (Self::Files(paths) | Self::Visitors(paths)) = self;
        paths
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Folder(PathBuf, How),
    /// Beside the message of this conversation.
    Chat(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aim {
    pub to: To,
    /// What shows that in the window.
    pub place: Rect,
    pub says: String,
}

#[derive(Clone, PartialEq)]
pub struct Drag {
    pub held: Held,
    /// The pointer, in the window.
    pub at: Point,
    keys: Modifiers,
    /// Where it would go, or why it cannot go there.
    pub aim: Result<Aim, &'static str>,
}

/// Files that are held, and copies that go on.
pub struct Dragging {
    pub drag: RwSignal<Option<Drag>>,
    /// Whether a folder is among those of another program. The disk is asked while they are held.
    has_folder: Cell<bool>,
    jobs: RwSignal<Vec<Rc<Job>>>,
    /// Counts them.
    count: Cell<u64>,
}

struct Job {
    number: u64,
    what: String,
    progress: Arc<Progress>,
    is_slow: RwSignal<bool>,
}

impl Dragging {
    pub fn new(scope: Scope) -> Self {
        let (drag, jobs) = (scope.create_rw_signal(None), scope.create_rw_signal(Vec::new()));
        Self { drag, has_folder: Cell::default(), jobs, count: Cell::default() }
    }
}

fn names(paths: &[PathBuf]) -> String {
    const SHOWN: usize = 6;
    let mut names: Vec<String> = paths.iter().take(SHOWN).map(|path| folder_name(path)).collect();
    if paths.len() > SHOWN {
        names.push(format!("and {} more", paths.len() - SHOWN));
    }
    names.join(", ")
}

/// What is held, in a few words.
pub fn name_of(paths: &[PathBuf]) -> String {
    if let [path] = paths { folder_name(path) } else { format!("{} items", paths.len()) }
}

fn keys_down(pressed: &KeyboardEvent, is_down: bool) -> Modifiers {
    let mut keys = pressed.modifiers;
    match pressed.key {
        Key::Named(NamedKey::Control) => keys.set(Modifiers::CONTROL, is_down),
        Key::Named(NamedKey::Shift) => keys.set(Modifiers::SHIFT, is_down),
        _ => {}
    }
    keys
}

impl Shell {
    fn conversations_shown(&self) -> Vec<Rc<Thread>> {
        if self.shows(Region::Lemma) { self.assistant.in_window() } else { Vec::new() }
    }

    /// They are held at this point of the window.
    pub fn drag_to(self: &Rc<Self>, held: Held, at: Point, keys: Modifiers) {
        let drag = self.dragging.drag;
        let is_first = drag.with_untracked(Option::is_none);
        let aim = Effect::untrack(|| self.aim(&held, at, keys));
        drag.set(Some(Drag { held, at, keys, aim }));
        if is_first {
            self.drag_on(None);
        }
    }

    /// The keys that are down have changed, and with them what a drop would do. Whether
    /// anything is held.
    pub fn drag_with(self: &Rc<Self>, pressed: &KeyboardEvent, is_down: bool) -> bool {
        let Some(drag) = self.dragging.drag.get_untracked() else { return false };
        if is_down && pressed.key == Key::Named(NamedKey::Escape) {
            self.cancel_drag();
            return true;
        }
        let keys = keys_down(pressed, is_down);
        if drag.keys != keys {
            self.drag_to(drag.held, drag.at, keys);
        }
        true
    }

    /// A conversation is above everything else that is there.
    fn aim(&self, held: &Held, at: Point, keys: Modifiers) -> Result<Aim, &'static str> {
        for thread in self.conversations_shown() {
            let place = |view: &Cell<Option<floem::ViewId>>| {
                view.get()
                    .filter(floem::ViewId::is_valid)
                    .map(|view| view.visual_rect())
                    .filter(|area| area.area() > 0.0)
            };
            let Some(sheet) = place(&thread.sheet) else { continue };
            if !place(&thread.area).is_some_and(|area| area.contains(at)) {
                continue;
            }
            let has_folder = match held {
                Held::Files(paths) => paths.iter().any(|path| self.tree.is_folder(path)),
                Held::Visitors(_) => self.dragging.has_folder.get(),
            };
            return match (thread.is_public, has_folder) {
                (true, _) => Err("This conversation is public and takes no files"),
                (_, true) => Err("A folder cannot be attached. Attach the files in it"),
                _ => {
                    let title = Some(thread.title.get_untracked()).filter(|title| !title.trim().is_empty());
                    let title = title.unwrap_or_else(|| "New conversation".into());
                    Ok(Aim { to: To::Chat(thread.number), place: sheet, says: format!("Attach to “{title}”") })
                }
            };
        }
        self.aim_at_list(held, at, keys).ok_or("")
    }

    fn aim_at_list(&self, held: &Held, at: Point, keys: Modifiers) -> Option<Aim> {
        let root = self.sources.folder.get_untracked()?;
        let (folder, place) = match self.tree.spot(at)? {
            Spot::Folder { path, place, .. } => (path, place),
            Spot::Below(place) => (root.clone(), place.inset(-2.0)),
        };
        // A window has one project, so what is in the list stays in it.
        let how = match held {
            Held::Files(_) if !keys.contains(Modifiers::CONTROL) => How::Move,
            _ => How::Copy,
        };
        let paths = held.paths();
        let is_inside = paths.iter().any(|path| *path == folder || project::is_within(path, &folder));
        let is_there = how == How::Move && paths.iter().all(|path| path.parent() == Some(&folder));
        let what = if how == How::Copy { "Copy" } else { "Move" };
        let says = match folder == root {
            true => format!("{what} to {}", folder_name(&root)),
            false => format!("{what} to {}", project::relative(&root, &folder)),
        };
        (!is_inside && !is_there).then_some(Aim { to: To::Folder(folder, how), place, says })
    }

    /// As long as files are held: at the edge of the list it goes on, and a closed folder opens
    /// when the pointer stays on it. `waited` is on which one it is, and for how long.
    fn drag_on(self: &Rc<Self>, waited: Option<(PathBuf, u32)>) {
        let shell = Rc::downgrade(self);
        Timer::after(TICK, move || {
            // The window can be gone by then.
            let Some(shell) = shell.upgrade() else { return };
            let Some(drag) = shell.dragging.drag.try_get_untracked().flatten() else { return };
            if let Some(place) = shell.tree.place().filter(|place| place.contains(drag.at)) {
                let near = ROW.min(place.height() / 4.0);
                let down = match drag.at.y {
                    y if y < place.y0 + near => -8.0,
                    y if y > place.y1 - near => 8.0,
                    _ => 0.0,
                };
                if down != 0.0 {
                    shell.tree.scroll_by(down);
                    // The rows are at their new places only after this turn of the loop.
                    Timer::after(Duration::ZERO, move || shell.look_under(waited));
                    return;
                }
            }
            shell.look_under(waited);
        });
    }

    /// Open a closed folder that the pointer waits over, and go on from there.
    fn look_under(self: &Rc<Self>, waited: Option<(PathBuf, u32)>) {
        let Some(drag) = self.dragging.drag.try_get_untracked().flatten() else { return };
        let closed = match self.tree.spot(drag.at) {
            Some(Spot::Folder { path, is_closed: true, .. }) => Some(path),
            _ => None,
        };
        let waited = match (closed, waited) {
            (Some(path), Some((same, count))) if path == same => {
                if count == PATIENCE {
                    self.tree.set_open(&path, true);
                }
                Some((path, count + 1))
            }
            (closed, _) => closed.map(|path| (path, 0)),
        };
        // Other rows can be at the pointer now.
        self.drag_to(drag.held, drag.at, drag.keys);
        self.drag_on(waited);
    }

    pub fn drop_held(self: &Rc<Self>) {
        let Some(drag) = self.dragging.drag.get_untracked() else { return };
        self.dragging.drag.set(None);
        let paths = drag.held.paths().to_vec();
        let aim = match drag.aim {
            Ok(aim) => aim,
            // Nothing else is done with it instead.
            Err(why) => {
                if !why.is_empty() {
                    self.say(format!("{why}."));
                }
                return;
            }
        };
        // What was shown is what happens, or nothing.
        let now = Effect::untrack(|| self.aim(&drag.held, drag.at, drag.keys));
        if !now.is_ok_and(|now| now.to == aim.to) {
            return self.say("The place that it was held over is gone, so nothing was done.".into());
        }
        match aim.to {
            To::Chat(number) => {
                let thread = self.conversations_shown().into_iter().find(|thread| thread.number == number);
                if let Some(thread) = thread
                    && self.assistant.attach_paths(&thread, &paths)
                {
                    self.assistant.turn_to(&thread);
                    thread.focus_composer();
                }
            }
            To::Folder(folder, How::Move) => self.move_into(paths, &folder),
            To::Folder(folder, How::Copy) => self.copy_into(paths, &folder),
        }
    }

    pub fn cancel_drag(&self) {
        if self.dragging.drag.with_untracked(Option::is_some) {
            self.dragging.drag.set(None);
        }
    }

    /// What another program held is not over this window any more, or it is the other way around.
    pub fn cancel_drag_of(&self, are_visitors: bool) {
        let is_it = |drag: &Drag| matches!(drag.held, Held::Visitors(_)) == are_visitors;
        if self.dragging.drag.with_untracked(|drag| drag.as_ref().is_some_and(is_it)) {
            self.dragging.drag.set(None);
        }
    }

    /// Another program brings files over this window.
    pub fn receive(self: &Rc<Self>, paths: Rc<[PathBuf]>, at: Point) {
        let is_busy = self.dragging.drag.with_untracked(Option::is_some) || self.is_covered();
        if is_busy || paths.is_empty() {
            return;
        }
        self.dragging.has_folder.set(false);
        let (asked, shell) = (paths.to_vec(), Rc::downgrade(self));
        let held = Held::Visitors(paths);
        self.drag_to(held.clone(), at, Modifiers::empty());
        let found = self.scope.create_sender(move |has_folder: bool| {
            let Some(shell) = shell.upgrade() else { return };
            let Some(drag) = shell.dragging.drag.get_untracked().filter(|drag| drag.held == held) else { return };
            shell.dragging.has_folder.set(has_folder);
            shell.drag_to(drag.held, drag.at, drag.keys);
        });
        std::thread::spawn(move || found(asked.iter().any(|path| path.is_dir())));
    }

    /// What another program held is let go here.
    pub fn take_in(self: &Rc<Self>, at: Point) {
        let drag = self.dragging.drag.get_untracked().filter(|drag| matches!(drag.held, Held::Visitors(_)));
        if let Some(drag) = drag {
            self.drag_to(drag.held, at, Modifiers::empty());
            self.drop_held();
        }
    }

    // Moving

    /// Move all of these into a folder of the project. Names that are taken are asked about.
    pub fn move_into(self: &Rc<Self>, paths: Vec<PathBuf>, folder: &Path) {
        let mut paths = incoming::outermost(paths);
        paths.retain(|path| path.parent() != Some(folder));
        let name = |path: &Path| path.file_name().unwrap_or_default().to_os_string();
        let (taken, free): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|path| folder.join(name(path)).symlink_metadata().is_ok());
        let steps: Vec<Step> = free.into_iter().map(|from| Step { to: folder.join(name(&from)), from }).collect();
        if taken.is_empty() {
            return self.move_steps(steps, false);
        }
        let (others, all, both, into) = (steps.clone(), steps.clone(), taken.clone(), folder.to_path_buf());
        let mut question = self.about_names(&taken, folder, "moved");
        if !others.is_empty() {
            question = question.also(skip(&taken), move |shell| shell.move_steps(others.clone(), false));
        }
        self.ask(question.or("Keep both", move |shell| {
            let mut used = all.iter().map(|step| step.to.to_string_lossy().to_lowercase()).collect();
            let more =
                both.iter().map(|from| Step { from: from.clone(), to: incoming::free_name(from, &into, &mut used) });
            shell.move_steps(all.iter().cloned().chain(more).collect(), false);
        }));
    }

    fn about_names(&self, taken: &[PathBuf], folder: &Path, done: &str) -> Question {
        let root = self.sources.folder.get_untracked().unwrap_or_default();
        let place = if folder == root { folder_name(folder) } else { project::relative(&root, folder) };
        let (title, it) = match taken {
            [one] => (format!("{} is in {place} already", folder_name(one)), "It"),
            _ => (format!("{} names are taken in {place}", taken.len()), "They"),
        };
        let what = if taken.len() > 1 { format!("{}. ", names(taken)) } else { String::new() };
        Question::new(title, format!("{what}{it} can be {done} under another name. Nothing is replaced."), "Cancel")
    }

    /// `is_known` tells that the researcher agreed to lose what can be undone.
    fn move_steps(self: &Rc<Self>, steps: Vec<Step>, is_known: bool) {
        let place = |to: &Path| {
            let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            (to.parent().unwrap_or(to).to_path_buf(), name)
        };
        if let ([step], false) = (&steps[..], is_known) {
            let (folder, name) = place(&step.to);
            return self.relocate(&step.from, &folder, &name);
        }
        let (mut moved, mut failed, mut asks) = (Vec::new(), Vec::new(), Vec::new());
        for step in steps {
            let (folder, name) = place(&step.to);
            match self.try_to_move(&step.from, &folder, &name, is_known) {
                Ok(Some(to)) => moved.push(to),
                Ok(None) => asks.push(step),
                Err(why) => failed.push(Problem::new(&step.from, why)),
            }
        }
        self.tree.choose_all(&moved);
        if !moved.is_empty() {
            self.say("Files that refer to what was moved still use the old paths. Update them where needed.".into());
        }
        self.tell_problems(moved.len(), &failed, "moved", false, 0);
        if !asks.is_empty() {
            let those: Vec<PathBuf> = asks.iter().map(|step| step.from.clone()).collect();
            let text = format!(
                "To move {}, they have to be closed and opened again. Their text is saved, but what you did in them so \
                 far can no longer be undone.",
                names(&those)
            );
            self.ask(
                Question::new("Undo history", text, "Leave them")
                    .or("Move", move |shell| shell.move_steps(asks.clone(), true)),
            );
        } else {
            self.focus(Region::Files);
        }
    }

    // Copying

    /// Copy all of these into a folder of the project, wherever they are.
    pub fn copy_into(self: &Rc<Self>, paths: Vec<PathBuf>, folder: &Path) {
        let Some(root) = self.sources.folder.get_untracked() else { return };
        self.trouble.set(None);
        self.note.set(None);
        // A copy has what is on the screen.
        for path in paths.iter().filter(|path| project::is_within(&root, path)) {
            if let Err(why) = self.settle_below(path) {
                return self.trouble.set(Some(why));
            }
        }
        let (shell, own, at) = (self.clone(), root.clone(), folder.to_path_buf());
        let planned = self.scope.create_sender(move |plan: Result<Plan, String>| match plan {
            Ok(plan) => shell.ask_about_import(plan, &own),
            Err(why) => shell.trouble.set(Some(format!("Nothing was copied. {why}"))),
        });
        std::thread::spawn(move || planned(incoming::plan(&paths, &root, &at)));
    }

    fn ask_about_import(self: &Rc<Self>, plan: Plan, root: &Path) {
        let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let is_from_here = |path: &PathBuf| project::is_within(&real, path);
        if plan.runs.iter().all(is_from_here) {
            return self.ask_about_names(plan, root);
        }
        let text = format!(
            "{} says how a Lean project is built. Lean runs it once a Lean file of this project is open. Copy it only if \
             you trust where it comes from.",
            names(&plan.runs)
        );
        let root = root.to_path_buf();
        self.ask(
            Question::new("Copy something that Lean runs?", text, "Cancel")
                .or("Copy", move |shell| shell.ask_about_names(plan.clone(), &root)),
        );
    }

    fn ask_about_names(self: &Rc<Self>, plan: Plan, root: &Path) {
        if plan.taken.is_empty() {
            return self.copy(plan, root);
        }
        let mut question = self.about_names(&plan.taken, &plan.folder, "copied");
        let (one, two) = (root.to_path_buf(), root.to_path_buf());
        if !plan.steps.is_empty() {
            let others = plan.clone().skip_taken();
            question = question.also(skip(&plan.taken), move |shell| shell.copy(others.clone(), &one));
        }
        self.ask(question.or("Keep both", move |shell| shell.copy(plan.clone().keep_both(), &two)));
    }

    fn copy(self: &Rc<Self>, plan: Plan, root: &Path) {
        if plan.steps.is_empty() {
            return self.tell_problems(0, &plan.refused, "copied", false, 0);
        }
        let jobs = self.dragging.jobs;
        let from: Vec<PathBuf> = plan.steps.iter().map(|step| step.from.clone()).collect();
        let job = Rc::new(Job {
            number: self.dragging.count.replace(self.dragging.count.get() + 1),
            what: format!("Copying {} to {}", name_of(&from), folder_name(&plan.folder)),
            progress: Arc::default(),
            is_slow: self.scope.create_rw_signal(false),
        });
        jobs.update(|jobs| jobs.push(job.clone()));
        let is_slow = job.is_slow;
        Timer::after(SLOW, move || _ = is_slow.try_update(|is_slow| *is_slow = true));
        let (shell, own, root, progress) = (self.clone(), job.clone(), root.to_path_buf(), job.progress.clone());
        let (home, folder, state) = (root.clone(), plan.folder.clone(), self.state.clone());
        let done = self.scope.create_sender(move |outcome: incoming::Outcome| {
            jobs.update(|jobs| jobs.retain(|one| one.number != own.number));
            let made: Vec<PathBuf> = outcome.done.iter().map(|step| step.to.clone()).collect();
            if shell.sources.folder.with_untracked(|folder| folder.as_ref() == Some(&home)) {
                // Some of it may be there, even of one that failed.
                shell.tree.changed(&[&folder]);
                shell.tree.choose_all(&made);
                shell.look_at_pages();
            }
            shell.tell_problems(made.len(), &outcome.failed, "copied", outcome.is_stopped, outcome.links);
        });
        std::thread::spawn(move || {
            let outcome = incoming::carry_out(&plan, &root, &progress);
            if let Some(timeline) = state.tracked() {
                for step in outcome.done.iter().filter(|step| step.to.is_file()) {
                    state.note_gap(timeline.made(&step.to));
                }
            }
            done(outcome);
        });
    }

    /// Say exactly what was not done. `count` of them were.
    fn tell_problems(&self, count: usize, failed: &[Problem], done: &str, is_stopped: bool, links: usize) {
        let mut said = Vec::new();
        if is_stopped {
            said.push("It was stopped.".to_owned());
        }
        if !failed.is_empty() || is_stopped {
            said.push(match count {
                0 => format!("Nothing was {done} completely."),
                1 => format!("1 item was {done}."),
                count => format!("{count} items were {done}."),
            });
        }
        said.extend(failed.iter().take(6).map(|one| format!("{}: {}", folder_name(&one.path), one.why)));
        if failed.len() > 6 {
            said.push(format!("{} more were not {done}.", failed.len() - 6));
        }
        if links > 0 {
            said.push("Links in it were left out.".into());
        }
        if !said.is_empty() {
            self.trouble.set(Some(said.join(" ")));
        }
    }

    /// Save what is open at this path or below it.
    fn settle_below(&self, path: &Path) -> Result<(), String> {
        let is_below = |file: &Rc<OpenFile>| {
            let own = file.path();
            own == *path || project::is_within(path, &own)
        };
        let sources = self.sources.list.get_untracked().into_iter().map(|one| one.file.clone());
        let lean = self.lean.files.get_untracked().into_iter().map(|one| one.file.clone());
        let open: Vec<_> = sources.chain(lean).filter(is_below).collect();
        self.settle(open.iter())
    }
}

fn skip(taken: &[PathBuf]) -> &'static str {
    if taken.len() == 1 { "Skip it" } else { "Skip them" }
}

// Views

/// Files that are held, and where they would go.
pub fn held(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (drag, size) = (shell.dragging.drag, shell.lean.window);
    let tree = shell.tree.clone();
    let held = Memo::new(move |_| drag.with(|drag| drag.as_ref().map(|drag| drag.held.clone())));
    let aim = Memo::new(move |_| drag.with(|drag| drag.as_ref().and_then(|drag| drag.aim.clone().ok())));
    let says = Memo::new(move |_| {
        drag.with(|drag| match drag.as_ref().map(|drag| &drag.aim) {
            Some(Ok(aim)) => aim.says.clone(),
            Some(Err(why)) => (*why).to_owned(),
            None => String::new(),
        })
    });
    let is_chat = move || aim.with(|aim| aim.as_ref().is_some_and(|aim| matches!(aim.to, To::Chat(_))));
    let over = text(move || says.get())
        .style(move |s| s.medium().font_size(13.0).color(theme::accent_text()).apply_if(!is_chat(), |s| s.hide()));
    let mark = Stack::new().children(over).style(move |s| match aim.get() {
        Some(Aim { place, to: To::Chat(_), .. }) => {
            let s = s.apply(drop_mark(place)).background(theme::accent_strong());
            s.items_center().justify_center()
        }
        Some(Aim { place, .. }) => s.apply(drop_mark(place)).border_radius(7.0),
        None => s.hide(),
    });
    let label = move |held: Held| {
        let paths = held.paths();
        let name = name_of(paths);
        let sign = match paths.len() == 1 && !tree.is_folder(&paths[0]) && paths[0].extension().is_some() {
            true => file_icon(&name).into_any(),
            false => icon(icon::FOLDER, 16.0, theme::muted).into_any(),
        };
        // Windows draws a sign of its own right below the pointer.
        let below = if matches!(held, Held::Visitors(_)) { 40.0 } else { 14.0 };
        let what = text(move || says.get()).style(move |s| {
            s.color(theme::muted()).min_width(0.0).text_ellipsis().apply_if(says.with(String::is_empty), |s| s.hide())
        });
        Stack::horizontal()
            .children((sign, Label::new(name).style(|s| s.semibold().max_width(200.0).text_ellipsis()), what))
            .style(move |s| {
                let at = drag.with(|drag| drag.as_ref().map_or(Point::ZERO, |drag| drag.at));
                s.apply(held_label(at, below, 460.0, size.get())).font_size(12.5)
            })
    };
    let label = Stack::new()
        .children(move || held.get().map(&label).into_iter().collect::<Vec<_>>())
        .style(|s| s.absolute().inset(0.0));
    Stack::new().children((mark, label)).style(move |s| {
        s.absolute().inset(0.0).z_index(4).pointer_events_none().apply_if(held.get().is_none(), |s| s.hide())
    })
}

/// Over everything while another program holds files here. Only what is right below them hears
/// how they are moved, so this is.
pub fn landing(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (drag, shell) = (shell.dragging.drag, shell.clone());
    let is_over =
        Memo::new(move |_| drag.with(|drag| drag.as_ref().is_some_and(|drag| matches!(drag.held, Held::Visitors(_)))));
    Empty::new()
        .on_event_cont(listener::FileDragMove, move |_, moved| {
            if let Some(drag) = drag.get_untracked() {
                shell.drag_to(drag.held, moved.position, Modifiers::empty());
            }
        })
        .style(move |s| s.absolute().inset(0.0).z_index(20).apply_if(!is_over.get(), |s| s.hide()))
}

/// Copies that take their time, each with how far it is and a way to stop it.
pub fn jobs(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (jobs, tick) = (shell.dragging.jobs, RwSignal::new(0_u64));
    let slow = move || jobs.with(|jobs| jobs.iter().filter(|job| job.is_slow.get()).cloned().collect::<Vec<_>>());
    // The numbers are looked up only while they are seen.
    Effect::new(move |_| {
        tick.track();
        if !slow().is_empty() {
            Timer::after(Duration::from_millis(250), move || _ = tick.try_update(|tick| *tick += 1));
        }
    });
    let line = move |job: Rc<Job>| {
        let (told, stopped) = (job.clone(), job.clone());
        let files = move || {
            tick.track();
            match told.progress.files.load(Relaxed) {
                _ if told.progress.is_stopped() => "Stopping…".into(),
                0 => String::new(),
                1 => "1 file".into(),
                files => format!("{files} files"),
            }
        };
        let stop = button(None, || "Stop".into(), Emphasis::Plain, || true, move || stopped.progress.stop());
        Stack::horizontal()
            .children((
                Label::new(job.what.clone()).style(|s| s.min_width(0.0).flex_grow(1.0).text_ellipsis()),
                text(files).style(|s| s.color(theme::subtle()).flex_shrink(0.0)),
                stop,
            ))
            .style(|s| s.width_full().min_width(0.0).gap(8.0).items_center().font_size(12.5))
    };
    Stack::vertical().keyed_children(slow, |job| job.number, line).style(move |s| {
        let s = s.width_full().min_width(0.0).gap(4.0).padding_left(16.0).padding_right(8.0).padding_vert(6.0);
        s.flex_shrink(0.0).apply_if(slow().is_empty(), |s| s.hide())
    })
}
