//! Which files the programs of a conversation may read, and a way to bring one.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::lemma::brought::{Brought, LARGE};
use exposition_workspace::lemma::said::bytes;
use floem::prelude::*;
use floem::{AnyView, FileDialog};

use crate::answer::{enlarge, label_line};
use crate::assistant::bringing::Handing;
use crate::assistant::choices::{Input, Leave};
use crate::assistant::records::Kept;
use crate::assistant::thread::Thread;
use crate::edits::plane;
use crate::explorer::choose;
use crate::restoring::checkbox;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{Emphasis, button, icon, maybe, spacer};

/// Lemma takes so many for one question.
const MOST: usize = 64;

/// A file that was chosen and has not been handed over.
#[derive(Clone)]
struct Staged {
    file: Arc<Brought>,
    columns: Vec<RwSignal<bool>>,
}

impl Staged {
    fn new(file: Brought) -> Self {
        let columns = file.columns.iter().map(|_| RwSignal::new(false)).collect();
        Self { file: Arc::new(file), columns }
    }

    fn chosen(&self) -> Vec<usize> {
        let is_on = |(at, column): (usize, &RwSignal<bool>)| column.get().then_some(at);
        self.columns.iter().enumerate().filter_map(is_on).collect()
    }
}

/// A file by its name with Lemma, and the columns that went along.
type Went = (String, Vec<String>);

#[derive(Clone)]
pub struct Panel {
    shell: Rc<Shell>,
    thread: Rc<Thread>,
    known: RwSignal<Option<Vec<Kept>>>,
    staged: RwSignal<Option<Staged>>,
    /// Whether a file is read that was chosen.
    is_reading: RwSignal<bool>,
    trouble: RwSignal<Option<String>>,
    handing: RwSignal<Option<Rc<Handing>>>,
    /// The columns of those that were brought just now. Lemma does not keep them.
    columns: Rc<RefCell<Vec<Went>>>,
}

fn quiet(words: impl Into<String>) -> AnyView {
    Label::new(words.into())
        .style(|s| s.color(theme::muted()).font_size(12.5).line_height(1.5).max_width_full().text_wrap())
        .into_any()
}

/// Show the files in the place of the conversation.
pub fn files(shell: &Rc<Shell>, thread: &Rc<Thread>) -> Panel {
    let panel = Panel {
        shell: shell.clone(),
        thread: thread.clone(),
        known: RwSignal::new(None),
        staged: RwSignal::new(None),
        is_reading: RwSignal::new(false),
        trouble: RwSignal::new(None),
        handing: RwSignal::new(None),
        columns: Rc::default(),
    };
    panel.look();
    let one = panel.clone();
    enlarge(thread, "Files for programs".into(), move || one.view());
    panel
}

impl Panel {
    fn look(&self) {
        let panel = self.clone();
        self.shell.assistant.brought(self.thread.provider, move |found| match found {
            Ok(found) => {
                // What is gone can be read by nobody, and nobody could untick it here.
                let is_there = |one: &Input| found.iter().any(|file| file.item == one.item);
                if panel.thread.choices.with_untracked(|one| !one.programs.inputs.iter().all(is_there)) {
                    panel.thread.choices.update(|one| one.programs.inputs.retain(is_there));
                }
                panel.known.set(Some(found));
            }
            Err(reason) => panel.trouble.set(Some(reason)),
        });
    }

    /// Look at a file that could be brought. Nothing of it leaves yet.
    pub fn stage(&self, path: &std::path::Path) {
        self.trouble.set(None);
        self.is_reading.set(true);
        let (panel, path) = (self.clone(), path.to_path_buf());
        // It can be large, or be somewhere slow.
        let read = self.shell.scope.create_sender(move |read| {
            panel.is_reading.set(false);
            match read {
                Ok(file) => panel.staged.set(Some(Staged::new(file))),
                Err(reason) => panel.trouble.set(Some(reason)),
            }
        });
        std::thread::spawn(move || read(Brought::read(&path)));
    }

    fn hand_over(&self) {
        let Some(staged) = self.staged.get_untracked() else { return };
        let chosen = Effect::untrack(|| staged.chosen());
        if self.handing.with_untracked(Option::is_some) || (chosen.is_empty() && !staged.columns.is_empty()) {
            return;
        }
        let names: Vec<String> = chosen.iter().map(|at| staged.file.columns[*at].clone()).collect();
        let panel = self.clone();
        let handing = self.shell.assistant.hand_over(self.thread.provider, &staged.file, chosen, move |came| {
            panel.handing.set(None);
            match came {
                Ok(kept) => {
                    panel.staged.set(None);
                    panel.columns.borrow_mut().push((kept.item.clone(), names));
                    panel.allow(&kept, true);
                    panel.look();
                }
                Err(reason) => {
                    panel.trouble.set(Some(reason).filter(|reason| !reason.is_empty()));
                    panel.look();
                }
            }
        });
        self.trouble.set(None);
        self.handing.set(Some(handing));
    }

    /// Whether the programs of this conversation may read a file from now on.
    fn allow(&self, file: &Kept, is_allowed: bool) {
        let has = self.thread.choices.with_untracked(|one| one.programs.inputs.iter().any(|one| one.item == file.item));
        if has == is_allowed {
            return;
        }
        let columns =
            self.columns.borrow().iter().rev().find(|(item, _)| *item == file.item).map(|(_, names)| names.clone());
        self.thread.choices.update(|one| match is_allowed {
            true if one.programs.inputs.len() < MOST => one.programs.inputs.push(Input {
                item: file.item.clone(),
                name: file.name.clone(),
                bytes: file.bytes,
                columns: columns.unwrap_or_default(),
            }),
            true => {}
            false => one.programs.inputs.retain(|one| one.item != file.item),
        });
        // To take one away counts for what is going on as well.
        let open = Effect::untrack(|| self.thread.open_question()).filter(|_| !is_allowed);
        if let Some(open) = open.filter(|open| open.grants.borrow().computation.is_some()) {
            let programs = self.thread.choices.with_untracked(|one| one.programs.clone());
            self.shell.assistant.set_programs(&open, &programs);
        }
    }

