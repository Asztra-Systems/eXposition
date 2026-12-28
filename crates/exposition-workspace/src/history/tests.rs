use std::fs;
use std::io::Read;
use std::path::PathBuf;

use tempfile::TempDir;

use super::capture::{GROUP, Save};
use super::restore::{Interrupted, Obstacle, Outcome, Plan, Scope, write_file};
use super::*;
use crate::files::{self, FileError};

const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;

struct Desk {
    timeline: Timeline,
    root: PathBuf,
    state: PathBuf,
    /// Last, so that what is open in it is closed first.
    _dir: TempDir,
}

/// A project that is opened for the first time, at some time or now.
fn desk_at(now: u64, files: &[(&str, &str)]) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let (root, state) = (dir.path().join("Interval Study"), dir.path().join("state"));
    fs::create_dir_all(&state).unwrap();
    fs::create_dir_all(&root).unwrap();
    for (name, text) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let history = History::open(&state).unwrap();
    history.set_clock(now);
    let timeline = history.timeline(&root).unwrap();
    Desk { timeline, root, state, _dir: dir }
}

fn desk(files: &[(&str, &str)]) -> Desk {
    desk_at(0, files)
}

/// The same, and gone through once.
fn known(files: &[(&str, &str)]) -> Desk {
    let desk = desk(files);
    desk.look();
    desk
}

const STUDY: [(&str, &str); 4] = [
    ("main.tex", "\\input{chapters/open/proof}\\input{chapters/closed/proof}\\input{afterword}"),
    ("chapters/open/proof.tex", "Consider this interval."),
    (CLOSED, "Consider this interval."),
    ("afterword.tex", "The end."),
];

fn study() -> Desk {
    known(&STUDY)
}

fn study_at(now: u64) -> Desk {
    let desk = desk_at(now, &STUDY);
    desk.look();
    desk
}

const CLOSED: &str = "chapters/closed/proof.tex";

impl Desk {
    /// Another program writes a file.
    fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }

    fn look(&self) {
        assert!(self.timeline.observe(&[], || false).unwrap());
    }

    fn save_by(&self, name: &str, text: &str, by: &[Author], run: Option<&str>) -> Save {
        let path = self.root.join(name);
        let before = ContentHash::of(&fs::read(&path).unwrap());
        let bytes = text.as_bytes();
        let after = ContentHash::of(bytes);
        let save = Save { path, before, after, by: by.to_vec(), run: run.map(str::to_owned) };
        self.timeline.announce(&save).unwrap();
        files::save(&save.path, text, false, before).unwrap();
        self.timeline.confirm(&save, bytes).unwrap();
        save
    }

    fn save(&self, name: &str, text: &str) {
        self.save_by(name, text, &[Author::You], None);
    }

    fn versions(&self) -> Vec<Version> {
        self.timeline.versions().unwrap()
    }

    fn newest(&self) -> Version {
        self.versions().remove(0)
    }

    fn text(&self, version: i64, name: &str) -> Option<String> {
        let tree = self.timeline.tree(version).unwrap();
        let kept = tree.get(&fold(name))?;
        Some(String::from_utf8(self.timeline.history.bytes(kept).unwrap()).unwrap())
    }

    /// End the application, and start it again.
    fn restart(self) -> Self {
        let Self { timeline, root, state, _dir } = self;
        drop(timeline);
        let timeline = History::open(&state).unwrap().timeline(&root).unwrap();
        Self { timeline, root, state, _dir }
    }

    fn plan(&self, version: i64, scope: Scope) -> Plan {
        self.look();
        self.timeline.plan(version, &scope).unwrap()
    }

    fn restore(&self, version: i64, scope: Scope) -> i64 {
        let plan = self.plan(version, scope);
        match self.timeline.restore(&plan, &[], write_file) {
            Outcome::Done(version) => version,
            other => panic!("{other:?}"),
        }
    }

    fn at(&self, now: u64) {
        self.timeline.history.set_clock(now);
    }
}

fn file(name: &str) -> Scope {
    Scope::File(name.into())
}

/// Contents as anyone can read them from the file of the history.
fn raw(state: &Path, text: &str) -> Option<Vec<u8>> {
    let db = Connection::open(state.join("history.db")).unwrap();
    let hash = ContentHash::of(text.as_bytes()).to_string();
    let query = "SELECT packed FROM contents WHERE hash = ?1";
    let packed: Vec<u8> = db.query_row(query, [hash], |row| row.get(0)).optional().unwrap()?;
    let mut bytes = Vec::new();
    ZlibDecoder::new(&packed[..]).read_to_end(&mut bytes).unwrap();
    Some(bytes)
}

#[test]
fn the_first_overwritten_bytes_survive_a_restart_and_can_be_brought_back_and_reversed() {
    let (old, new) = ("Consider this interval.", "Consider the closed interval.");
    // Nothing was gone through yet when the first save comes.
    let desk = desk(&[("main.tex", "main"), (CLOSED, old)]);
    desk.save(CLOSED, new);
    assert_eq!(raw(&desk.state, old).unwrap(), old.as_bytes());
    assert!(!desk.timeline.is_complete().unwrap(), "one file is no version of the project");
    let desk = desk.restart();
    desk.look();
    desk.timeline.close().unwrap();
    let versions = desk.versions();
    assert_eq!(versions.len(), 2);
    let (original, changed) = (&versions[1], &versions[0]);
    assert_eq!((original.reason, original.changes.len()), (Reason::Original, 0));
    assert_eq!(desk.text(original.number, CLOSED).unwrap(), old);
    assert_eq!(desk.text(original.number, "main.tex").unwrap(), "main");
    let change = Change { path: CLOSED.into(), happened: Happened::Modified, by: vec![Author::You] };
    assert_eq!(changed.changes, [change]);

    let restored = desk.restore(original.number, file(CLOSED));
    assert_eq!(desk.read(CLOSED), old);
    let restored = desk.timeline.version(restored).unwrap();
    assert_eq!((restored.reason, restored.origin.unwrap().version), (Reason::Restored, original.number));
    assert_eq!(restored.changes[0].by, [Author::Restored]);

    let desk = desk.restart();
    desk.look();
    let before = desk.versions().into_iter().find(|version| version.is_before_restore).unwrap();
    assert_eq!(before.number, changed.number);
    desk.restore(before.number, file(CLOSED));
    assert_eq!(desk.read(CLOSED), new);
    assert_eq!(desk.versions().len(), 4, "nothing went away");
}

