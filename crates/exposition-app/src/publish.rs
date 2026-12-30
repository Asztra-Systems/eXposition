//! What a paper gives away: its PDF, an archive of its sources, and pages to
//! print. All of it is of the paper as it is now. Where that cannot be, or where
//! the pages lack something, the researcher is asked first.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::export::{self, Archive};
use exposition_workspace::os;
use exposition_workspace::state::PaperId;
use exposition_workspace::tex::{Compiler, Diagnostic, Effort, Taken};
use floem::file::{FileDialog, FileSpec};
use floem::kurbo::Point;
use floem::prelude::*;

use crate::explorer::folder_name;
use crate::menu::Menu;
use crate::over::Question;
use crate::reader::is_same;
use crate::session::Session;
use crate::shell::Shell;
use crate::start::shortened;

/// So many of the places that lack something are in the menu.
const PLACES: usize = 4;

/// How good the pages are, the best first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    #[default]
    Good,
    Unresolved,
    Failed,
}

impl Standing {
    fn of(taken: &Taken) -> Self {
        match taken {
            Taken { errors, .. } if !errors.is_empty() => Self::Failed,
            Taken { warnings, .. } if warnings.iter().any(|warning| warning.is_unresolved) => Self::Unresolved,
            _ => Self::Good,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Pdf,
    Sources,
    Print,
    Reveal,
}

/// Something to give away, and what the researcher has said about it so far.
#[derive(Clone)]
pub struct Order {
    pub way: Way,
    pub accepted: Standing,
    /// Files outside of the project may be left out.
    pub without_outside: bool,
    pub to: Option<PathBuf>,
}

impl Order {
    pub fn new(way: Way) -> Self {
        Self { way, accepted: Standing::Good, without_outside: false, to: None }
    }

    /// The question to ask before going on, if there is one.
    fn question(&self, taken: &Taken, place: impl Fn(&Diagnostic) -> String) -> Option<(String, String, &'static str)> {
        let standing = Standing::of(taken);
        if standing <= self.accepted {
            return None;
        }
        let (again, earlier) = match self.way {
            Way::Pdf => ("Export anyway", "Export the earlier version"),
            Way::Sources => ("Export anyway", "Export anyway"),
            Way::Print => ("Print anyway", "Print the earlier version"),
            // It is only looked at.
            Way::Reveal => return None,
        };
        if standing == Standing::Failed {
            let said = |one: &Diagnostic| match one.line {
                Some(_) => format!("{} {}", place(one), one.message),
                None => one.message.clone(),
            };
            let first = taken.errors.first().map(said).unwrap_or_default();
            let text = match self.way {
                Way::Sources => format!(
                    "{first}\n\nUntil it does, not every file that it needs can be known. The archive may lack some, and \
                     a note in it says so."
                ),
                _ => format!("{first}\n\nThe newest pages are from an earlier version, without your last changes."),
            };
            return Some(("The paper does not compile".into(), text, earlier));
        }
        let lacking: Vec<&Diagnostic> = taken.warnings.iter().filter(|warning| warning.is_unresolved).collect();
        let named = |one: &&Diagnostic| match one.line {
            Some(_) => format!("{} in {}", unresolved(&one.message), place(one)),
            None => one.message.clone(),
        };
        let mut lines: Vec<String> = lacking.iter().take(PLACES).map(named).collect();
        lines.extend((lacking.len() > PLACES).then(|| format!("and {} more", lacking.len() - PLACES)));
        let is_name = |one: &&Diagnostic| {
            ["Citation ", "Reference "].iter().any(|kind| unresolved(&one.message).starts_with(kind))
        };
        let title = match lacking.len() {
            1 => "Something is unresolved",
            _ if lacking.iter().all(is_name) => "Some references are unresolved",
            _ => "Some things are unresolved",
        };
        Some((title.into(), lines.join("\n"), again))
    }
}

impl Shell {
    /// Add what can be done with the paper as a whole.
    pub fn with_exports(&self, menu: Menu) -> Menu {
        let paper = self.session.get_untracked().map(|session| session.paper.clone());
        let language = paper.map_or("LaTeX", |paper| paper.language());
        let order = |way: Way| move |shell: &Rc<Self>| shell.publish(Order::new(way));
        menu.row("Export PDF…", "", order(Way::Pdf))
            .row(format!("Export {language} source…"), "", order(Way::Sources))
            .row("Print…", "", order(Way::Print))
            .row("Reveal PDF in File Explorer", "", order(Way::Reveal))
    }

    /// The menu of the pages: how they are made, and where they can go.
    pub fn pages_menu(self: &Rc<Self>, at: Point) {
        let Some(session) = self.session.get_untracked() else { return };
        let paper = &session.paper;
        if !paper.can_compile() {
            return self.show_menu(Menu::default().note(paper.guidance().into()), at);
        }
        let mut menu = Menu::default();
        let build = paper.build.get_untracked();
        for lack in build.iter().flat_map(|build| &build.warnings).filter(|one| one.is_unresolved).take(PLACES) {
            menu = match lack.line {
                None => menu.note(lack.message.clone()),
                Some(_) => {
                    let (lack, session) = (lack.clone(), session.clone());
                    let file = lack.file.clone().unwrap_or_else(|| session.paper.path());
                    let name = unresolved(&lack.message);
                    // A font is asked for in many places, and its name is often as long as the row.
                    let place = match name.starts_with("Font ") {
                        true => String::new(),
                        false => format!("{}:{}", file_name(&file), lack.line.unwrap_or_default()),
                    };
                    menu.row(name, place, move |_| session.reveal_problem(&lack))
                }
            };
        }
        menu = menu.rule();
        if paper.building.get_untracked() {
            menu = menu.row("Stop compiling", "", on_paper(|session| session.paper.stop()));
        } else {
            menu = menu.row("Compile now", "F5", on_paper(|session| session.compile(Effort::Again)));
        }
        let by_hand = paper.typesetting.get_untracked().by_hand;
        menu = menu
            .choice("Compile automatically", "", !by_hand, on_paper(move |session| session.paper.set_by_hand(!by_hand)))
            .rule();
        let (used, is_named) = paper.compiler();
        for compiler in paper.compilers() {
            let label = match compiler == used && is_named {
                true => format!("{}, as the paper says", compiler.name()),
                false => compiler.name().to_owned(),
            };
            let choose = on_paper(move |session| session.paper.choose_compiler(compiler));
            menu = menu.choice(label, "", compiler == used, choose);
        }
        menu = menu
            .rule()
            .row("Recompile from scratch", "", on_paper(|session| session.compile(Effort::Fresh)))
            .row("Compiler output…", "", |shell| shell.show_output())
            .rule();
        self.show_menu(self.with_exports(menu), at);
    }

    pub fn publish(self: &Rc<Self>, order: Order) {
        let Some(session) = self.session.get_untracked() else { return };
        if !session.paper.can_compile() {
            return self.ask(Question::new("There are no pages", session.paper.guidance(), "Close"));
        }
        if !self.at_risk().is_empty() {
            return session.tell("Your last changes are not saved, so they would be missing. Save them first.");
        }
        let (shell, number) = (Rc::downgrade(self), session.number);
        session.paper.take(move |taken| {
            let Some(shell) = shell.upgrade() else { return };
            if let Some(session) = shell.session.get_untracked().filter(|session| session.number == number) {
                shell.go_on(&session, order.clone(), taken);
            }
        });
    }

    fn go_on(self: &Rc<Self>, session: &Rc<Session>, order: Order, taken: io::Result<Option<Taken>>) {
        let taken = match taken {
            Ok(Some(taken)) => taken,
            Ok(None) => return session.tell("The paper changed while it was compiled. Try again."),
            Err(error) => return session.tell(format!("The pages could not be read: {error}")),
        };
        if taken.pages.is_none() && order.way != Way::Sources {
            let text = "They appear once the paper compiles.";
            return self.ask(Question::new("There are no pages yet", text, "Close"));
        }
        if let Some((title, text, label)) = order.question(&taken, |one| session.place_of(one)) {
            let order = Order { accepted: Standing::of(&taken), ..order };
            return self.ask(Question::new(title, text, "Cancel").or(label, move |shell| shell.publish(order.clone())));
        }
        match (order.way, &order.to) {
            (Way::Pdf | Way::Sources, None) => self.choose_target(session, order),
            (Way::Pdf | Way::Sources, Some(to)) => {
                let to = to.clone();
                self.export(session, order, taken, to);
            }
            (Way::Print | Way::Reveal, _) => self.hand_over(session, order.way, taken),
        }
    }

    /// Ask where to, then look at the paper once more: it may take a while to
    /// answer.
    fn choose_target(self: &Rc<Self>, session: &Rc<Session>, order: Order) {
        let main = session.paper.path();
        let stem = main.file_stem().unwrap_or_default().to_string_lossy();
        let (title, name, kind) = match order.way {
            Way::Sources => (
                format!("Export {} source", session.paper.language()),
                format!("{stem}-source.zip"),
                FileSpec { name: "ZIP archive", extensions: &["zip"] },
            ),
            _ => ("Export PDF".to_owned(), format!("{stem}.pdf"), FileSpec { name: "PDF", extensions: &["pdf"] }),
        };
        let mut dialog = FileDialog::new().title(title).default_name(name).allowed_types(vec![kind]);
        if let Some(folder) = main.parent() {
            dialog = dialog.force_starting_directory(folder);
        }
        let shell = self.clone();
        dialog.save(move |chosen| {
            if let Some(path) = chosen.and_then(|chosen| chosen.paths().first().cloned()) {
                shell.target_chosen(&main, &order, path, kind.extensions[0]);
            }
        });
    }

    /// The dialog leaves the window as it is, so anything can have happened since it was
    /// opened. What was asked for is this paper, as it is now.
    pub fn target_chosen(self: &Rc<Self>, main: &Path, order: &Order, mut path: PathBuf, ending: &str) {
        let refuse = |text| self.ask(Question::new("Nothing was exported", text, "Close"));
        if self.session.get_untracked().is_none_or(|session| !is_same(&session.paper.path(), main)) {
            return refuse(format!("{} is not open any more. Open it and export it again.", file_name(main)));
        }
        if path.extension().is_none() {
            path.set_extension(ending);
            // Nobody was asked about this one.
            if path.exists() {
                return refuse(format!("{} is there already. Choose another name.", file_name(&path)));
            }
        }
        self.publish(Order { to: Some(path), ..order.clone() });
    }

    fn export(self: &Rc<Self>, session: &Rc<Session>, order: Order, taken: Taken, to: PathBuf) {
        let main = session.paper.path();
        let is_part = is_same(&to, &main) || taken.inputs.iter().any(|input| is_same(&to, input.path()));
        if is_part {
            let text = format!("{} is part of the paper. Choose another name.", file_name(&to));
            return self.ask(Question::new("Nothing was exported", text, "Close"));
        }
        let project =
            self.sources.folder.get_untracked().unwrap_or_else(|| main.parent().unwrap_or(&main).to_path_buf());
        // Whoever compiles the archive has to know.
        let compiler = taken.compiler.filter(|one| *one != Compiler::default());
        // What fails has only earlier pages, and may stop before it has read everything.
        let is_whole = taken.errors.is_empty();
        let (shell, session) = (self.clone(), session.clone());
        let (asked, target) = (order.clone(), to.clone());
        let done = self.scope.create_sender(move |done: io::Result<Exported>| {
            // It may be one of the folders in the list.
            shell.tree.refresh(shell.scope);
            let place = target.parent().map(folder_name).unwrap_or_default();
            let name = file_name(&target);
            match done {
                Ok(Exported::Pages) => {
                    let age = if is_whole { "" } else { " It is the earlier version, without your last changes." };
                    session.tell(format!("Exported {name} to {place}.{age}"));
                }
                Ok(Exported::Sources(count)) => {
                    let files = if count == 1 { "1 file".into() } else { format!("{count} files") };
                    let with = compiler.map(|one| format!(" It is typeset with {}.", one.name())).unwrap_or_default();
                    let doubt = if is_whole { "" } else { " It may be incomplete, since the paper does not compile." };
                    session.tell(format!("Exported {name} with {files} to {place}.{with}{doubt}"));
                }
                Ok(Exported::Changed) => session.tell("The paper changed meanwhile. Nothing was exported."),
                Ok(Exported::Outside(files)) => {
                    let list: Vec<String> = files.iter().take(6).map(|path| shortened(path, 52)).collect();
                    let more = files.len().saturating_sub(list.len());
                    let more = if more > 0 { format!("\nand {more} more") } else { String::new() };
                    let text = format!("The archive would not compile without them:\n{}{more}", list.join("\n"));
                    let order = Order { without_outside: true, to: Some(target.clone()), ..asked.clone() };
                    let question = Question::new("Some files are not in the project", text, "Cancel");
                    shell.ask(question.or("Export without them", move |shell| shell.publish(order.clone())));
                }
                Err(error) => {
                    let text = format!("{name} could not be written. It may be open in another program.\n\n{error}");
                    shell.ask(Question::new("Nothing was exported", text, "Close"));
                }
            }
        });
        std::thread::spawn(move || {
            let write = || {
                if order.way == Way::Pdf {
                    export::save(&to, &taken.pages.unwrap_or_default())?;
                    return Ok(Exported::Pages);
                }
                match export::archive(&project, (&main, taken.main), &taken.inputs, is_whole)? {
                    None => Ok(Exported::Changed),
                    Some(Archive { outside, .. }) if !outside.is_empty() && !order.without_outside => {
                        Ok(Exported::Outside(outside))
                    }
                    Some(archive) => {
                        export::save(&to, &archive.bytes)?;
                        Ok(Exported::Sources(archive.names.len()))
                    }
                }
            };
            done(write());
        });
    }

    /// Give a copy of the pages to another program, which may keep it open.
    fn hand_over(self: &Rc<Self>, session: &Rc<Session>, way: Way, taken: Taken) {
        let main = session.paper.path();
        let folder = self.state.copies(&PaperId::of(&main));
        let stem = main.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let is_old = !taken.errors.is_empty();
        let session = session.clone();
        let done = self.scope.create_sender(move |done: io::Result<bool>| match (way, done) {
            (_, Err(error)) => session.tell(format!("The PDF could not be opened: {error}")),
            (Way::Reveal, Ok(_)) if is_old => {
                session.tell("This PDF is from an earlier version, since the paper does not compile.");
            }
            (Way::Reveal, Ok(_)) => {}
            (_, Ok(true)) => session.tell("The pages went to your PDF program, which prints them."),
            (_, Ok(false)) => session.tell("The pages are open in your PDF program. Print them from there."),
        });
        std::thread::spawn(move || {
            let copy = export::copy_for_others(&folder, &stem, &taken.pages.unwrap_or_default());
            done(copy.and_then(|copy| match way {
                Way::Print => os::print_or_open(&copy),
                _ => Ok(os::reveal(&copy)),
            }));
        });
    }
}

enum Exported {
    Pages,
    Sources(usize),
    /// Files of the paper that the archive could not hold.
    Outside(Vec<PathBuf>),
    Changed,
}

fn on_paper(act: impl Fn(&Rc<Session>) + 'static) -> impl Fn(&Rc<Shell>) + 'static {
    move |shell| {
        if let Some(session) = shell.session.get_untracked() {
            act(&session);
        }
    }
}

/// What cannot be found, without the words around it: "Citation `cox' on page 1
/// undefined" is about the citation cox.
fn unresolved(message: &str) -> String {
    // Its name is what counts, and there is little room.
    if let Some(font) = message.strip_prefix("Unknown font family: ") {
        return format!("Font {font}");
    }
    let named = message.split_once(['`', '\'']).and_then(|(kind, rest)| {
        let kind = kind.rsplit(": ").next().unwrap_or(kind);
        Some((kind.trim(), rest.split_once('\'')?.0))
    });
    match named {
        Some((kind @ ("Citation" | "Reference"), name)) => format!("{kind} {name}"),
        _ => message.to_owned(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unresolved_reference_is_named() {
        assert_eq!(unresolved("Citation `cox' on page 1 undefined"), "Citation cox");
        assert_eq!(unresolved("Reference `thm:one' on page 1 undefined"), "Reference thm:one");
        assert_eq!(unresolved("Unknown font family: virgil"), "Font virgil");
        assert_eq!(unresolved("natbib: Citation 'a b' undefined"), "Citation a b");
        assert_eq!(unresolved("Label `x' multiply defined"), "Label `x' multiply defined");
    }
}
