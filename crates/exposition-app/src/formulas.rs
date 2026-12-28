//! From a formula that is pointed at to where else it is. What is looked for is
//! the LaTeX it was typeset from, which can be changed in the list. It is never
//! guessed from how the formula looks.

use std::rc::Rc;

use exposition_workspace::project::Kind;
use exposition_workspace::tex::formula;
use floem::prelude::*;

use crate::reader::{Document, Pointed};
use crate::session::Session;
use crate::shell::Shell;
use crate::statements::sources_of;

/// The LaTeX of the formula that is pointed at on the pages. Of a selection that
/// is what it covers.
fn written(document: &Document, pointed: &Pointed) -> Option<String> {
    let build = document.build()?;
    let found = sources_of(document, build, pointed);
    let file = found.first()?.file;
    if found.iter().any(|one| one.file != file) {
        return None;
    }
    let start = found.iter().map(|one| one.range.start).min()?;
    let end = found.iter().map(|one| one.range.end).max()?;
    // Formulas of the two languages are not compared.
    if Kind::of(&build.sources[file].path) != Kind::Tex {
        return None;
    }
    let text = &build.sources[file].text;
    let around = formula::around(text, &(start..end))?;
    let range = if matches!(pointed, Pointed::Passage(_)) { around.part } else { around.whole };
    Some(formula::on_one_line(&text[range]))
}

impl Session {
    /// The LaTeX of the formula that is selected on the pages, or else of the one
    /// that is pointed at.
    pub fn formula_at(&self, pointed: Option<&Pointed>) -> Option<String> {
        let reader = &self.viewer.reader;
        match reader.selected() {
            Some((document, span)) => written(&document, &Pointed::Passage(span)),
            None => {
                let pointed = pointed.filter(|pointed| matches!(pointed, Pointed::Text { .. }))?;
                written(&reader.shown.get_untracked()?.document, pointed)
            }
        }
    }
}

impl Shell {
    /// Look for the formula that is selected, or that the caret is in, or for one
    /// that is to be typed.
    pub fn find_formula(self: &Rc<Self>) {
        const ONLY_LATEX: &str = "Formulas are found in LaTeX only. Ctrl+Shift+F finds text in the project.";
        let source = self.source_with_keyboard();
        if let Some(source) = source.as_ref().filter(|source| source.kind.get_untracked() == Kind::Typst) {
            return source.writing.say(source.caret()..source.caret(), ONLY_LATEX);
        }
        if let Some(session) = self.session.get_untracked().filter(|session| session.paper.is_typst) {
            return session.tell(ONLY_LATEX);
        }
        if let Some(source) = source {
            let (text, selected) = (source.file.text(), source.selected());
            let is_tex = source.kind.get_untracked() == Kind::Tex;
            let around = is_tex.then(|| formula::around(&text, &selected)).flatten();
            let range = around.map(|around| if selected.is_empty() { around.whole } else { around.part });
            return self.search_formula(range.map(|range| formula::on_one_line(&text[range])).unwrap_or_default());
        }
        let session = self.session.get_untracked();
        let is_selected = session.as_ref().is_some_and(|session| session.viewer.selected().is_some());
        match session.as_ref().and_then(|session| session.formula_at(None)) {
            Some(formula) => {
                session.iter().for_each(|session| session.viewer.reader.leave_full());
                self.search_formula(formula);
            }
            None => {
                if let Some(session) = session.filter(|_| is_selected) {
                    session.tell("The selection is not in one formula, so there is nothing to start from.");
                }
                self.search_formula(String::new());
            }
        }
    }
}