#[test]
fn a_second_name_does_not_take_the_place_of_the_first() {
    let desk = study();
    let first = desk.timeline.keep_as("Before the rewrite").unwrap().unwrap();
    assert_eq!(desk.timeline.keep_as("Before the rewrite").unwrap(), Some(first));
    let second = desk.timeline.keep_as("Sent to a colleague").unwrap().unwrap();
    let names: Vec<_> = desk.versions().into_iter().map(|version| (version.number, version.name.unwrap())).collect();
    assert_eq!(names, [(second, "Sent to a colleague".into()), (first, "Before the rewrite".into())]);
    assert_eq!(desk.timeline.tree(first).unwrap(), desk.timeline.tree(second).unwrap());
    desk.save(CLOSED, "More.");
    assert!(desk.timeline.keep_as("Later").unwrap().unwrap() > second);
}

#[test]
fn a_project_comes_back_as_a_whole_and_goes_forward_again() {
    let desk = study();
    let a = desk.newest().number;
    desk.timeline.set_name(a, Some("Before the rewrite")).unwrap();
    desk.save(CLOSED, "Consider the closed interval.");
    desk.save("afterword.tex", "The end.\n\nOnly the closed interval has a maximum.\n");
    let desk = desk.restart();
    let plan = desk.plan(a, Scope::Project);
    let paths: Vec<_> = plan.steps.iter().map(|step| &*step.path).collect();
    assert_eq!(paths, ["afterword.tex", CLOSED]);
    assert!(plan.is_possible());
    assert_eq!(desk.versions().len(), 1, "looking at a plan makes no version");

    desk.restore(a, file(CLOSED));
    let b = desk.versions().iter().find(|version| version.is_before_restore).unwrap().number;
    assert_eq!(desk.read(CLOSED), "Consider this interval.");
    assert!(desk.read("afterword.tex").contains("maximum"));
    desk.restore(b, Scope::Project);
    assert_eq!(desk.read(CLOSED), "Consider the closed interval.");
    desk.restore(a, Scope::Project);
    assert_eq!((desk.read(CLOSED), desk.read("afterword.tex")), ("Consider this interval.".into(), "The end.".into()));
    let numbers: Vec<i64> = desk.versions().iter().map(|version| version.number).collect();
    assert!(numbers.contains(&a) && numbers.contains(&b));
    assert_eq!(numbers.len(), 5);

    // It is like that already, so nothing happens.
    let plan = desk.plan(a, Scope::Project);
    assert!(plan.is_empty());
    assert!(matches!(desk.timeline.restore(&plan, &[], write_file), Outcome::Done(_)));
    assert_eq!(desk.versions().len(), 5);
}

#[test]
fn some_minutes_of_writing_are_one_version() {
    let desk = study();
    desk.at(1_000 * DAY);
    for second in 0..=9 * 60 {
        desk.at(1_000 * DAY + second * 1000);
        if second % 2 == 0 {
            desk.save("afterword.tex", &format!("Line {second}"));
        }
    }
    // Nobody writes for hours.
    desk.at(1_000 * DAY + 5 * 60 * MINUTE);
    desk.save("afterword.tex", "Later");
    desk.timeline.close().unwrap();
    desk.timeline.close().unwrap();
    let versions = desk.versions();
    assert_eq!(versions.len(), 4, "the original, two of writing, and one of later");
    assert_eq!(desk.text(versions[2].number, "afterword.tex").unwrap(), "Line 298");
    assert_eq!(versions[2].made, 1_000 * DAY + 298_000, "when it was written, not when it was put away");
    assert_eq!(desk.text(versions[1].number, "afterword.tex").unwrap(), "Line 540");
    let usage = desk.timeline.history.usage().unwrap();
    assert!(usage.distinct < 400, "what was written in between is not kept: {usage:?}");
    assert_eq!(GROUP, 5 * MINUTE);
}

#[test]
fn an_edit_of_lemma_has_a_version_before_and_after_it() {
    let desk = study();
    desk.save("afterword.tex", "Mine.");
    // Typed while the edit waited, and saved with it.
    let both = [Author::You, Author::Lemma];
    let save = desk.save_by("main.tex", "Mine, and Lemma's.", &both, Some("run-1"));
    let versions = desk.versions();
    assert_eq!(versions.len(), 3);
    assert_eq!((versions[0].authors(), &versions[0].runs[..]), (both.to_vec(), &["run-1".to_owned()][..]));
    assert_eq!(versions[1].authors(), [Author::You]);
    assert_eq!(desk.text(versions[1].number, "afterword.tex").unwrap(), "Mine.");
    // The answer got lost, and it is asked for again.
    desk.save_by("main.tex", "Mine, and Lemma's.", &both, Some("run-1"));
    desk.timeline.confirm(&save, b"Mine, and Lemma's.").unwrap();
    assert_eq!(desk.versions().len(), 3);
    // A write that fails leaves nothing.
    let failed = Save { before: save.after, after: ContentHash::of(b"x"), run: Some("run-2".into()), ..save };
    desk.timeline.announce(&failed).unwrap();
    desk.timeline.withdraw(&failed).unwrap();
    desk.look();
    desk.timeline.close().unwrap();
    assert_eq!(desk.versions().len(), 3);
}

#[test]
fn another_process_writes_into_the_same_timeline() {
    let desk = study();
    let other = History::open(&desk.state).unwrap().timeline(&desk.root).unwrap();
    let there = Desk {
        timeline: other,
        root: desk.root.clone(),
        state: desk.state.clone(),
        _dir: tempfile::tempdir().unwrap(),
    };
    there.save_by("main.tex", "Lemma's.", &[Author::Lemma], Some("run-1"));
    // The window comes back and finds it known.
    desk.look();
    assert_eq!(desk.newest().authors(), [Author::Lemma]);
    assert_eq!(desk.versions().len(), 2);
}

