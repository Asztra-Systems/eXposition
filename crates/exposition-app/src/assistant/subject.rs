//! What a question is about: a passage of a source or of the pages, followed to where
//! it is now, or the place of the caret.
//!
//! A passage is followed only through edits that left it alone. Nothing is looked for by
//! its number, its name or its words. If that is not enough, it is said, and the
//! researcher points at it again.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::changes::ChangeLog;
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lemma::desk::{Held, Live, Owner};
use exposition_workspace::lemma::papers::labels;
use exposition_workspace::passage::line_of;
use exposition_workspace::project::is_within;
use exposition_workspace::tex::{Build, PageSpan, SourceSpan};
use floem::prelude::*;

use super::Assistant;
use super::thread::{Origin, Passage, Refused, Thread};
use crate::file::{OpenFile, SaveState};
use crate::reader::is_same;
use crate::reader::reference::Reference;
use crate::shell::Shell;

const CHANGED: &str = "That passage has changed since you selected it. Select it again, then ask.";
/// More than this of a passage is not quoted.
const QUOTED: usize = 4_000;

fn quoted(text: &str) -> String {
    let end = exposition_workspace::passage::floor_boundary(text, QUOTED);
    if end < text.len() { format!("{}…", &text[..end]) } else { text.to_owned() }
}

/// The open files of this window, as the one who has them.
pub struct Files<'a> {
    pub shell: &'a Shell,
    /// The project that is asked about, which may not be the one that is open.
    pub root: &'a std::path::Path,
}

impl Files<'_> {
    fn is_here(&self) -> bool {
        self.shell.sources.folder.with_untracked(|folder| folder.as_deref().is_some_and(|one| is_same(one, self.root)))
    }

    /// The main document, if this is the project that is open.
    pub fn main_of(&self) -> Option<PathBuf> {
        Owner::main(self)
    }

    pub fn find(&self, path: &std::path::Path) -> Option<Rc<OpenFile>> {
        self.shell.open_file(path)
    }
}

impl Owner for Files<'_> {
    fn held(&self, path: &std::path::Path) -> Held {
        let Some(file) = self.find(path) else { return Held::Closed };
        let is_unsure =
            file.save_state.with_untracked(|state| matches!(state, SaveState::ChangedOnDisk | SaveState::Missing))
                || file.never_saved.with_untracked(Option::is_some);
        if is_unsure {
            return Held::Unsure;
        }
        Held::Live(Live {
            document: file.document_id.clone(),
            revision: file.revision.get_untracked(),
            text: Arc::from(file.text()),
            opened: file.opened(),
            line_ending: file.line_ending,
            is_writable: !file.is_read_only(),
        })
    }

    fn with_log(&self, path: &std::path::Path, look: &mut dyn FnMut(&ChangeLog)) {
        if let Some(file) = self.find(path) {
            look(&file.log());
        }
    }

    fn active(&self) -> Option<PathBuf> {
        let front = Effect::untrack(|| self.shell.file()).map(|file| file.path());
        front.filter(|path| is_within(self.root, path)).or_else(|| self.main())
    }

    fn main(&self) -> Option<PathBuf> {
        let session = self.shell.session.get_untracked().filter(|_| self.is_here())?;
        Some(session.paper.path())
    }

    fn lean_session(&self, path: &std::path::Path) -> Option<String> {
        self.shell.lean.session_of(path)
    }
}

impl Shell {
    /// An open file, whichever editor has it.
    pub fn open_file(&self, path: &std::path::Path) -> Option<Rc<OpenFile>> {
        if let Some(source) = self.sources.find(path) {
            return Some(source.file.clone());
        }
        self.lean
            .files
            .with_untracked(|all| all.iter().find(|one| is_same(&one.file.path(), path)).map(|one| one.file.clone()))
    }

    /// What is selected in the source that is worked with, and the caret if that is
    /// nothing.
    pub fn selected_in_source(&self) -> Option<(Rc<OpenFile>, Range<usize>)> {
        if let Some(lean) = self.lean.front_file() {
            return Some((lean.file.clone(), lean.view.selected()));
        }
        let source = self.front_source()?;
        Some((source.file.clone(), source.selected()))
    }
}

/// A passage with where it is now. One that the typesetter made is nowhere.
pub type Placed = (Passage, Option<Range<usize>>);

/// Where a passage of a PDF is, such as `paper.pdf · p. 17`, with what is printed on that page
/// if it is another number.
fn on_pages(pages: (usize, usize), label: Option<&str>) -> String {
    let (first, last) = (pages.0 + 1, pages.1 + 1);
    let place = if first == last { format!("p. {first}") } else { format!("pp. {first}–{last}") };
    match label {
        Some(label) if label != first.to_string() => format!("{place} (printed {label})"),
        _ => place,
    }
}

