//! What one undo takes back when Lemma's edits lie between what is typed.

use std::rc::Rc;
use std::time::Duration;

use exposition_workspace::changes::{ChangeSet, ChangeState, Proposal, ProposedEdit};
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
    response: RwSignal<ChangeSet>,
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
        Self { file, editor, response: RwSignal::new(ChangeSet::default()), _folder: folder }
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

    /// Lemma's edits, made while the paper is open.
    fn correct(&self) {
        let edit = |label: &str, before: &str, after: &str| {
            let start = self.file.text().find(before).unwrap();
            let (label, before, after) = (label.to_owned(), before.to_owned(), after.to_owned());
            ProposedEdit { label, target: start..start + before.len(), before, after }
        };
        let edits = vec![edit("Theorem", "A claim.", "A true claim."), edit("Proof", "A proof.", "A better proof.")];
        let proposal = Proposal { revision: self.file.revision.get_untracked(), edits };
        self.file.apply(&self.file.document_id, &proposal, self.response).unwrap();
    }

    fn standing(&self) -> Vec<ChangeState> {
        self.response.with_untracked(|changes| changes.changes().iter().map(|change| change.state).collect())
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
        assert_eq!(desk.undo(), "A true claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Applied, Undone]);
        assert_eq!(desk.undo(), "A claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Undone, Undone]);
        assert_eq!(desk.undo(), PAPER);
        for _ in 0..4 {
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
        assert_eq!(desk.file.undo_remaining(desk.response), 2);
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
        assert_eq!(desk.undo(), "A true claim.\nA proof.\nThe end.");
        desk.run(Command::Move(MoveCommand::DocumentEnd));
        desk.type_in("ab");
        assert_eq!(desk.file.undo_remaining(desk.response), 1);
        assert_eq!(desk.file.text(), "A claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.file.undo_remaining(desk.response), 0);
        assert_eq!(desk.undo(), "A true claim.\nA proof.\nThe end.ab");
        assert_eq!(desk.standing(), [Applied, Undone]);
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
        desk.undo();
        assert_eq!(desk.file.text(), PAPER);
        desk.run(Command::Move(MoveCommand::Down));
        for _ in 0..3 {
            desk.redo();
        }
        assert_eq!(desk.file.text(), "abA true claim.\nA better proof.\nThe end.");
    });
}
