//! Where places in the sources are on the pages that are shown.
//!
//! The sources go on while pages stay as they were typeset. A place is looked up
//! in the text that the pages were made of, and only if it is unchanged since. A
//! place that is new or was edited is on no page until the next one is built.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use exposition_workspace::changes::ChangeLog;
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::lean::positions::Lines;
use exposition_workspace::passage::{self, Environment};
use exposition_workspace::tex::{Build, PageSpan, Source, SourceSpan, statement};
use floem::prelude::*;

use crate::places::Hit;
use crate::reader::{Shown, is_same};
use crate::shell::Shell;

/// Some hits with the place each has on the pages.
pub struct Located {
    /// The pages that this is true of.
    pub shown: Rc<Shown>,
    spans: HashMap<usize, PageSpan>,
    /// The texts that the hits were in, and whether each is still as it was
    /// typeset.
    texts: Texts,
}

type Texts = HashMap<PathBuf, (ContentHash, bool)>;

impl Located {
    pub fn of(&self, hit: &Hit) -> Option<PageSpan> {
        self.spans.get(&hit.id).copied()
    }

    /// Whether a file still has the text that its hits were found in.
    pub fn is_true_of(&self, hit: &Hit, text: &str) -> bool {
        self.texts.get(&hit.place.file).is_some_and(|(hash, _)| *hash == ContentHash::of(text.as_bytes()))
    }

    /// Whether the file has changed since the pages were typeset.
    pub fn is_older_than(&self, hit: &Hit) -> bool {
        self.texts.get(&hit.place.file).is_some_and(|(_, is_typeset)| !is_typeset)
    }
}

/// A file with hits, as far as the interface thread knows it.
struct Known {
    path: PathBuf,
    /// Which of the sources of the pages it is.
    typeset: Option<usize>,
    /// Its text and its edits, if it is open, and what was typeset of them.
    open: Option<(String, ChangeLog, Option<u64>)>,
}

/// Leads from a text to the older one that was typeset.
struct WayBack<'a> {
    then: &'a str,
    now: &'a str,
    /// The unchanged lines: where each begins now, and where it was.
    lines: Option<Vec<(Range<usize>, Range<usize>)>>,
}

fn lines(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    text.split_inclusive('\n').map(move |line| {
        let whole = start..start + line.trim_end_matches(['\n', '\r']).len();
        start += line.len();
        whole
    })
}

impl<'a> WayBack<'a> {
    fn new(then: &'a str, now: &'a str, edits: Option<(&ChangeLog, u64)>) -> Option<Self> {
        if then == now {
            return Some(Self { then, now, lines: None });
        }
        let (log, revision) = edits?;
        let kept = lines(then).filter_map(|line| Some((log.translate(line.clone(), revision).ok()?, line)));
        let mut kept: Vec<_> = kept.filter(|(new, old)| now.get(new.clone()) == Some(&then[old.clone()])).collect();
        kept.sort_by_key(|(new, _)| new.start);
        Some(Self { then, now, lines: Some(kept) })
    }

    fn offset(&self, offset: usize) -> Option<usize> {
        let Some(lines) = &self.lines else { return Some(offset) };
        let at = lines.partition_point(|(new, _)| new.start <= offset);
        // An empty line that was put in begins where the next one does.
        let here = lines[..at].iter().rev().take(2).find(|(new, _)| offset <= new.end)?;
        Some(here.1.start + offset - here.0.start)
    }

    fn range(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let old = self.offset(range.start)?..self.offset(range.end)?;
        (self.then.get(old.clone()) == self.now.get(range.clone())).then_some(old)
    }
}

/// The stretches of the typeset text to look for, the closest first. A label or
/// a reference may have no text of its own, but its line has, or the statement
/// that begins in that line.
fn around(text: &str, environments: &[Environment], range: Range<usize>) -> [Range<usize>; WAYS] {
    let start = text[..range.start].rfind('\n').map_or(0, |end| end + 1);
    let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at);
    let begun = environments.iter().rfind(|one| (start..end).contains(&one.range.start) && one.range.end > end);
    let begun = begun.map_or(start..end, |environment| environment.range.clone());
    let paragraph = passage::paragraph_at(text, range.start);
    [range, start..end, begun, paragraph]
}

const WAYS: usize = 4;

