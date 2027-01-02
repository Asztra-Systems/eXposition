//! What is on record of the demonstration that stood in the place of Lemma before. Its
//! answers were written beforehand, so they are kept apart from conversations with
//! Lemma. They can be read, and what they changed can still be undone.

use std::rc::Rc;

use exposition_workspace::changes::{ChangeSet, ChangeState};
use exposition_workspace::runs::{self, Cause, End, Run, Stage, Standing};
use exposition_workspace::state::PaperId;
use floem::prelude::*;

use crate::answer::{enlarge, label_line, listing};
use crate::assistant::thread::Thread;
use crate::edits::{changed, plane, way};
use crate::prose::prose;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{icon, maybe, spacer, text};

/// The exchanges about the paper that is open, if there are any.
pub fn of(shell: &Rc<Shell>) -> Option<Vec<Run>> {
    let paper = shell.session()?.paper.path();
    shell.state.runs(&PaperId::of(&paper)).ok().filter(|runs| !runs.is_empty())
}

pub fn show(shell: &Rc<Shell>, thread: &Rc<Thread>) {
    let Some(runs) = of(shell) else { return };
    // What was changed is followed for as long as this is open.
    let runs: Vec<(Run, Option<RwSignal<ChangeSet>>)> = runs
        .into_iter()
        .map(|run| {
            let set = run.edit.as_ref().filter(|edit| edit.standing == Standing::Written).and_then(|edit| {
                let file = shell.open_file(&run.paper)?;
                let set = file.scope.create_rw_signal(ChangeSet::restore(edit.changes.clone(), &file.text()));
                file.follow(set);
                Some(set)
            });
            (run, set)
        })
        .collect();
    let shell = shell.clone();
    enlarge(thread, "Earlier demonstration".into(), move || {
        let note = "These answers were prepared for a demonstration. No model wrote them, and nothing in them counts as \
                    checked. Lemma does not know of them.";
        let rows = runs.iter().map(|(run, set)| exchange(&shell, run, *set).into_any()).collect::<Vec<_>>();
        Stack::vertical()
            .children(label_line(icon::INFO, theme::neutral, note.into()))
            .children(rows)
            .style(|s| s.width_full().min_width(0.0).gap(18.0))
            .into_any()
    });
}

fn exchange(shell: &Rc<Shell>, run: &Run, set: Option<RwSignal<ChangeSet>>) -> impl IntoView + use<> {
    let is_edited = set.is_some();
    let quote = run.passage.as_ref().map(|passage| {
        Label::new(format!("{} · {}", passage.place, passage.text.split_whitespace().collect::<Vec<_>>().join(" ")))
            .style(|s| s.color(theme::subtle()).font_size(12.0).min_width(0.0).text_ellipsis())
    });
    let said = paragraphs(run, is_edited)
        .into_iter()
        .map(|words| prose(words, theme::chat_size, theme::text).into_any())
        .collect::<Vec<_>>();
    let goals = run.inspection.as_ref().map(|found| {
        listing(match found.goals.as_deref() {
            None => "No goal at this position.".into(),
            Some([]) => "No goals remaining.".into(),
            Some(goals) => goals.join("\n\n"),
        })
    });
    let card = set.map(|set| {
        let (own, path) = (shell.clone(), run.paper.clone());
        let stands = move || set.with(|set| set.count(ChangeState::Applied) > 0);
        let file = path.clone();
        let undo = way(
            icon::UNDO,
            || "Undo changes".into(),
            stands,
            move || {
                if let Some(file) = own.open_file(&file) {
                    file.undo_remaining(set);
                }
            },
        );
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Stack::vertical()
            .children(
                Stack::horizontal()
                    .children((text(|| "Changes".into()).style(|s| s.semibold().font_size(13.0)), spacer(), undo))
                    .style(|s| s.width_full().items_center().padding_left(12.0).padding_right(6.0).height(40.0)),
            )
            .children(changed(shell, set, &path, &name))
            .style(plane)
    });
    Stack::vertical()
        .children(
            Label::new(run.prompt.clone())
                .style(|s| s.semibold().font_size(theme::chat_size()).line_height(1.4).wrapped()),
        )
        .children(maybe(quote))
        .children(said)
        .children(maybe(goals))
        .children(maybe(card))
        .style(|s| s.width_full().min_width(0.0).gap(6.0))
}

/// What a response says. `edited` tells whether the paper has edits of it.
fn paragraphs(run: &Run, edited: bool) -> Vec<String> {
    let plan = |text: fn(&runs::Plan) -> &String| run.plan.as_ref().map(text).cloned().into_iter().collect::<Vec<_>>();
    let one = |text: &str| vec![text.to_owned()];
    let Some(end) = &run.end else { return one("This request was never finished.") };
    // How far it got, for a run that did not reach its end.
    let progress = match run.stage {
        _ if edited => "The changes below are in the paper. Whether it compiles with them was not checked.",
        Stage::Sent => "Nothing was changed.",
        Stage::Accepted => "It had read the request. Nothing was changed.",
        Stage::Prepared | Stage::Paused | Stage::Checking => {
            "Its edits were ready but not applied. Nothing was changed."
        }
    };
    match end {
        End::Answered(paragraphs) => paragraphs.clone(),
        End::Corrected => plan(|plan| &plan.done),
        End::Withheld(part) => {
            vec![format!("The {} had changed meanwhile, so neither edit was applied.", part.to_lowercase())]
        }
        End::Unclear => one("It was interrupted while the edits were saved, and the file has changed since. There is \
                             nothing to undo from here."),
        End::Stopped if edited => one("Stopped. The changes below were already saved."),
        End::Stopped => one("Stopped. Nothing was changed."),
        End::Interrupted(Cause::NeverReceived) => one("This request was never received. Nothing was changed."),
        End::Interrupted(Cause::LemmaEnded) => vec![format!("It ended before it was done. {progress}")],
        End::Interrupted(Cause::WindowLeft) => one("The window was closed meanwhile. Nothing was changed."),
        End::Interrupted(Cause::Quit) => vec![format!("eXposition was quit meanwhile. {progress}")],
        End::Failed(reason) => one(reason),
    }
}
