//! Ways through the Lean files of a project: what a file consists of, where something is
//! declared and used, and what is not finished yet.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::language::session::Place;
use exposition_workspace::lean::outline::Symbol;
use exposition_workspace::lean::positions::{Lines, Span};
use exposition_workspace::lean::session::{Query, Reply};
use exposition_workspace::project;
use exposition_workspace::proofs::{self, Listed};
use floem::kurbo::Point;
use floem::prelude::*;
use floem::ui_events::keyboard::{KeyboardEvent, Modifiers};
use floem::views::editor::core::command::EditCommand;

use crate::infoview;
use crate::lean::{Lean, LeanFile};
use crate::menu::Menu;
use crate::places::Hit;
use crate::reader::is_same;
use crate::shell::{Region, Shell};

/// How long typing rests before all that Lean knows is searched.
const TYPING: Duration = Duration::from_millis(140);
/// A shorter name fits half of Mathlib.
pub const READING: &str = "Reading the files of the project…";
const ENOUGH: usize = 3;

/// A declaration as a line of a list.
pub fn hit_of(listed: &Listed, text: &str, name: &str) -> Hit {
    let lines = Lines::of(text);
    let span = Span { start: lines.position(listed.place.start), end: lines.position(listed.place.end) };
    let place = Place { file: listed.file.clone(), span };
    let found = text[listed.place.clone()].to_owned();
    let whole = if listed.said.context.is_empty() {
        listed.said.statement.clone()
    } else {
        format!("{}\n\nwith {}", listed.said.statement, listed.said.context.join("\n"))
    };
    Hit::named(place, found, listed.name.clone(), name, listed.module.clone(), whole)
}

/// The Lean files of a project as they are on the screen or on disk, with all that
/// they declare. This takes a while, and needs no Lean.
pub fn declarations(root: &Path, open: &[(PathBuf, String)]) -> Vec<(Listed, Hit)> {
    let mut all = Vec::new();
    for file in proofs::lean_files(root) {
        let known = open.iter().find(|(path, _)| is_same(path, &file)).map(|(_, text)| text.clone());
        let Some(text) = known.or_else(|| Some(exposition_workspace::files::load(&file).ok()?.text)) else { continue };
        let name = project::relative(root, &file);
        all.extend(proofs::declared(root, &file, &text).into_iter().map(|listed| {
            let hit = hit_of(&listed, &text, &name);
            (listed, hit)
        }));
    }
    all
}

impl Lean {
    /// Go to the next thing that is not finished, or to the one before.
    pub fn step_unfinished(&self, is_forward: bool) {
        let Some(file) = Effect::untrack(|| self.seen_file()) else { return };
        let (all, caret) = (file.unfinished.get_untracked(), file.view.caret.get_untracked());
        let starts: Vec<usize> = all.iter().map(|one| one.range.start).collect();
        let next = if is_forward {
            starts.iter().find(|start| **start > caret).or(starts.first())
        } else {
            starts.iter().rev().find(|start| **start < caret).or(starts.last())
        };
        match next {
            Some(start) => file.view.reveal(*start),
            None => file.view.say("Nothing in this file is marked as unfinished. That does not say that it is proved."),
        }
    }
}

