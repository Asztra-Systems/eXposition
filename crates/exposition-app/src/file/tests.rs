//! What one undo takes back when Lemma's edits lie between what is typed.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::changes::{ChangeSet, ChangeState};
use exposition_workspace::lemma::desk::Part;
use exposition_workspace::state::State;
use floem::prelude::*;
use floem::reactive::Scope;
use floem::ui_events::keyboard::Modifiers;
use floem::views::editor::Editor;
use floem::views::editor::command::Command;
use floem::views::editor::core::command::{EditCommand, MoveCommand};

use super::*;

const PAPER: &str = "A claim.\nA proof.\nThe end.";

/// A paper on disk that is open in an editor.
struct Desk {
    file: Rc<OpenFile>,
    editor: Editor,
    response: Cell<RwSignal<ChangeSet>>,
    _folder: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("main.tex");
        std::fs::write(&path, PAPER).unwrap();
        let state = State::open(&folder.path().join("state")).unwrap();
        let file = OpenFile::open(state, &path, Duration::ZERO).unwrap();
        let editor = TextEditor::new("").use_doc(file.document()).editor().clone();
        editor.viewport.set(floem::kurbo::Rect::new(0.0, 0.0, 500.0, 200.0));
        xvc_core::undo_by_place(&editor);
        Self { file, editor, response: Cell::new(RwSignal::new(ChangeSet::default())), _folder: folder }
    }

    fn run(&self, command: Command) {
        self.editor.doc().run_command(&self.editor, &command, None, Modifiers::default());
    }

    fn undo(&self) -> String {
        self.run(Command::Edit(EditCommand::Undo));
        self.file.text()
    }

    fn redo(&self) -> String {
        self.run(Command::Edit(EditCommand::Redo));
        self.file.text()
    }

    /// Type at the caret, one letter at a time.
    fn type_in(&self, text: &str) {
        text.chars().for_each(|c| self.editor.receive_char(&c.to_string()));
    }

    /// One edit of Lemma's in two places, made while the paper is open.
    fn correct(&self) {
        let mut by = 0;
        let parts = [("A claim.", "A true claim."), ("A proof.", "A better proof.")].map(|(old, new)| {
            let start = self.file.text().find(old).unwrap();
            let after = start + by..start + by + new.len();
            by += new.len() - old.len();
            Part { range: start..start + old.len(), after, old: old.into(), new: new.into() }
        });
        self.response.set(self.file.make("Lemma's edit", &parts));
    }

    fn standing(&self) -> Vec<ChangeState> {
        self.response.get().with_untracked(|changes| changes.changes().iter().map(|change| change.state).collect())
    }
}

fn desk(test: impl FnOnce(&Desk)) {
    Scope::new().enter(|| test(&Desk::new()));
}

use ChangeState::{Applied, Undone};

/// Lemma's edits come while a word is being typed, which goes on after them
/// at the same place and without a rest.
#[test]
fn what_is_typed_around_lemmas_edits_is_undone_apart_from_them() {
    desk(|desk| {
        desk.run(Command::Move(MoveCommand::DocumentEnd));
        desk.type_in("ab");
        desk.correct();
        desk.type_in("cd");
        assert_eq!(desk.file.text(), "A true claim.\nA better proof.\nThe end.abcd");
        assert_eq!(desk.undo(), "A true claim.\nA better proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Applied, Applied]);
        assert_eq!(desk.undo(), "A claim.\nA proof.\nThe end.ab", "both places are one edit");
        assert_eq!(desk.standing(), [Undone, Undone]);
        assert_eq!(desk.undo(), PAPER);
        for _ in 0..3 {
            desk.redo();
        }
        assert_eq!(desk.file.text(), "A true claim.\nA better proof.\nThe end.abcd");
        assert_eq!(desk.standing(), [Applied, Applied]);
    });
}

#[test]
fn reversing_a_response_is_one_step_and_leaves_what_was_typed() {
    desk(|desk| {
        desk.correct();
        desk.run(Command::Move(MoveCommand::DocumentEnd));
        desk.type_in("ab");
        assert_eq!(desk.file.undo_remaining(desk.response.get()), 2);
        assert_eq!(desk.file.text(), "A claim.\nA proof.\nThe end.ab");
        desk.type_in("cd");
        assert_eq!(desk.undo(), "A claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Undone, Undone]);
        assert_eq!(desk.undo(), "A true claim.\nA better proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Applied, Applied]);
        assert_eq!(desk.undo(), "A true claim.\nA better proof.\nThe end.");
        assert_eq!(desk.redo(), "A true claim.\nA better proof.\nThe end.ab");
        assert_eq!(desk.redo(), "A claim.\nA proof.\nThe end.ab");
    });
}

#[test]
fn a_response_reverses_only_what_undo_left_of_it() {
    desk(|desk| {
        desk.correct();
        // The researcher takes one of the two back by hand.
        let proof = desk.file.text().find("A better proof.").unwrap();
        desk.file.write_in(&[(proof..proof + 15, "A proof.".into())]);
        desk.run(Command::Move(MoveCommand::DocumentEnd));
        desk.type_in("ab");
        assert_eq!(desk.file.undo_remaining(desk.response.get()), 1);
        assert_eq!(desk.file.text(), "A claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.file.undo_remaining(desk.response.get()), 0);
        assert_eq!(desk.undo(), "A true claim.\nA proof.\nThe end.ab");
    });
}

#[test]
fn a_moved_caret_leaves_what_can_be_redone() {
    desk(|desk| {
        desk.type_in("ab");
        desk.correct();
        desk.undo();
        desk.run(Command::Move(MoveCommand::DocumentEnd));
        desk.undo();
        desk.run(Command::Move(MoveCommand::DocumentStart));
        assert_eq!(desk.file.text(), PAPER);
        desk.run(Command::Move(MoveCommand::Down));
        for _ in 0..2 {
            desk.redo();
        }
        assert_eq!(desk.file.text(), "abA true claim.\nA better proof.\nThe end.");
    });
}