#[test]
fn what_another_program_wrote_is_told_apart() {
    let desk = study();
    desk.save("afterword.tex", "Mine.");
    desk.write("afterword.tex", "Theirs.");
    desk.write("new.tex", "New.");
    fs::rename(desk.root.join(CLOSED), desk.root.join("chapters/closed.tex")).unwrap();
    // The same contents are at two places, so it is not known which moved there.
    desk.write("chapters/open/proof.tex", "Open.");
    desk.look();
    let versions = desk.versions();
    assert_eq!(versions.len(), 3);
    assert_eq!(versions[0].authors(), [Author::External]);
    let changes: Vec<_> = versions[0].changes.iter().map(|change| (&*change.path, change.happened.clone())).collect();
    let moved = Happened::Moved { from: CLOSED.into(), modified: false };
    assert_eq!(
        changes,
        [
            ("afterword.tex", Happened::Modified),
            ("chapters/closed.tex", moved),
            ("chapters/open/proof.tex", Happened::Modified),
            ("new.tex", Happened::Added),
        ]
    );
    assert_eq!(desk.text(versions[1].number, "afterword.tex").unwrap(), "Mine.", "it was saved, and is not lost");
    // It is replaced before anyone looked.
    desk.write("afterword.tex", "Theirs again.");
    desk.save("afterword.tex", "Mine again.");
    desk.timeline.close().unwrap();
    let versions = desk.versions();
    assert_eq!(versions[1].authors(), [Author::External]);
    assert_eq!(desk.text(versions[1].number, "afterword.tex").unwrap(), "Theirs again.");
    assert_eq!(versions[0].authors(), [Author::You]);
}

#[test]
fn the_file_tells_how_far_a_crash_let_a_save_come() {
    let desk = study();
    let save = |before: &str, after: &str| Save {
        path: desk.root.join("afterword.tex"),
        before: ContentHash::of(before.as_bytes()),
        after: ContentHash::of(after.as_bytes()),
        by: vec![Author::Lemma],
        run: None,
    };
    // Written, and never confirmed.
    desk.timeline.announce(&save("The end.", "One.")).unwrap();
    desk.write("afterword.tex", "One.");
    desk.look();
    desk.timeline.close().unwrap();
    assert_eq!(desk.newest().authors(), [Author::Lemma]);
    // The next save comes before anyone looks.
    desk.timeline.announce(&save("One.", "Two.")).unwrap();
    desk.write("afterword.tex", "Two.");
    desk.save("afterword.tex", "Three.");
    desk.timeline.close().unwrap();
    assert_eq!(desk.newest().authors(), [Author::You, Author::Lemma]);
    // Never written.
    desk.timeline.announce(&save("Three.", "Four.")).unwrap();
    desk.look();
    desk.timeline.close().unwrap();
    assert_eq!(desk.versions().len(), 3);
    // Something else is there now.
    desk.timeline.announce(&save("Three.", "Four.")).unwrap();
    desk.write("afterword.tex", "Five.");
    desk.look();
    assert_eq!(desk.newest().authors(), [Author::Unknown]);
}

#[test]
fn a_file_keeps_its_past_when_it_moves_and_another_at_its_place_has_none() {
    let desk = study();
    let first = desk.newest().number;
    let (from, to) = (desk.root.join("chapters/closed"), desk.root.join("chapters/compact"));
    fs::rename(&from, &to).unwrap();
    desk.timeline.moved(&from, &to).unwrap();
    let moved = Happened::Moved { from: CLOSED.into(), modified: false };
    assert_eq!(desk.newest().changes[0].happened, moved);
    // A folder of the old name comes, with a file of the old name.
    desk.write(CLOSED, "Something else entirely.");
    desk.timeline.made(&desk.root.join(CLOSED)).unwrap();
    let plan = desk.plan(first, file(CLOSED));
    assert_eq!(plan.obstacles, [(CLOSED.into(), Obstacle::Taken)]);
    let plan = desk.plan(first, Scope::Project);
    let now = "chapters/compact/proof.tex".to_owned();
    assert!(plan.obstacles.contains(&(CLOSED.into(), Obstacle::MovedTo(now))));
    // Once the other one is gone, the old path is free.
    fs::remove_file(desk.root.join(CLOSED)).unwrap();
    desk.timeline.removed(&desk.root.join(CLOSED)).unwrap();
    let plan = desk.plan(first, file(CLOSED));
    assert_eq!((plan.steps[0].before, plan.also_at.as_deref()), (None, Some("chapters/compact/proof.tex")));
    desk.restore(first, file(CLOSED));
    assert_eq!(desk.read(CLOSED), "Consider this interval.");
    assert_eq!(desk.read("chapters/compact/proof.tex"), "Consider this interval.");
}

#[test]
fn a_deleted_file_comes_back_where_it_was() {
    let desk = study();
    let first = desk.newest().number;
    fs::remove_dir_all(desk.root.join("chapters/closed")).unwrap();
    desk.timeline.removed(&desk.root.join("chapters/closed")).unwrap();
    assert_eq!(desk.newest().changes[0].happened, Happened::Deleted);
    let restored = desk.restore(first, Scope::Project);
    assert_eq!(desk.read(CLOSED), "Consider this interval.");
    assert_eq!(desk.timeline.version(restored).unwrap().changes[0].happened, Happened::Added);
    // It is the same file, so what came before still counts.
    desk.save(CLOSED, "Changed.");
    assert_eq!(desk.plan(first, file(CLOSED)).obstacles, []);
}