impl Shell {
    /// Keys while a Lean file is worked with, in its text or in InfoView. Returns whether it was one.
    pub fn lean_key(self: &Rc<Self>, pressed: &KeyboardEvent) -> bool {
        const BOTH: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);
        let file = Effect::untrack(|| match self.region() {
            Some(Region::InfoView) => self.lean.seen_file(),
            _ => self.lean.front_file().filter(|_| self.is_in_tabs()),
        });
        let Some(file) = file else { return false };
        let modifiers = pressed.modifiers;
        match &pressed.key {
            Key::Character(c) if modifiers == BOTH => match c.to_lowercase().as_str() {
                "o" => self.lean_outline(&file),
                "p" => infoview::pin(&self.lean),
                "l" => self.back_to_statement(&file),
                _ => return false,
            },
            Key::Character(c) if modifiers == Modifiers::CONTROL && c.eq_ignore_ascii_case("t") => {
                self.find_declaration(&file);
            }
            Key::Named(NamedKey::F8) if modifiers.is_empty() => self.lean.step_unfinished(true),
            Key::Named(NamedKey::F8) if modifiers == Modifiers::SHIFT => self.lean.step_unfinished(false),
            Key::Named(NamedKey::F12) if modifiers == Modifiers::SHIFT => self.find_uses(&file),
            _ => return false,
        }
        true
    }

    /// What can be done at the caret of a Lean file.
    pub fn lean_menu(self: &Rc<Self>, file: &Rc<LeanFile>, at: Point) {
        let on = |act: fn(&Rc<Self>, &Rc<LeanFile>)| {
            let file = Rc::downgrade(file);
            move |shell: &Rc<Self>| {
                if let Some(file) = file.upgrade() {
                    act(shell, &file);
                }
            }
        };
        let edit = |command: EditCommand| {
            let view = Rc::downgrade(&file.view);
            move |_: &Rc<Self>| {
                if let Some(view) = view.upgrade() {
                    view.run(command.clone());
                }
            }
        };
        let is_own = !file.is_foreign();
        let mut menu = Menu::default();
        if is_own {
            menu = menu.row("Suggestions", "Ctrl+.", on(|_, file| file.view.ask_for_fixes(None)));
            menu = menu.row("Go to definition", "F12", on(|_, file| file.view.follow_caret()));
            menu = menu.row("Find references", "Shift+F12", on(Self::find_uses));
            menu = menu.row("Pin this place", "Ctrl+Shift+P", |shell| infoview::pin(&shell.lean)).rule();
            menu = self.linked_rows(menu, file);
        }
        menu = menu.row("Outline", "Ctrl+Shift+O", on(Self::lean_outline));
        menu = menu.row("Find a declaration", "Ctrl+T", on(Self::find_declaration)).rule();
        if is_own {
            menu = menu.row("Cut", "Ctrl+X", edit(EditCommand::ClipboardCut));
        }
        menu = menu.row("Copy", "Ctrl+C", edit(EditCommand::ClipboardCopy));
        if is_own {
            menu = menu.row("Paste", "Ctrl+V", edit(EditCommand::ClipboardPaste));
        }
        self.show_menu(menu, at);
    }

    /// Whether nothing else was asked for and nothing lies over the window.
    fn is_waiting(&self, turn: u64) -> bool {
        self.lean.asking.get() == turn && self.over.with_untracked(Option::is_none)
    }

    /// Ask for something. What was asked for before is not waited for any more.
    pub fn next_turn(&self) -> u64 {
        self.lean.asking.set(self.lean.asking.get() + 1);
        self.lean.asking.get()
    }

    /// List what a file declares, as Lean knows it, or as it is written until then.
    pub fn lean_outline(self: &Rc<Self>, file: &Rc<LeanFile>) {
        let turn = self.next_turn();
        let (shell, listed) = (self.clone(), file.clone());
        self.lean.ask_then(file, Query::Symbols, 0, move |_, reply| {
            if !shell.is_waiting(turn) {
                return;
            }
            let (text, path) = (listed.file.text(), listed.file.path());
            let (name, lines) = (listed.file.name(), Lines::of(&text));
            let hit = |found: String, span: Span, depth: usize| {
                let place = Place { file: path.clone(), span };
                let found = if found.is_empty() { text[lines.range(span)].to_owned() } else { found };
                Hit::heading(place, text[lines.range(span)].to_owned(), found, None, &name, depth)
            };
            let (hits, said) = match reply {
                Some(Reply::Symbols(symbols)) => {
                    let hit = |symbol: Symbol| hit(symbol.name, symbol.place, symbol.depth);
                    (symbols.into_iter().map(hit).collect::<Vec<_>>(), "")
                }
                _ => {
                    let own = proofs::declared(&listed.workspace.root, &path, &text);
                    let span = |one: &Listed| Span {
                        start: lines.position(one.place.start),
                        end: lines.position(one.place.end),
                    };
                    let hits = own.into_iter().map(|one| hit(one.name.clone(), span(&one), 0)).collect();
                    (hits, "As the file is written. Lean has not said yet what it declares.")
                }
            };
            if hits.is_empty() {
                return listed.view.say("Nothing is declared in this file yet.");
            }
            let line = text[..listed.view.caret.get_untracked()].matches('\n').count();
            let at = hits.iter().rposition(|hit| hit.is_above(&path, line)).unwrap_or(0);
            let mut hits = hits;
            hits.iter_mut().enumerate().for_each(|(id, hit)| hit.id = id);
            shell.show_lean_outline(format!("Outline of {name}"), hits, at, said);
        });
    }

    /// Look for a declaration: of the project at once, and of its packages as soon as
    /// Lean has found some.
    pub fn find_declaration(self: &Rc<Self>, file: &Rc<LeanFile>) {
        let (workspace, open) = (file.workspace.clone(), Effect::untrack(|| self.open_texts()));
        let root = workspace.root.clone();
        // It is there at once, so that what is typed goes into it.
        let list = self.show_in_lean("Find a declaration".into(), Vec::new(), READING.into(), None, None);
        let own = list.clone();
        let read = self.scope.create_sender(move |hits: Vec<Hit>| {
            const HERE: &str = "Type three letters to look through the packages, too.";
            own.add(hits, HERE.into());
        });
        std::thread::spawn(move || read(declarations(&root, &open).into_iter().map(|(_, hit)| hit).collect()));

        let (query, lean, shell) = (list.query, Rc::downgrade(&self.lean), Rc::downgrade(self));
        list.clone().scope.create_effect(move |before: Option<()>| {
            let typed = query.get().trim().to_owned();
            if before.is_none() || typed.chars().count() < ENOUGH {
                return;
            }
            let (list, lean, workspace, shell) = (list.clone(), lean.clone(), workspace.clone(), shell.clone());
            Timer::after(TYPING, move || {
                let is_last = list.is_open() && list.query.get_untracked().trim() == typed;
                let Some(lean) = lean.upgrade().filter(|_| is_last) else { return };
                let root = workspace.root.clone();
                lean.find(&workspace, &typed.clone(), move |_, reply| {
                    if !list.is_open() || list.query.get_untracked().trim() != typed {
                        return;
                    }
                    let found = match reply {
                        Some(Reply::Found(found)) => found,
                        _ => return list.add(Vec::new(), "Lean cannot say yet what the packages have.".into()),
                    };
                    let Some(shell) = shell.upgrade() else { return };
                    // What is open can be another text than the one that was built.
                    let open = Effect::untrack(|| shell.open_texts());
                    let read = shell.scope.create_sender(move |hits: Vec<Hit>| {
                        list.add(hits, "Other files are as they were last built.".into());
                    });
                    std::thread::spawn(move || {
                        let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
                        let hits = found.into_iter().filter_map(|one| {
                            let known = texts.entry(one.file.clone()).or_insert_with(|| text_of(&one.file, &open));
                            let text = known.as_ref()?;
                            let found = text.get(Lines::of(text).range(one.place))?.to_owned();
                            // Lean remembers what was built, and the file says what is there now.
                            let last = one.name.rsplit('.').next()?;
                            if !found.contains(last) {
                                return None;
                            }
                            let (file, module) = place_in(&root, &one.file);
                            let place = Place { file: one.file, span: one.place };
                            Some(Hit::named(place, found, one.name, &file, module, String::new()))
                        });
                        read(hits.collect());
                    });
                });
            });
        });
    }

    /// List where the name at the caret is used, file by file.
    pub fn find_uses(self: &Rc<Self>, file: &Rc<LeanFile>) {
        let turn = self.next_turn();
        let (shell, asked, caret) = (self.clone(), file.clone(), file.view.caret.get_untracked());
        let revision = file.file.log().revision();
        self.lean.ask_then(file, Query::Uses, caret, move |_, reply| {
            if !shell.is_waiting(turn) || asked.file.log().revision() != revision {
                return;
            }
            let places = match reply {
                Some(Reply::Uses(places)) if !places.is_empty() => places,
                Some(Reply::Uses(_)) => return asked.view.say("Lean knows no use of a name here."),
                Some(Reply::Refused(refusal)) if !refusal.is_unsupported() => {
                    return asked.view.say(&refusal.to_string());
                }
                Some(_) => return asked.view.say("This Lean cannot list where a name is used."),
                None => return asked.view.say("Lean is not ready to say where this is used."),
            };
            let (own, root) = (asked.file.path(), asked.workspace.root.clone());
            let open = Effect::untrack(|| shell.open_texts());
            let name = exposition_workspace::lean::names::around(&asked.file.text(), caret);
            let name = asked.file.text()[name].to_owned();
            let listing = shell.clone();
            let read = shell.scope.create_sender(move |(hits, files): (Vec<Hit>, usize)| {
                if listing.is_waiting(turn) {
                    let count = hits.len();
                    let some = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
                    let said = format!(
                        "{} in {}. Other files are as they were last built.",
                        some(count, "place"),
                        some(files, "file")
                    );
                    listing.show_in_lean(format!("References to {name}"), hits, said, None, None);
                }
            });
            std::thread::spawn(move || {
                let mut places = places;
                // The file in front first, then those of the project, then the packages.
                places.sort_by_key(|place| {
                    let is_own = is_same(&place.file, &own);
                    (!is_own, !place.file.starts_with(&root), place.file.clone(), place.span.start)
                });
                places.dedup();
                let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
                let (mut hits, mut last, mut files) = (Vec::new(), None, 0);
                for place in places {
                    let known = texts.entry(place.file.clone()).or_insert_with(|| text_of(&place.file, &open));
                    let Some(text) = known.as_ref() else { continue };
                    let (file, _) = place_in(&root, &place.file);
                    let range = Lines::of(text).range(place.span);
                    let is_first = last.replace(place.file.clone()).as_ref() != Some(&place.file);
                    files += usize::from(is_first);
                    let group = is_first.then(|| Arc::from(file.as_str()));
                    let place = Place { file: place.file, span: place.span };
                    let mut hit = Hit::new(place, text, range, file, "");
                    hit.group = group;
                    hits.push(hit);
                }
                read((hits, files));
            });
        });
    }
}