impl Assistant {
    /// Something was selected in a PDF that nobody typesets here. It is kept with the bytes
    /// that it was read from, so that another file under that name is never taken for it.
    pub fn select_in_paper(&self, paper: &Reference) {
        let thread = self.thread();
        let Some((document, span)) = paper.reader.selected().filter(|_| !thread.is_public) else { return };
        let Ok(hash) = ContentHash::try_from(document.fingerprint.clone()) else { return };
        let words = document.span_text(&span);
        if words.trim().is_empty() {
            return;
        }
        let labels = std::panic::AssertUnwindSafe(|| labels(document.pdf().syntax()));
        let label = std::panic::catch_unwind(labels).ok().and_then(|all| all.get(span.start.page).cloned().flatten());
        thread.attach(Passage {
            path: paper.path.clone(),
            file: paper.name.clone(),
            text: quoted(&words),
            range: None,
            origin: Origin::Paper { hash, pages: (span.start.page, span.end.page), label },
        });
    }

    /// A PDF that is read without a project goes along with the question, where everybody can
    /// see it and take it away. Its neighbours do not.
    pub fn follow_paper(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (this, window) = (Rc::downgrade(self), Rc::downgrade(shell));
        self.scope.create_effect(move |_| {
            let (Some(assistant), Some(shell)) = (this.upgrade(), window.upgrade()) else { return };
            let (thread, paper, project) = (assistant.current.get(), shell.reference(), assistant.project.get());
            let Some(paper) = paper.filter(|_| project.is_none() && !thread.is_public) else { return };
            Effect::untrack(|| {
                if !thread.is_new() || thread.offered.borrow().as_ref() == Some(&paper.path) {
                    return;
                }
                let others = thread.materials.get_untracked();
                if others.iter().any(|one| !thread.is_offered(one)) {
                    return;
                }
                thread.materials.set(Vec::new());
                thread.offered.replace(Some(paper.path.clone()));
                assistant.offer_material(&thread, &paper.path);
            });
        });
    }

    /// A passage of an open file, as it is now.
    fn passage_of(&self, shell: &Shell, file: &OpenFile, range: Range<usize>) -> Passage {
        let text = file.text();
        Passage {
            path: file.path(),
            file: shell.sources.name(&file.path()),
            text: quoted(text.get(range.clone()).unwrap_or_default()),
            range: Some(range),
            origin: Origin::Source { document: file.document_id.clone(), revision: file.revision.get_untracked() },
        }
    }