#[test]
fn moves_and_deletions_while_the_project_is_gone_through_lose_nothing() {
    let desk = desk(&[("main.tex", "main"), ("a/one.tex", "one"), ("b/two.tex", "two")]);
    let (from, to) = (desk.root.join("a"), desk.root.join("c"));
    fs::rename(&from, &to).unwrap();
    desk.timeline.moved(&from, &to).unwrap();
    desk.look();
    desk.timeline.close().unwrap();
    let versions = desk.versions();
    assert_eq!(desk.text(versions[1].number, "a/one.tex").unwrap(), "one");
    assert_eq!(desk.text(versions[1].number, "c/one.tex"), None);
    let moved = Happened::Moved { from: "a/one.tex".into(), modified: false };
    assert_eq!((versions[0].changes.len(), &versions[0].changes[0].happened), (1, &moved));
}

#[test]
fn later_files_keep_a_project_from_coming_back_in_place() {
    let desk = study();
    let first = desk.newest().number;
    desk.write("later.tex", "Later.");
    let plan = desk.plan(first, Scope::Project);
    assert_eq!(plan.obstacles, [("later.tex".into(), Obstacle::Later)]);
    assert!(!plan.is_possible());

    let place = desk.root.parent().unwrap();
    let new = desk.timeline.recover(first, place, "Interval Study, earlier").unwrap();
    let mut names: Vec<_> = walk(&new);
    names.sort();
    assert_eq!(names, ["afterword.tex", CLOSED, "chapters/open/proof.tex", "main.tex"]);
    assert_eq!(fs::read_to_string(new.join("afterword.tex")).unwrap(), "The end.");
    assert!(desk.timeline.recover(first, place, "Interval Study, earlier").unwrap_err().contains("already exists"));
    assert_eq!(fs::read_dir(place).unwrap().count(), 3, "no draft is left");
}

fn walk(folder: &Path) -> Vec<String> {
    let entries = crate::project::walk(folder, 100, || false);
    entries
        .iter()
        .filter(|entry| !entry.is_folder())
        .map(|entry| crate::project::relative(folder, &entry.path))
        .collect()
}

#[test]
fn a_change_after_the_plan_was_shown_makes_another_plan() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "Mine.");
    let plan = desk.plan(first, file(CLOSED));
    assert_eq!(plan.by, [Author::You]);
    desk.write(CLOSED, "Theirs.");
    let Outcome::Changed(fresh) = desk.timeline.restore(&plan, &[], write_file) else { panic!("it was written over") };
    assert_eq!(desk.read(CLOSED), "Theirs.");
    assert_eq!(fresh.by, [Author::You, Author::External]);
    // And at the very last moment.
    let last = |path: &Path, step: &super::restore::Step, bytes: &[u8]| {
        fs::write(path, "The newest.").unwrap();
        write_file(path, step, bytes)
    };
    let Outcome::Refused(why) = desk.timeline.restore(&fresh, &[], last) else { panic!("it was written over") };
    assert!(why.contains("changed on disk") && why.contains("Nothing was changed"), "{why}");
    assert_eq!(desk.read(CLOSED), "The newest.");
    assert_eq!(desk.timeline.interrupted().unwrap(), None);
    desk.look();
    assert_eq!(desk.text(desk.newest().number, CLOSED).unwrap(), "The newest.");
}

/// Restores two files, and fails at the second.
fn cut_short(desk: &Desk, plan: &Plan) -> Interrupted {
    let mut count = 0;
    let fails = |path: &Path, step: &super::restore::Step, bytes: &[u8]| {
        count += 1;
        if count == 2 {
            let source = std::io::Error::other("the disk is gone");
            return Err(FileError::Io { path: path.to_path_buf(), source });
        }
        write_file(path, step, bytes)
    };
    match desk.timeline.restore(plan, &[], fails) {
        Outcome::Stopped(stopped) => stopped,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_restore_that_was_cut_short_after_it_made_a_file_can_be_ended_or_taken_back() {
    for goes_on in [true, false] {
        let desk = study();
        let first = desk.newest().number;
        fs::remove_file(desk.root.join("afterword.tex")).unwrap();
        desk.look();
        desk.save(CLOSED, "B.");
        desk.save("main.tex", "B too.");
        let plan = desk.plan(first, Scope::Project);
        let stopped = cut_short(&desk, &plan);
        assert_eq!((&stopped.written, &stopped.made), (&vec!["afterword.tex".to_owned()], &stopped.written));

        let desk = desk.restart();
        desk.look();
        if goes_on {
            let plan = desk.plan(first, Scope::Project);
            assert!(plan.is_possible(), "{:?}", plan.obstacles);
            assert_eq!(plan.steps.len(), 2);
            assert!(matches!(desk.timeline.restore(&plan, &[], write_file), Outcome::Done(_)));
            assert_eq!(desk.read("main.tex"), STUDY[0].1);
        } else {
            let back = desk.plan(stopped.before, Scope::Files(stopped.written.clone()));
            assert_eq!((back.steps.len(), &back.staying), (0, &stopped.made), "it is not hidden that it stays");
        }
        // Once it goes on being written, it is still the same file.
        desk.save("afterword.tex", "More.");
        assert!(desk.plan(first, file("afterword.tex")).is_possible());
    }
}

#[test]
fn a_restore_that_changed_nothing_protects_nothing() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "B.");
    desk.restore(first, file(CLOSED));
    let replaced = desk.versions().into_iter().find(|version| version.is_before_restore).unwrap().number;
    desk.save("afterword.tex", "Later.");
    let plan = desk.plan(first, file("afterword.tex"));
    let fails = |path: &Path, _: &super::restore::Step, _: &[u8]| {
        Err(FileError::Io { path: path.to_path_buf(), source: std::io::Error::other("it is locked") })
    };
    assert!(matches!(desk.timeline.restore(&plan, &[], fails), Outcome::Refused(_)));
    let marked: Vec<i64> = desk.versions().iter().filter(|one| one.is_before_restore).map(|one| one.number).collect();
    assert_eq!(marked, [replaced]);
    assert_eq!(desk.timeline.interrupted().unwrap(), None);
}

