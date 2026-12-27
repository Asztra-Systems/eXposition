//! An open paper with everything that belongs to it: its pages, its source
//! view and its conversation.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::passage;
use exposition_workspace::state::State;
use exposition_workspace::tex::{Build, Diagnostic, Effort, Place, Source, SourceSpan};
use floem::prelude::*;

use crate::conversation::{Conversation, Passage};
use crate::file::next_number;
use crate::layout::Arrangement;
use crate::lean::Lean;
use crate::manuscript::{self, Viewer};
use crate::paper::Paper;
use crate::reader::Desk;
use crate::source::SourceView;
use crate::sources::{CHANGED, PARTING, Sources};

/// Which panes are shown, and what is in front in the working area.
#[derive(Clone, Copy)]
pub struct Panes {
    /// What the researcher arranged, and what is remembered.
    pub layout: RwSignal<Arrangement>,
    /// Something behind the expanded conversation was asked for. It shows until
    /// the researcher goes back, and the arrangement stays as it is.
    pub revealed: RwSignal<bool>,
    /// Settings lie over what is in front.
    pub settings: RwSignal<bool>,
    /// The file or the reference that is in front, or else the main document is.
    pub front: RwSignal<Option<PathBuf>>,
}

impl Panes {
    pub fn new(scope: Scope) -> Self {
        Self {
            layout: scope.create_rw_signal(Arrangement::default()),
            revealed: scope.create_rw_signal(false),
            settings: scope.create_rw_signal(false),
            front: scope.create_rw_signal(None),
        }
    }

    /// Bring a tab into sight.
    pub fn show(&self, front: Option<PathBuf>) {
        Effect::batch(|| {
            self.settings.set(false);
            self.revealed.set(true);
            self.front.set(front);
        });
    }

    /// Whether the conversation takes the place of the tabs.
    pub fn is_lemma_expanded(&self) -> bool {
        self.layout.with(|layout| layout.expanded) && !self.revealed.get() && !self.settings.get()
    }
}

/// A paragraph without the headings right above it, unless `offset` is in one.
fn below_headings(text: &str, passage: Range<usize>, offset: usize) -> Range<usize> {
    const HEADINGS: [&str; 6] = ["\\part", "\\chapter", "\\section", "\\subsection", "\\subsubsection", "\\label"];
    let mut start = passage.start;
    for line in text[passage.clone()].split_inclusive('\n') {
        let next = start + line.len();
        if next > offset || !HEADINGS.iter().any(|heading| line.trim_start().starts_with(heading)) {
            break;
        }
        start = next;
    }
    start..passage.end
}

pub struct Session {
    /// Tells it from one that had the same paper before.
    pub number: u64,
    pub paper: Rc<Paper>,
    pub viewer: Rc<Viewer>,
    /// The main document in its editor.
    pub source: Rc<SourceView>,
    /// It and the other files of the project that are open.
    pub sources: Rc<Sources>,
    pub conversation: Rc<Conversation>,
    pub panes: Panes,
    pub notice: RwSignal<Option<String>>,
}

impl Session {
    /// Make a paper of an open file, all of which is saved.
    pub fn open(
        state: Arc<State>,
        source: Rc<SourceView>,
        sources: Rc<Sources>,
        panes: Panes,
        desk: Desk,
        lean: &Rc<Lean>,
    ) -> Rc<Self> {
        let scope = Scope::new();
        let paper = Paper::of(state.clone(), source.file.clone(), scope);
        let viewer = Viewer::new(paper.clone(), desk);
        let conversation = Conversation::open(state, paper.clone(), source.clone(), viewer.clone(), lean.clone());
        let notice = scope.create_rw_signal(None);
        let session =
            Rc::new(Self { number: next_number(), paper, viewer, source, sources, conversation, panes, notice });
        manuscript::follow(&session);
        session
    }

    /// Show this paper no more. Its files stay open, and Lemma goes on with what
    /// it was asked.
    pub fn close(&self) {
        self.conversation.close();
        self.viewer.close();
        self.paper.set_quitting(true);
        self.paper.forget_responses();
        let scope = self.paper.scope;
        Timer::after(PARTING, move || scope.dispose());
    }

    /// Build the paper as it is now, whatever of it is not saved yet.
    pub fn compile(&self, effort: Effort) {
        for source in self.sources.list.get_untracked() {
            source.file.settle();
        }
        self.paper.compile(effort);
    }

    /// The file and the line that the compiler has something to say about.
    pub fn place_of(&self, problem: &Diagnostic) -> String {
        let name = self.sources.name(problem.file.as_deref().unwrap_or(&self.paper.path()));
        problem.line.map_or_else(|| name.clone(), |line| format!("{name}:{line}"))
    }

    pub fn reveal_problem(&self, problem: &Diagnostic) {
        if let Some(line) = problem.line {
            self.reveal_line(problem.file.as_deref(), line, problem.place.as_ref());
        }
    }

    /// Say something over the pages for a few seconds.
    pub fn tell(&self, message: impl Into<String>) {
        let (notice, message) = (self.notice, message.into());
        notice.set(Some(message.clone()));
        Timer::after(Duration::from_secs(5), move || {
            if notice.try_get_untracked().flatten().as_ref() == Some(&message) {
                notice.set(None);
            }
        });
    }

    /// Show the passage of the main document around a range that was read from
    /// `revision`, with the caret at its start.
    pub fn reveal(&self, range: Range<usize>, revision: u64) {
        self.reveal_in(&self.source, range, revision);
    }

