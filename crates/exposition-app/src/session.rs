//! An open paper with everything that belongs to it: its pages, its source
//! view and its conversation.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::passage;
use exposition_workspace::state::State;
use floem::prelude::*;

use crate::conversation::{Conversation, Passage};
use crate::manuscript::Viewer;
use crate::paper::{OpenError, Paper};
use crate::source::SourceView;

pub struct Session {
    pub paper: Rc<Paper>,
    pub viewer: Rc<Viewer>,
    pub source: Rc<SourceView>,
    pub conversation: Rc<Conversation>,
    /// Whether the source is shown above the conversation.
    pub source_open: RwSignal<bool>,
    pub notice: RwSignal<Option<&'static str>>,
}

impl Session {
    pub fn open(state: Arc<State>, path: &Path, source_open: RwSignal<bool>) -> Result<Rc<Self>, OpenError> {
        let paper = Paper::open(state.clone(), path)?;
        let viewer = Viewer::new(paper.clone());
        let source = SourceView::new(paper.clone());
        let conversation = Conversation::open(state, paper.clone(), source.clone(), viewer.clone());
        let notice = paper.scope.create_rw_signal(None);
        Ok(Rc::new(Self { paper, viewer, source, conversation, source_open, notice }))
    }

    /// Say something over the pages for a few seconds.
    pub fn tell(&self, message: &'static str) {
        let notice = self.notice;
        notice.set(Some(message));
        Timer::after(Duration::from_secs(5), move || {
            if notice.get_untracked() == Some(message) {
                notice.set(None);
            }
        });
    }

    /// Show the source passage around a range that was read from `revision`,
    /// with the caret at its start.
    pub fn reveal(&self, range: Range<usize>, revision: u64) {
        let Ok(range) = self.paper.log().translate(range, revision) else {
            return self.tell("This passage changed after these pages were built. Try again once they are up to date.");
        };
        let passage = passage::paragraph_at(&self.paper.text(), range.start);
        self.show_source(range.start, passage);
    }

    pub fn reveal_line(&self, line: u32) {
        let text = self.paper.text();
        let start = text.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(str::len).sum::<usize>();
        let length = text[start.min(text.len())..].lines().next().unwrap_or_default().len();
        self.show_source(start, start..start + length);
    }

    fn show_source(&self, caret: usize, passage: Range<usize>) {
        let was_open = self.source_open.get_untracked();
        self.source_open.set(true);
        let source = self.source.clone();
        let show = move || source.reveal(caret, passage);
        if was_open {
            show();
        } else {
            // The editor needs its size back before it can scroll.
            Timer::after(Duration::from_millis(40), show);
        }
    }

    /// Hand the text selected on the page to the composer.
    pub fn attach_selection(&self) {
        let Some((build, span)) = self.viewer.selected() else { return };
        self.conversation.attach(Passage {
            file: self.paper.name.clone(),
            text: build.span_text(&span),
            range: build.span_source(&span).map(|source| source.range),
            revision: build.revision,
        });
    }

    /// Send the draft to Lemma.
    pub fn send(&self) {
        self.conversation.send();
        self.viewer.clear_selection();
    }
}