    fn view(&self) -> AnyView {
        let (one, two) = (self.clone(), self.clone());
        let (trouble, choices) = (self.trouble, self.thread.choices);
        let intro = format!(
            "A program sees only the files that are ticked here. What it prints of them goes to {}, like everything that \
             Lemma reads.",
            self.thread.provider.name()
        );
        Stack::vertical()
            .children((
                quiet(intro),
                Stack::vertical().children(move || {
                    let is_off = choices.with(|one| one.programs.leave == Leave::Off);
                    maybe(
                        is_off.then(|| {
                            quiet("No programs run in this conversation. You can change that under Programs.")
                        }),
                    )
                }),
                Stack::vertical().style(|s| s.width_full().min_width(0.0)).children(move || match one.staged.get() {
                    Some(staged) => vec![one.card(&staged)],
                    None if one.is_reading.get() => vec![quiet("Reading the file…")],
                    None => vec![one.bring_button()],
                }),
                Stack::vertical().children(move || {
                    maybe(trouble.get().map(|words| label_line(icon::WARNING, theme::warning, words).into_any()))
                }),
                Stack::vertical().style(|s| s.width_full().min_width(0.0)).children(move || two.list()),
            ))
            .style(|s| s.width_full().min_width(0.0).gap(12.0).font_size(13.0))
            .into_any()
    }

    fn bring_button(&self) -> AnyView {
        let panel = self.clone();
        let action = move || {
            let panel = panel.clone();
            choose(FileDialog::new().title("Bring a file for programs"), &panel.shell.clone(), move |_, path| {
                panel.stage(path);
            });
        };
        let button = button(Some(icon::PLUS), || "Bring a file…".into(), Emphasis::Plain, || true, action);
        Stack::horizontal().children(button).into_any()
    }

    fn card(&self, staged: &Staged) -> AnyView {
        let (handing, has_columns) = (self.handing, !staged.columns.is_empty());
        let size = bytes(staged.file.size());
        let told = if has_columns { "its name and those of the columns" } else { "its name" };
        let mut about = format!("Lemma keeps a copy of it as it was when you chose it, and is told {told}.");
        if staged.file.size() >= LARGE {
            about.push_str(&format!(" It is large: the copy can take {size} of your disk."));
        }
        let mut rows = vec![
            Label::new(format!("{} · {size}", staged.file.name))
                .style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis())
                .into_any(),
            quiet(about),
        ];
        if has_columns {
            let all = staged.columns.clone();
            let choose_all = button(
                None,
                || "Choose all".into(),
                Emphasis::Plain,
                || true,
                move || all.iter().for_each(|one| one.set(true)),
            );
            let title = Label::new("Which columns may it have?").style(|s| s.medium().font_size(13.0));
            let head = Stack::horizontal().children((title, spacer(), choose_all));
            rows.push(head.style(|s| s.width_full().items_center().gap(8.0)).into_any());
            for (at, (name, is_on)) in staged.file.columns.iter().zip(&staged.columns).enumerate() {
                let name = if name.is_empty() { format!("Column {}", at + 1) } else { name.clone() };
                rows.push(checkbox(*is_on, name, "").0);
            }
        }
        let (one, two) = (self.clone(), self.clone());
        let chosen = RwSignal::new(!has_columns);
        let columns = staged.columns.clone();
        Effect::new(move |_| {
            let some = columns.iter().filter(|one| one.get()).count() > 0;
            chosen.set(some || !has_columns);
        });
        let label = move || match handing.get() {
            Some(handing) => format!("Copying… {} %", handing.done.get()),
            None => "Keep a copy".into(),
        };
        let can_go = move || chosen.get() && handing.with(Option::is_none);
        let keep = button(None, label, Emphasis::Primary, can_go, move || one.hand_over());
        let cancel = button(
            None,
            || "Cancel".into(),
            Emphasis::Plain,
            || true,
            move || match handing.get_untracked() {
                Some(handing) => handing.cancel(),
                None => two.staged.set(None),
            },
        );
        rows.push(Stack::horizontal().children((keep, cancel)).style(|s| s.gap(8.0)).into_any());
        Stack::vertical().children(rows).style(|s| plane(s).padding(14.0).gap(8.0)).into_any()
    }

    fn list(&self) -> Vec<AnyView> {
        let Some(known) = self.known.get() else {
            return if self.trouble.with(Option::is_some) { Vec::new() } else { vec![quiet("Looking…")] };
        };
        if known.is_empty() {
            return vec![quiet("No file was brought here yet.")];
        }
        let provider = self.thread.provider;
        let row = |file: Kept| {
            let is_in =
                |one: &crate::assistant::choices::Choices| one.programs.inputs.iter().any(|one| one.item == file.item);
            let is_on = RwSignal::new(self.thread.choices.with_untracked(is_in));
            let (panel, one) = (self.clone(), file.clone());
            Effect::new(move |_| panel.allow(&one, is_on.get()));
            let (check, _) = checkbox(is_on, file.name.clone(), format!("{} · {}", bytes(file.bytes), file.item));
            let more = crate::evidence::more(&self.shell, &self.thread, provider, &file);
            Stack::horizontal()
                .children((
                    Stack::new().children(check).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0)),
                    more,
                ))
                .style(|s| s.width_full().min_width(0.0).gap(8.0).items_center())
                .into_any()
        };
        known.into_iter().map(row).collect()
    }
}