    /// Show the source of a stretch of the pages, in whichever file it is. The
    /// range is about that file as it was when it was typeset, and is only
    /// followed through the edits of that same file.
    pub fn reveal_source(&self, build: &Build, span: SourceSpan) {
        let Some(typeset) = build.sources.get(span.file) else { return };
        let known = self.sources.find(&typeset.path).map(Ok);
        let source = known.unwrap_or_else(|| self.sources.open_unchanged(&typeset.path, typeset.hash));
        match source {
            Ok(source) => match source.file.revision_of(typeset.hash) {
                Some(revision) => self.reveal_in(&source, span.range, revision),
                None => self.tell(CHANGED),
            },
            Err(reason) => self.tell(reason),
        }
    }

    fn reveal_in(&self, source: &Rc<SourceView>, range: Range<usize>, revision: u64) {
        let Ok(range) = source.file.log().translate(range, revision) else { return self.tell(CHANGED) };
        let text = source.file.text();
        let passage = passage::paragraph_at(&text, range.start);
        self.show_source(source, range.start, below_headings(&text, passage, range.start));
    }

    /// Show a line that LaTeX named, of the main document or of another file.
    /// `compiled` is its place in the text that LaTeX read, and is followed
    /// through the edits since.
    pub fn reveal_line(&self, path: Option<&Path>, line: u32, compiled: Option<&Place>) {
        let open = |path: &Path| match (self.sources.find(path), compiled) {
            (Some(source), _) => Ok(source),
            (None, Some(compiled)) => self.sources.open_unchanged(path, compiled.hash),
            (None, None) => {
                self.sources.check_place(path)?;
                let source = self.sources.load(path, false).map_err(|error| error.to_string())?;
                self.sources.add(&source);
                Ok(source)
            }
        };
        let source = match path.map_or_else(|| Ok(self.source.clone()), open) {
            Ok(source) => source,
            Err(reason) => return self.tell(reason),
        };
        let text = source.file.text();
        let start = match compiled.map(|compiled| (source.file.revision_of(compiled.hash), compiled.offset)) {
            None => text.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(str::len).sum::<usize>(),
            Some((Some(revision), offset)) => {
                let log = source.file.log();
                log.translate_offset(offset, revision, log.revision())
            }
            Some((None, _)) => return self.tell(CHANGED),
        };
        let start = text[..start.min(text.len())].rfind('\n').map_or(0, |end| end + 1);
        let length = text[start..].lines().next().unwrap_or_default().len();
        self.show_source(&source, start, start..start + length);
    }

    /// The tab of a source: the main document has none of its own to name.
    pub fn front_of(&self, source: &Rc<SourceView>) -> Option<PathBuf> {
        (!Rc::ptr_eq(source, &self.source)).then(|| source.file.path())
    }

    fn show_source(&self, source: &Rc<SourceView>, caret: usize, passage: Range<usize>) {
        let (panes, front) = (self.panes, self.front_of(source));
        let was_open = Effect::untrack(|| {
            !panes.is_lemma_expanded() && !panes.settings.get() && panes.front.with(|shown| *shown == front)
        });
        panes.show(front);
        let source = source.clone();
        let show = move || source.reveal(caret, passage);
        if was_open {
            show();
        } else {
            // The editor needs its size back before it can scroll.
            Timer::after(Duration::from_millis(40), show);
        }
    }

    /// Hand the text selected on the page to the composer. Lemma works on the
    /// main document, so a passage of another file is not handed over, and it is
    /// said why.
    pub fn attach_selection(&self) {
        let Some((build, span)) = self.viewer.selected() else { return };
        if let Some(other) = build.files_of(&span).into_iter().find(|file| *file != 0) {
            let name = self.sources.name(&build.sources[other].path);
            return self
                .conversation
                .refuse(format!("This is in {name}. Lemma works on {} for now.", self.paper.name()));
        }
        self.conversation.attach(Passage {
            file: self.paper.name(),
            text: build.span_text(&span),
            range: build.span_source(&span).map(|source| source.range),
            revision: build.revision,
        });
    }

    /// The revisions of an open file that two builds were made from.
    fn revisions(&self, from: &Source, to: &Source) -> Option<(Rc<SourceView>, u64, u64)> {
        let source = self.sources.find(&from.path)?;
        let (from, to) = (source.file.revision_of(from.hash)?, source.file.revision_of(to.hash)?);
        Some((source, from, to))
    }

    /// Where a place in a file that `old` was built from is for `new`: the file
    /// there and the offset. `None` when that build did not read the file.
    pub fn follow_offset(&self, old: &Build, new: &Build, file: usize, offset: usize) -> Option<(usize, usize)> {
        let from = old.sources.get(file)?;
        let there = new.file_of(&from.path)?;
        let to = &new.sources[there];
        let offset = match self.revisions(from, to).filter(|_| from.hash != to.hash) {
            Some((source, before, after)) => source.file.log().translate_offset(offset, before, after),
            // A file that is not open here was changed by something else, if it was.
            None => offset.min(to.text.len()),
        };
        Some((there, offset))
    }

    /// The same for a stretch of text, if it is unchanged.
    pub fn follow_span(&self, old: &Build, new: &Build, span: SourceSpan) -> Option<SourceSpan> {
        let from = old.sources.get(span.file)?;
        let file = new.file_of(&from.path)?;
        let to = &new.sources[file];
        if from.hash == to.hash {
            return Some(SourceSpan { file, ..span });
        }
        let (source, before, after) = self.revisions(from, to)?;
        let range = source.file.log().translate_between(span.range, before, after).ok()?;
        Some(SourceSpan { file, range })
    }

    /// Whether something was written to Lemma, or put beside it, and not sent.
    pub fn has_draft(&self) -> bool {
        let conversation = &self.conversation;
        !conversation.draft_text().trim().is_empty() || conversation.attached.with_untracked(Option::is_some)
    }

    /// Send the draft to Lemma.
    pub fn send(&self) {
        self.conversation.send();
        self.viewer.clear_selection();
    }
}
