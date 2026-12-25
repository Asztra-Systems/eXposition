//! Which build runs next, and which results still count.
//!
//! One build runs at a time and one waits. A newer request replaces the waiting
//! one and makes the running one superseded: whatever it produces, pages,
//! mappings and diagnostics alike, is dropped.

/// Orders builds: by the revision they compile, then by when they started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket {
    pub revision: u64,
    run: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    Built,
    Failed,
    /// The inputs changed while it ran, or it was cancelled.
    Discarded,
}

/// What to do with a finished build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Show its pages.
    Show,
    /// Keep the pages on screen and show its diagnostics.
    Report,
    Ignore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuildQueue {
    runs: u64,
    running: Option<Ticket>,
    waiting: Option<u64>,
    shown: Option<Ticket>,
    failed: Option<Ticket>,
}

impl BuildQueue {
    /// Ask for a build of `revision`. Returns the ticket to start now; when
    /// there is none, a build is running and should be cancelled.
    pub fn request(&mut self, revision: u64) -> Option<Ticket> {
        if self.running.is_some() {
            self.waiting = Some(self.waiting.unwrap_or(0).max(revision));
            return None;
        }
        Some(self.start(revision))
    }

    fn start(&mut self, revision: u64) -> Ticket {
        self.runs += 1;
        let ticket = Ticket { revision, run: self.runs };
        self.running = Some(ticket);
        ticket
    }

    /// Judge the result of `ticket`, and say which build to start next.
    pub fn finished(&mut self, ticket: Ticket, result: Finished) -> (Verdict, Option<Ticket>) {
        let superseded = self.waiting.is_some() || self.running != Some(ticket);
        let newest = self.shown.max(self.failed).is_none_or(|known| ticket > known);
        let verdict = match result {
            _ if superseded || !newest => Verdict::Ignore,
            Finished::Built => {
                self.shown = Some(ticket);
                self.failed = None;
                Verdict::Show
            }
            Finished::Failed => {
                self.failed = Some(ticket);
                Verdict::Report
            }
            Finished::Discarded => Verdict::Ignore,
        };
        let mut next = None;
        if self.running == Some(ticket) {
            self.running = None;
            next = self.waiting.take().map(|revision| self.start(revision));
        }
        (verdict, next)
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// The revision whose pages are shown.
    pub fn shown_revision(&self) -> Option<u64> {
        self.shown.map(|ticket| ticket.revision)
    }

    /// Whether the newest judged build failed.
    pub fn has_failed(&self) -> bool {
        self.failed.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_during_a_build_coalesce_into_one() {
        let mut queue = BuildQueue::default();
        let first = queue.request(1).unwrap();
        assert_eq!(queue.request(2), None);
        assert_eq!(queue.request(3), None);
        assert_eq!(queue.request(4), None);
        let (verdict, next) = queue.finished(first, Finished::Built);
        assert_eq!(verdict, Verdict::Ignore, "superseded pages are dropped");
        let latest = next.unwrap();
        assert_eq!(latest.revision, 4);
        assert_eq!(queue.finished(latest, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_revision(), queue.is_busy()), (Some(4), false));
    }

    #[test]
    fn a_failure_keeps_the_pages_and_a_later_success_clears_it() {
        let mut queue = BuildQueue::default();
        let good = queue.request(1).unwrap();
        queue.finished(good, Finished::Built);
        let broken = queue.request(2).unwrap();
        assert_eq!(queue.finished(broken, Finished::Failed), (Verdict::Report, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(1), true));
        let fixed = queue.request(3).unwrap();
        assert_eq!(queue.finished(fixed, Finished::Built), (Verdict::Show, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(3), false));
    }

    #[test]
    fn a_late_result_never_replaces_a_newer_one() {
        let mut queue = BuildQueue::default();
        let broken = queue.request(5).unwrap();
        queue.request(6);
        let (_, next) = queue.finished(broken, Finished::Discarded);
        let fixed = next.unwrap();
        queue.finished(fixed, Finished::Built);
        // The old run reports again after the newer pages are shown.
        assert_eq!(queue.finished(broken, Finished::Failed), (Verdict::Ignore, None));
        assert_eq!(queue.finished(broken, Finished::Built), (Verdict::Ignore, None));
        assert_eq!((queue.shown_revision(), queue.has_failed()), (Some(6), false));
    }

    #[test]
    fn a_late_result_does_not_disturb_the_running_build() {
        let mut queue = BuildQueue::default();
        let old = queue.request(1).unwrap();
        queue.request(2);
        let running = queue.finished(old, Finished::Discarded).1.unwrap();
        assert_eq!(queue.finished(old, Finished::Failed), (Verdict::Ignore, None));
        assert!(queue.is_busy());
        assert_eq!(queue.finished(running, Finished::Built).0, Verdict::Show);
    }
}