#[cfg(windows)]
#[test]
fn a_file_that_another_program_holds_is_not_gone() {
    use std::os::windows::fs::OpenOptionsExt;
    let desk = study();
    let first = desk.newest().number;
    desk.save("afterword.tex", "Mine.");
    desk.timeline.close().unwrap();
    let count = desk.versions().len();
    let path = desk.root.join("afterword.tex");
    // Something about it has to be new, or it is not read.
    let desk = desk.restart();
    let shut = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(fs::read(&path).is_err());
    desk.look();
    drop(shut);
    desk.look();
    assert_eq!(desk.versions().len(), count);
    assert_eq!(desk.newest().omitted, []);
    assert!(desk.plan(first, file("afterword.tex")).is_possible());
}

/// Nobody else can open this file for as long as the value lives.
#[cfg(windows)]
fn shut(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
    assert!(fs::read(path).is_err());
    file
}

#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_read_says_nothing_about_how_far_a_restore_came() {
    for is_made in [true, false] {
        let desk = study();
        let first = desk.newest().number;
        if is_made {
            fs::remove_file(desk.root.join("afterword.tex")).unwrap();
        } else {
            desk.save("afterword.tex", "B.");
        }
        desk.save(CLOSED, "B too.");
        let plan = desk.plan(first, Scope::Project);
        let stopped = cut_short(&desk, &plan);
        assert_eq!(stopped.written, ["afterword.tex"]);

        let desk = desk.restart();
        let held = shut(&desk.root.join("afterword.tex"));
        desk.look();
        let stopped = desk.timeline.interrupted().unwrap().unwrap();
        assert_eq!(stopped.waiting, [CLOSED], "it is not known that afterword.tex was not written");
        assert_eq!(stopped.other, Vec::<String>::new(), "nor that something else wrote it");
        assert_eq!(stopped.unread, ["afterword.tex"]);
        // It cannot be ended on a guess, and what it replaced stays protected.
        assert!(!desk.timeline.dismiss(stopped.number).unwrap());
        assert!(desk.timeline.version(stopped.before).unwrap().is_before_restore);
        assert_eq!(desk.timeline.interrupted().unwrap().as_ref(), Some(&stopped));

        drop(held);
        desk.look();
        let known = desk.timeline.interrupted().unwrap().unwrap();
        assert_eq!((&known.written[..], known.made.is_empty()), (&["afterword.tex".to_owned()][..], !is_made));
        assert_eq!(known.unread, Vec::<String>::new());
        assert_eq!(desk.newest().authors(), [Author::Restored]);
        assert!(desk.timeline.dismiss(known.number).unwrap());
        assert!(desk.timeline.version(known.before).unwrap().is_before_restore);
        assert_eq!(desk.timeline.interrupted().unwrap(), None);
        // It is still the file that it was in the first version.
        desk.save("afterword.tex", "More.");
        assert!(desk.plan(first, file("afterword.tex")).is_possible());
    }
}

#[cfg(windows)]
#[test]
fn a_restore_that_a_held_file_stopped_at_once_protects_nothing() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "B.");
    desk.restore(first, file(CLOSED));
    let replaced = desk.versions().into_iter().find(|version| version.is_before_restore).unwrap().number;
    desk.save("afterword.tex", "Later.");
    let plan = desk.plan(first, file("afterword.tex"));
    let mut held = None;
    let outcome = desk.timeline.restore(&plan, &[], |path, step, bytes| {
        held = Some(shut(path));
        write_file(path, step, bytes)
    });
    assert!(matches!(outcome, Outcome::Refused(_)), "{outcome:?}");
    let marked: Vec<i64> = desk.versions().iter().filter(|one| one.is_before_restore).map(|one| one.number).collect();
    assert_eq!(marked, [replaced]);
    assert_eq!(desk.timeline.interrupted().unwrap(), None);
}

#[test]
fn a_write_that_only_could_not_be_recorded_keeps_its_author() {
    let desk = study();
    let state = crate::state::State::open(&desk.state).unwrap();
    let (path, text) = (desk.root.join(CLOSED), "By Lemma.");
    let (before, after) = (ContentHash::of(&fs::read(&path).unwrap()), ContentHash::of(text.as_bytes()));
    let save = Save { path: path.clone(), before, after, by: vec![Author::Lemma], run: Some("one".into()) };
    let written = state.save_kept(Some(&desk.timeline), &save, (text, false), || {
        files::save(&path, text, false, before).unwrap();
        Err::<ContentHash, _>("the record is busy")
    });
    assert!(written.is_err());
    desk.look();
    desk.timeline.close().unwrap();
    assert_eq!(desk.newest().authors(), [Author::Lemma]);
}

#[test]
fn a_restore_that_was_cut_short_is_known_the_next_time() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "B.");
    desk.save("afterword.tex", "B too.");
    let plan = desk.plan(first, Scope::Project);
    let stopped = cut_short(&desk, &plan);
    assert_eq!(
        (&stopped.written[..], &stopped.waiting[..]),
        (&["afterword.tex".to_owned()][..], &[CLOSED.to_owned()][..])
    );
    assert!(stopped.trouble.unwrap().contains("the disk is gone"));

    let desk = desk.restart();
    desk.look();
    let stopped = desk.timeline.interrupted().unwrap().unwrap();
    assert_eq!(desk.newest().authors(), [Author::Restored], "it was no other program");
    assert_eq!(desk.text(stopped.before, "afterword.tex").unwrap(), "B too.");
    // Back to what was before, as far as it was written.
    let back = desk.plan(stopped.before, Scope::Files(stopped.written.clone()));
    assert_eq!(back.steps.len(), 1);
    assert!(matches!(desk.timeline.restore(&back, &[], write_file), Outcome::Done(_)));
    desk.timeline.dismiss(stopped.number).unwrap();
    assert_eq!((desk.read("afterword.tex"), desk.read(CLOSED)), ("B too.".into(), "B.".into()));
    assert_eq!(desk.timeline.interrupted().unwrap(), None);
}

/// What of the history would be left if the power failed: each file as it was when
/// it was last written through to the disk.
#[cfg(windows)]
mod power {
    #![allow(unsafe_code)]

    use std::cell::RefCell;
    use std::ffi::{CStr, OsString};
    use std::os::windows::ffi::OsStringExt;
    use std::sync::Once;