fn locate(build: &Build, hits: &[(usize, Hit)], files: Vec<Known>) -> (HashMap<usize, PageSpan>, Texts) {
    let (mut owners, mut sought, mut texts) = (Vec::new(), Vec::new(), HashMap::new());
    for Known { path, typeset, open } in files {
        let (text, log, revision) = match open {
            Some((text, log, revision)) => (text, log, revision),
            None => match files::load(&path) {
                Ok(file) => (file.text, ChangeLog::default(), None),
                Err(_) => continue,
            },
        };
        let is_typeset = typeset.is_none_or(|file| *build.sources[file].text == *text);
        texts.insert(path.clone(), (ContentHash::of(text.as_bytes()), is_typeset));
        let Some(file) = typeset else { continue };
        let source: &Source = &build.sources[file];
        let edits = revision.map(|revision| (&log, revision));
        let Some(way) = WayBack::new(&source.text, &text, edits) else { continue };
        let (places, environments) = (Lines::of(&text), statement::environments(&source.text));
        for (id, hit) in hits.iter().filter(|(_, hit)| hit.place.file == path) {
            let Some(range) = way.range(&places.range(hit.place.span)) else { continue };
            owners.push(*id);
            sought.extend(around(&source.text, &environments, range).map(|range| SourceSpan { file, range }));
        }
    }
    let found = build.spans_of_sources(&sought);
    let closest = found.chunks(WAYS).map(|spans| spans.iter().find_map(|span| *span));
    (owners.into_iter().zip(closest).filter_map(|(id, span)| Some((id, span?))).collect(), texts)
}

impl Shell {
    /// Find hits on the pages of the paper that are shown now. Returns false when
    /// there are none. `then` is not called when others are shown by the time they
    /// are found.
    pub fn find_on_pages(self: &Rc<Self>, hits: &Rc<Vec<Hit>>, then: impl Fn(Rc<Located>) + 'static) -> bool {
        let Some(session) = self.session.get_untracked() else { return false };
        let shown = session.viewer.reader.shown;
        let Some(pages) = shown.get_untracked() else { return false };
        let Some(build) = pages.document.build().filter(|build| !build.detached).cloned() else { return false };
        let mut files: Vec<Known> = Vec::new();
        for path in hits.iter().map(|hit| &hit.place.file) {
            if files.iter().any(|known| known.path == *path) {
                continue;
            }
            let typeset = build.sources.iter().position(|source| is_same(&source.path, path));
            let open = self.sources.find(path).map(|source| {
                let revision = typeset.and_then(|file| source.file.revision_of(build.sources[file].hash));
                (source.file.text(), source.file.log().clone(), revision)
            });
            files.push(Known { path: path.clone(), typeset, open });
        }
        let hits: Vec<(usize, Hit)> = hits.iter().map(|hit| (hit.id, hit.clone())).collect();
        let found = self.scope.create_sender(move |(spans, texts)| {
            let is_shown = shown.with_untracked(|now| now.as_ref().is_some_and(|now| Rc::ptr_eq(now, &pages)));
            if is_shown {
                then(Rc::new(Located { shown: pages.clone(), spans, texts }));
            }
        });
        let build: Arc<Build> = build;
        std::thread::spawn(move || found(locate(&build, &hits, files)));
        true
    }
}

#[cfg(test)]
mod tests {
    use exposition_workspace::changes::Splice;

    use super::*;

    #[test]
    fn a_place_leads_back_only_through_lines_that_nobody_touched() {
        let then = "One.\nTwo \\ref{a}.\n\nThree.\n";
        let mut log = ChangeLog::default();
        log.record(vec![Splice::new(5..5, 5)]);
        let mut now = then.to_owned();
        now.insert_str(5, "New.\n");
        let find = |text: &str, words: &str| {
            let at = text.find(words).unwrap();
            at..at + words.len()
        };
        let way = WayBack::new(then, &now, Some((&log, 0))).unwrap();
        assert_eq!(way.range(&find(&now, "\\ref{a}")), Some(find(then, "\\ref{a}")));
        assert_eq!(way.range(&find(&now, "Two \\ref{a}.\n\nThree.")), Some(find(then, "Two \\ref{a}.\n\nThree.")));
        assert_eq!(way.range(&find(&now, "New.")), None);
        assert_eq!(way.range(&find(&now, "One.\nNew.\nTwo")), None);
        // An edit in the line, and a text of which no edits are known.
        let start = find(&now, "Two").start;
        log.record(vec![Splice::new(start..start + 3, 3)]);
        let other = now.replace("Two", "2nd");
        let way = WayBack::new(then, &other, Some((&log, 0))).unwrap();
        assert_eq!(way.range(&find(&other, "\\ref{a}")), None);
        assert_eq!(way.range(&find(&other, "Three.")), Some(find(then, "Three.")));
        assert!(WayBack::new(then, &other, None).is_none());
        assert_eq!(WayBack::new(then, then, None).unwrap().range(&(2..4)), Some(2..4));
    }
}