fn text_of(path: &Path, open: &[(PathBuf, String)]) -> Option<String> {
    let known = open.iter().find(|(open, _)| is_same(open, path)).map(|(_, text)| text.clone());
    known.or_else(|| Some(exposition_workspace::files::load(path).ok()?.text))
}

/// The path of a file within its package, or within the sources of Lean itself. Several
/// projects can share a folder of packages, so it need not be below the project.
fn in_package(file: &Path) -> Option<PathBuf> {
    let parts = file.iter().collect::<Vec<_>>();
    let after = |folders: [&str; 2], skipped: usize| {
        let at = parts.windows(2).rposition(|two| two[0] == folders[0] && two[1] == folders[1])?;
        parts.get(at + 2 + skipped..).filter(|left| !left.is_empty()).map(|left| left.iter().collect::<PathBuf>())
    };
    // A package stands in a folder of its name.
    after([".lake", "packages"], 1).or_else(|| after(["src", "lean"], 0))
}

/// What a file is called in a list, and its module.
fn place_in(root: &Path, file: &Path) -> (String, String) {
    if let Ok(inside) = file.strip_prefix(root)
        && !inside.starts_with(".lake")
    {
        return (project::relative(root, file), proofs::module_of(root, file));
    }
    let module = in_package(file).map(|inside| proofs::module_of(Path::new(""), &inside)).unwrap_or_default();
    let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    (if module.is_empty() { name } else { module.replace('.', "/") + ".lean" }, module)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_a_package_is_called_by_its_path_in_it() {
        let root = Path::new("work").join("paper");
        let place = |parts: &[&str]| place_in(&root, &parts.iter().collect::<PathBuf>());
        let said = |file: &str, module: &str| (file.to_owned(), module.to_owned());
        assert_eq!(place(&["work", "paper", "Demo", "Order.lean"]), said("Demo/Order.lean", "Demo.Order"));
        let own = ["work", "paper", ".lake", "packages", "mathlib", "Mathlib", "Data", "Basic.lean"];
        assert_eq!(place(&own), said("Mathlib/Data/Basic.lean", "Mathlib.Data.Basic"));
        // A folder of packages that several projects share.
        let shared = ["else", "where", ".lake", "packages", "mathlib", "Mathlib", "Data", "Basic.lean"];
        assert_eq!(place(&shared), said("Mathlib/Data/Basic.lean", "Mathlib.Data.Basic"));
        let lean = ["toolchains", "v4", "src", "lean", "Init", "Core.lean"];
        assert_eq!(place(&lean), said("Init/Core.lean", "Init.Core"));
        assert_eq!(place(&["other", "Basic.lean"]), said("Basic.lean", ""));
    }
}