    /// Something was selected on the pages of the paper.
    pub fn select_on_page(&self, shell: &Shell, build: &Build, span: &PageSpan) {
        let thread = self.thread();
        if thread.project.is_none() && !thread.is_new() {
            return;
        }
        let parts = build.span_parts(span);
        // Where a line ends on the page there is a space already.
        let lines = build.span_text(span);
        let lines =
            lines.lines().map(|line| line.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" "));
        let text = quoted(&lines.collect::<Vec<_>>().join("\n"));
        let passage = |part: &SourceSpan, text: String| {
            let source = build.sources.get(part.file)?;
            Some(Passage {
                path: source.path.clone(),
                file: shell.sources.name(&source.path),
                text,
                range: Some(part.range.clone()),
                origin: Origin::Page { hash: source.hash },
            })
        };
        match parts.as_slice() {
            [] => {
                let Some(main) = build.sources.first() else {
                    return thread.refuse(Refused {
                        reason: "These pages are older than the source, so nobody knows what they came from. Ask once \
                                 the paper compiles."
                            .into(),
                        parts: Vec::new(),
                    });
                };
                thread.attach(Passage {
                    path: main.path.clone(),
                    file: shell.sources.name(&main.path),
                    text,
                    range: None,
                    origin: Origin::Page { hash: main.hash },
                });
            }
            [only] => {
                if let Some(passage) = passage(only, text) {
                    thread.attach(passage);
                }
            }
            several => {
                let parts: Vec<Passage> = several
                    .iter()
                    .filter_map(|part| {
                        let text = build.sources.get(part.file)?.text.get(part.range.clone())?.to_owned();
                        passage(part, quoted(&text))
                    })
                    .collect();
                let names: Vec<&str> = parts.iter().map(|part| part.file.as_str()).collect();
                let reason = format!("This goes over text from {}. Which part do you mean?", names.join(" and "));
                thread.refuse(Refused { reason, parts });
            }
        }
    }

    /// Follow what is selected in the sources. Something selected there takes the place
    /// of what was selected before, and is let go with its selection.
    pub fn follow_selection(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (this, window) = (Rc::downgrade(self), Rc::downgrade(shell));
        let seen = move |_| {
            let (assistant, shell) = (this.upgrade()?, window.upgrade()?);
            if let Some(source) = shell.front_source() {
                source.moves();
            }
            if let Some(lean) = shell.lean.front_file() {
                lean.view.moves();
            }
            let (file, range) = shell.selected_in_source()?;
            Effect::untrack(|| {
                let thread = assistant.thread();
                let has_source =
                    |one: &Option<Passage>| one.as_ref().is_some_and(|one| matches!(one.origin, Origin::Source { .. }));
                if range.is_empty() {
                    if thread.attached.with_untracked(has_source) {
                        thread.attached.set(None);
                    }
                } else if thread.project.as_ref().is_some_and(|project| is_within(&project.root, &file.path())) {
                    let passage = assistant.passage_of(&shell, &file, range);
                    if thread.attached.with_untracked(|known| known.as_ref() != Some(&passage)) {
                        thread.attach(passage);
                    }
                }
            });
            Some(())
        };
        self.scope.create_effect(move |_: Option<Option<()>>| seen(()));
    }

    /// The passage that a conversation is about, as it reads now. What Lemma or the
    /// researcher have changed within it since is a part of it.
    fn subject_now(&self, shell: &Shell, passage: &Passage) -> Option<(Passage, Range<usize>)> {
        let Origin::Source { document, revision } = &passage.origin else { return None };
        let file = shell.open_file(&passage.path)?;
        // It may be looked at while it is shown, and that is then looked at again.
        file.revision.track();
        if file.document_id != *document {
            return None;
        }
        let range = file.log().follow(passage.range.clone()?, *revision).ok()?;
        Some((self.passage_of(shell, &file, range.clone()), range))
    }

    /// The same for its chip: how it reads, and where it is. Without that it is not a
    /// part of the next question any more.
    pub fn subject_shown(&self, shell: &Shell, passage: &Passage) -> (Passage, Option<Range<usize>>) {
        match self.subject_now(shell, passage) {
            Some((now, range)) => (Passage { text: now.text, ..passage.clone() }, Some(range)),
            None => (passage.clone(), None),
        }
    }

    /// Where a passage is now, or why nobody can say.
    pub fn locate(&self, shell: &Shell, passage: &Passage) -> Result<Range<usize>, String> {
        let Some(range) = passage.range.clone() else {
            if passage.is_in_paper() {
                return Err("This is in a PDF, which has no source.".into());
            }
            return Err("This text is made by LaTeX. It is in no source.".into());
        };
        match (shell.open_file(&passage.path), &passage.origin) {
            (Some(file), Origin::Source { document, revision }) if file.document_id == *document => {
                file.log().translate(range, *revision).map_err(|_| CHANGED.into())
            }
            (Some(file), Origin::Page { hash }) => {
                let revision = file.revision_of(*hash).ok_or(CHANGED)?;
                file.log().translate(range, revision).map_err(|_| CHANGED.into())
            }
            (None, Origin::Page { hash }) => match files::load(&passage.path) {
                Ok(file) if file.hash == *hash => Ok(range),
                _ => Err(CHANGED.into()),
            },
            // It was closed since. Nobody followed it.
            _ => Err(CHANGED.into()),
        }
    }

    /// Where a passage is, for its chip, such as `main.tex · lines 3–5`.
    pub fn place(&self, shell: &Shell, passage: &Passage) -> String {
        if let Origin::Paper { pages, label, .. } = &passage.origin {
            return format!("{} · {}", passage.file, on_pages(*pages, label.as_deref()));
        }
        let place = match self.locate(shell, passage) {
            Ok(range) => match shell.open_file(&passage.path) {
                Some(file) => file.lines(&range),
                None => lines(&files::load(&passage.path).map(|file| file.text).unwrap_or_default(), &range),
            },
            Err(_) if passage.range.is_none() => "generated text".into(),
            Err(_) => "changed since".into(),
        };
        format!("{} · {place}", passage.file)
    }

    /// The passage that the next question of a conversation is about, with where it is
    /// now. One of an earlier question counts as long as it can be followed.
    pub fn about(&self, shell: &Shell, thread: &Thread) -> Result<Option<Placed>, String> {
        if let Some(passage) = thread.attached.get_untracked() {
            if passage.range.is_none() {
                return Ok(Some((passage, None)));
            }
            let range = self.locate(shell, &passage)?;
            return Ok(Some((passage, Some(range))));
        }
        let earlier = thread.subject.get_untracked();
        let now = Effect::untrack(|| earlier.and_then(|passage| self.subject_now(shell, &passage)));
        Ok(now.map(|(passage, range)| (passage, Some(range))))
    }

    /// The texts on the screen, for whoever reads the paper on another thread.
    pub fn on_screen(shell: &Shell) -> HashMap<PathBuf, String> {
        let sources = shell.sources.list.get_untracked();
        let lean = shell.lean.files.get_untracked();
        let files = sources.iter().map(|one| &one.file).chain(lean.iter().map(|one| &one.file));
        files.map(|file| (file.path(), file.text())).collect()
    }
}

/// The lines of a range in a text, such as `line 4` or `lines 4–9`.
pub fn lines(text: &str, range: &Range<usize>) -> String {
    match (line_of(text, range.start), line_of(text, range.end)) {
        (first, last) if first == last => format!("line {first}"),
        (first, last) => format!("lines {first}–{last}"),
    }
}