    use rusqlite::ffi;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, GetFinalPathNameByHandleW};

    use super::*;

    const FLUSH: &CStr = c"FlushFileBuffers";

    thread_local! {
        /// Where copies go of what this thread writes through.
        static SAFE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn flush(file: HANDLE) -> i32 {
        // SAFETY: SQLite passes the handle of a file that it has open, and the
        // buffer is as long as is said.
        let (done, path) = unsafe {
            let done = FlushFileBuffers(file);
            let mut name = [0u16; 1024];
            let length = GetFinalPathNameByHandleW(file, name.as_mut_ptr(), name.len() as u32, 0) as usize;
            (done, PathBuf::from(OsString::from_wide(&name[..length.min(name.len())])))
        };
        SAFE.with_borrow(|safe| {
            if let Some(safe) = safe {
                fs::copy(&path, safe.join(path.file_name().unwrap())).unwrap();
            }
        });
        done
    }

    /// From now on, for this thread. What is there already counts as safe.
    pub fn watch(state: &Path, safe: &Path) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: the file system of SQLite outlives the process, and the function
            // has the signature of the one that it stands for.
            unsafe {
                let system = ffi::sqlite3_vfs_find(std::ptr::null());
                let set = (*system).xSetSystemCall.unwrap();
                let flush: unsafe extern "system" fn(HANDLE) -> i32 = flush;
                let flush =
                    std::mem::transmute::<unsafe extern "system" fn(HANDLE) -> i32, unsafe extern "C" fn()>(flush);
                assert_eq!(set(system, FLUSH.as_ptr(), Some(flush)), ffi::SQLITE_OK);
            }
        });
        fs::create_dir_all(safe).unwrap();
        for name in ["history.db", "history.db-wal"] {
            fs::copy(state.join(name), safe.join(name)).unwrap();
        }
        SAFE.set(Some(safe.to_path_buf()));
    }

    pub fn fail() {
        SAFE.set(None);
    }
}

#[cfg(windows)]
#[test]
fn a_restore_is_on_the_disk_before_the_first_file_is_replaced() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "B.");
    desk.save("afterword.tex", "B too.");
    let plan = desk.plan(first, Scope::Project);
    let safe = desk.state.parent().unwrap().join("safe");
    power::watch(&desk.state, &safe);
    let mut count = 0;
    let outcome = desk.timeline.restore(&plan, &[], |path, step, bytes| {
        count += 1;
        if count == 1 {
            return write_file(path, step, bytes);
        }
        // The power fails here: nothing after this gets anywhere.
        power::fail();
        Err(FileError::Io { path: path.to_path_buf(), source: std::io::Error::other("the power is gone") })
    });
    assert!(matches!(outcome, Outcome::Stopped(_)), "{outcome:?}");

    let history = History::open(&safe).unwrap();
    let timeline = history.timeline(&desk.root).unwrap();
    let stopped = timeline.interrupted().unwrap().expect("nobody would know that a file was replaced");
    assert_eq!(
        (&stopped.written[..], &stopped.waiting[..]),
        (&["afterword.tex".to_owned()][..], &[CLOSED.to_owned()][..])
    );
    let before = timeline.version(stopped.before).unwrap();
    assert!(before.is_before_restore);
    let tree = timeline.tree(before.number).unwrap();
    assert_eq!(history.bytes(&tree["afterword.tex"]).unwrap(), b"B too.", "what was replaced is safe");
}

#[test]
fn bytes_that_are_no_plain_text_come_back_as_they_were() {
    let desk = study();
    let path = desk.root.join("notes.txt");
    let bytes = b"\xEF\xBB\xBFOne\r\nTwo\n\r\n\xE9";
    fs::write(&path, bytes).unwrap();
    desk.look();
    let kept = desk.newest().number;
    fs::write(&path, "One\nTwo").unwrap();
    desk.look();
    desk.restore(kept, file("notes.txt"));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[cfg(windows)]
#[test]
fn nothing_is_written_through_a_link() {
    let desk = study();
    let first = desk.newest().number;
    let (closed, elsewhere) = (desk.root.join("chapters/closed"), desk.root.parent().unwrap().join("elsewhere"));
    fs::create_dir(&elsewhere).unwrap();
    fs::remove_dir_all(&closed).unwrap();
    let mut link = std::process::Command::new("cmd");
    link.args(["/c", "mklink", "/J"]).arg(&closed).arg(&elsewhere);
    assert!(link.output().unwrap().status.success());
    let plan = desk.plan(first, file(CLOSED));
    assert!(matches!(&plan.obstacles[..], [(_, Obstacle::Unsafe(_))]), "{plan:?}");
    // The plan is older than the link.
    let steps = vec![super::restore::Step {
        path: CLOSED.into(),
        before: None,
        after: ContentHash::of(b"Consider this interval."),
    }];
    let old = Plan { steps, obstacles: Vec::new(), ..plan };
    assert!(matches!(desk.timeline.restore(&old, &[], write_file), Outcome::Changed(_)));
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
}

#[test]
fn old_versions_get_fewer_and_what_is_needed_stays() {
    let desk = study_at(400 * DAY);
    let now = 1_000 * DAY;
    let mut times: Vec<u64> = Vec::new();
    // Every ten minutes of two days, then every six hours of a hundred, then daily.
    times.extend((0..400).rev().map(|day| now - (100 + day) * DAY));
    times.extend((8..400).rev().map(|step| now - step * 6 * 60 * MINUTE));
    times.extend((0..288).rev().map(|step| now - step * 10 * MINUTE));
    for (index, time) in times.iter().enumerate() {
        desk.at(*time);
        desk.save("afterword.tex", &format!("Text {index}"));
        desk.timeline.close().unwrap();
    }
    desk.at(now);
    let all = desk.versions();
    assert_eq!(all.len(), times.len() + 1);
    let named = all[700].number;
    desk.timeline.set_name(named, Some("Submitted")).unwrap();
    let used = all[800].number;
    desk.timeline.history.hold(used);
    desk.timeline.history.thin().unwrap();
    let kept = desk.versions();
    let within = |from: u64, to: u64| kept.iter().filter(|version| (from..to).contains(&(now - version.made))).count();
    assert_eq!(within(0, DAY), 144, "all of the last day");
    assert!((24..=26).contains(&within(DAY, 2 * DAY)), "hourly: {}", within(DAY, 2 * DAY));
    let daily = within(7 * DAY, 90 * DAY);
    assert!((83..=85).contains(&daily), "daily: {daily}");
    let weekly = within(90 * DAY, 501 * DAY);
    assert!((58..=63).contains(&weekly), "weekly: {weekly}");
    let has = |number: i64| kept.iter().any(|version| version.number == number);
    assert!(has(named) && has(used) && has(all[0].number) && has(all.last().unwrap().number));
    for version in &kept {
        assert_eq!(desk.timeline.tree(version.number).unwrap().len(), 4);
        assert!(desk.text(version.number, "afterword.tex").is_some());
        assert!(version.reason == Reason::Original || !version.changes.is_empty());
    }
    assert_eq!(desk.timeline.history.thin().unwrap(), 0, "once is enough");
}

#[test]
fn a_version_takes_over_the_changes_of_one_that_went() {
    let desk = study_at(900 * DAY);
    let now = 1_000 * DAY;
    desk.at(now - 60 * DAY);
    desk.save_by("main.tex", "Lemma's.", &[Author::Lemma], Some("run-1"));
    desk.at(now - 60 * DAY + MINUTE);
    desk.save("afterword.tex", "Mine.");
    desk.timeline.close().unwrap();
    desk.at(now - 60 * DAY + 2 * MINUTE);
    let (from, to) = (desk.root.join("main.tex"), desk.root.join("paper.tex"));
    fs::rename(&from, &to).unwrap();
    desk.timeline.moved(&from, &to).unwrap();
    desk.at(now);
    desk.save("afterword.tex", "Now.");
    desk.timeline.close().unwrap();
    desk.timeline.history.thin().unwrap();
    let versions = desk.versions();
    assert_eq!(versions.len(), 3);
    assert_eq!(versions[1].runs, ["run-1"]);
    let changes: Vec<_> = versions[1].changes.iter().map(|change| (&*change.path, &change.by[..])).collect();
    let both = [Author::You, Author::Lemma];
    assert_eq!(changes, [("afterword.tex", &both[..1]), ("paper.tex", &both[..])]);
}

/// Text that does not get smaller.
fn noise(seed: u32, length: usize) -> String {
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    let next = |_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        char::from(b' ' + (state % 94) as u8)
    };
    (0..length).map(next).collect()
}

#[test]
fn the_oldest_go_when_there_is_no_room() {
    let desk = study_at(900 * DAY);
    let now = 1_000 * DAY;
    for index in 0..40u64 {
        desk.at(now - (40 - index) * 6 * MINUTE);
        desk.save("afterword.tex", &noise(index as u32, 100_000));
        desk.timeline.close().unwrap();
    }
    let all = desk.versions();
    desk.timeline.set_name(all[30].number, Some("Kept")).unwrap();
    let history = desk.timeline.history.clone();
    let before = history.usage().unwrap();
    assert!(before.on_disk > 3_000_000 && !before.is_over());
    history.set_ceiling(1_500_000);
    history.thin().unwrap();
    let after = history.usage().unwrap();
    assert!(!after.is_over() && after.on_disk > 1_300_000, "{after:?}");
    let left = desk.versions();
    assert!(left.iter().any(|version| version.number == all[30].number));
    assert_eq!(left[0].number, all[0].number);
    assert_eq!(left[1].number, all[1].number, "the newest go last");
    assert!(fs::metadata(desk.state.join("history.db")).unwrap().len() < 2_000_000, "the disk has its room back");

    // What must stay is more than there is room for.
    history.set_ceiling(100_000);
    history.thin().unwrap();
    assert!(history.usage().unwrap().is_over());
    assert_eq!(desk.versions().len(), 2);
}

#[test]
fn contents_that_are_shared_stay_as_long_as_one_version_has_them() {
    let desk = study_at(700 * DAY);
    let now = 1_000 * DAY;
    let text = "The same twice.";
    for (ago, text) in [(200, text), (199, "Other."), (100, text), (99, "Another."), (0, "Now.")] {
        desk.at(now - ago * DAY);
        desk.save("afterword.tex", text);
        desk.timeline.close().unwrap();
    }
    desk.at(now);
    desk.timeline.history.set_ceiling(1);
    desk.timeline.history.thin().unwrap();
    assert_eq!(raw(&desk.state, text), None);
    assert_eq!(raw(&desk.state, "Now.").unwrap(), b"Now.");
    assert!(raw(&desk.state, "Consider this interval.").is_some(), "two files of the newest version share it");
}

/// Makes every write of contents fail, as a full disk does.
fn break_storage(state: &Path) -> Connection {
    let db = Connection::open(state.join("history.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON contents BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;
         CREATE TRIGGER full_too BEFORE INSERT ON restores BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
    )
    .unwrap();
    db
}

#[test]
fn without_room_for_the_history_nothing_is_restored_and_a_gap_is_no_ones_work() {
    let desk = study();
    let first = desk.newest().number;
    desk.save("afterword.tex", "Kept.");
    let plan = desk.plan(first, file("afterword.tex"));
    let db = break_storage(&desk.state);
    let Outcome::Refused(why) = desk.timeline.restore(&plan, &[], write_file) else { panic!("there is no way back") };
    assert!(why.contains("could not be secured"), "{why}");
    assert_eq!(desk.read("afterword.tex"), "Kept.");

    let path = desk.root.join("afterword.tex");
    let (before, after) = (ContentHash::of(b"Kept."), ContentHash::of(b"In the gap."));
    let save = Save { path: path.clone(), before, after, by: vec![Author::You], run: None };
    desk.timeline.announce(&save).unwrap();
    files::save(&path, "In the gap.", false, before).unwrap();
    assert!(desk.timeline.confirm(&save, b"In the gap.").is_err());
    db.execute_batch("DROP TRIGGER full; DROP TRIGGER full_too;").unwrap();
    desk.save("afterword.tex", "After it.");
    desk.timeline.close().unwrap();
    assert!(desk.versions().iter().all(|version| version.authors().iter().all(|author| *author == Author::You)));
}

#[test]
fn missing_contents_are_an_error_and_no_empty_file() {
    let desk = study();
    let first = desk.newest().number;
    desk.save(CLOSED, "B.");
    let plan = desk.plan(first, file(CLOSED));
    let db = Connection::open(desk.state.join("history.db")).unwrap();
    db.execute("UPDATE contents SET packed = x'00' WHERE hash = ?1", [plan.steps[0].after.to_string()]).unwrap();
    let Outcome::Refused(why) = desk.timeline.restore(&plan, &[], write_file) else { panic!("it wrote something") };
    assert!(why.contains("missing or damaged"), "{why}");
    assert_eq!(desk.read(CLOSED), "B.");
}

#[test]
fn what_changed_since_the_newest_version_is_known() {
    let desk = study();
    assert_eq!(desk.timeline.today().unwrap().1, []);
    desk.save_by(CLOSED, "Consider the closed interval.", &[Author::Lemma, Author::You], None);
    let (tree, changes) = desk.timeline.today().unwrap();
    assert_eq!((tree.len(), changes.len()), (4, 1));
    assert_eq!((changes[0].path.as_str(), changes[0].by.as_slice()), (CLOSED, &[Author::You, Author::Lemma][..]));
    let before = desk.timeline.tree(desk.newest().number).unwrap();
    let (then, now) = (&before[&fold(CLOSED)], &tree[&fold(CLOSED)]);
    assert!(then.is_same_file(now) && then.hash != now.hash);
    assert!(!then.is_same_file(&tree[&fold("chapters/open/proof.tex")]));
    desk.timeline.close().unwrap();
    assert_eq!(desk.timeline.today().unwrap().1, []);
}

#[test]
fn two_projects_with_the_same_files_have_nothing_in_common() {
    let desk = study();
    let twin = desk.root.parent().unwrap().join("twin").join("Interval Study");
    fs::create_dir_all(twin.join("chapters/closed")).unwrap();
    fs::write(twin.join(CLOSED), "Consider this interval.").unwrap();
    let other = desk.timeline.history.timeline(&twin).unwrap();
    assert!(other.versions().unwrap().is_empty());
    other.observe(&[], || false).unwrap();
    desk.save(CLOSED, "Changed here.");
    desk.timeline.close().unwrap();
    assert_eq!((desk.versions().len(), other.versions().unwrap().len()), (2, 1));
    assert!(other.version(desk.newest().number).is_err());
    assert!(
        matches!(desk.timeline.history.timeline(&desk.root.join(".")).unwrap().number, n if n == desk.timeline.number)
    );
}

#[test]
fn a_figure_that_was_there_all_along_belongs_to_the_version_before() {
    let desk = known(&[("main.tex", "\\input{x}"), ("curve.dat", "1 2")]);
    assert_eq!(desk.versions()[0].omitted, []);
    // Only the build knows of it.
    desk.timeline.observe(&[desk.root.join("curve.dat")], || false).unwrap();
    assert_eq!(desk.versions().len(), 1);
    assert_eq!(desk.text(desk.newest().number, "curve.dat").unwrap(), "1 2");
    desk.write("curve.dat", "3 4 5");
    desk.look();
    assert_eq!(desk.versions().len(), 2, "and it is followed from then on");
}

/// Run with `--ignored --nocapture` for the numbers of the notes.
#[test]
#[ignore = "measures"]
fn measure_five_hundred_small_revisions() {
    let paragraph = "The closed interval is compact, so every continuous function on it has a maximum. ".repeat(12);
    let long: String = (0..320).map(|index| format!("{paragraph} See equation {index}.\n\n")).collect();
    let chapter = &long[..long.len() / 16];
    let many: Vec<(String, String)> =
        (0..40).map(|index| (format!("chapters/{index}.tex"), format!("{index}{chapter}"))).collect();
    for (name, files, changed) in [
        ("one long file", vec![("main.tex".to_owned(), long.clone())], "main.tex"),
        ("a chapter of forty", many, "chapters/7.tex"),
    ] {
        let desk = desk(&[]);
        files.iter().for_each(|(name, text)| desk.write(name, text));
        desk.look();
        let start = desk.timeline.history.usage().unwrap();
        let mut text = desk.read(changed);
        let (mut announced, mut confirmed) = (Vec::new(), Vec::new());
        for index in 0..500u64 {
            desk.at(1_000 * DAY + index * 5 * MINUTE);
            text.insert_str(text.len() / 2, &format!(" Remark {index}."));
            let path = desk.root.join(changed);
            let before = ContentHash::of(&fs::read(&path).unwrap());
            let save = Save { path, before, after: ContentHash::of(text.as_bytes()), by: vec![Author::You], run: None };
            let since = std::time::Instant::now();
            desk.timeline.announce(&save).unwrap();
            announced.push(since.elapsed());
            files::save(&save.path, &text, false, before).unwrap();
            let since = std::time::Instant::now();
            desk.timeline.confirm(&save, text.as_bytes()).unwrap();
            confirmed.push(since.elapsed());
        }
        desk.timeline.close().unwrap();
        let count = desk.versions().len();
        let usage = desk.timeline.history.usage().unwrap();
        announced.sort();
        confirmed.sort();
        println!(
            "{name}: {count} versions of {} bytes; at first {start:?}; now {usage:?}; announcing {:?} (worst {:?}), \
             confirming {:?} (worst {:?})",
            text.len(),
            announced[250],
            announced[499],
            confirmed[250],
            confirmed[499]
        );
        let since = std::time::Instant::now();
        desk.timeline.observe(&[], || false).unwrap();
        desk.timeline.observe(&[], || false).unwrap();
        println!("  going through it twice {:?}", since.elapsed());
        let since = std::time::Instant::now();
        let went = desk.timeline.history.thin().unwrap();
        println!("  thinned {went} in {:?}: {:?}", since.elapsed(), desk.timeline.history.usage().unwrap());
    }
}
