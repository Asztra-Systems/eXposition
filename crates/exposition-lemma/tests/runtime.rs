//! The real `lemma.exe` over the real pipe, with this test in the place of the
//! desktop. Holds make each moment certain; nothing here races a timer.
#![cfg(windows)]

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use exposition_workspace::fence;
use exposition_workspace::files::{self, ContentHash};
use exposition_workspace::history::{Author, Version};
use exposition_workspace::rehearsal::Hold;
use exposition_workspace::runs::{Cause, Check, Edit, End, Inspection, REQUEST, Run, Stage, Standing};
use exposition_workspace::state::{Lock, PaperId, State};
use exposition_workspace::tex::{CancelFlag, Effort, Engine, Job, Outcome, Toolchain};
use exposition_workspace::wire::{self, Applied, Ask, Receiver, Sender, ToDesktop, ToLemma};

// The runtime would write wherever it is told to.
const _: () = assert!(fence::IS_ON, "tests need exposition-workspace with its feature `disposable`");

const PAPER: &str = include_str!("../../../examples/first-manuscript/main.tex");
/// Keeps pdflatex busy for minutes.
const SLOW: &str = "\\newcount\\n \\loop\\advance\\n by 1 \\ifnum\\n<2000000000 \\repeat\n";

/// A paper, a state folder and the runtimes started for them.
struct Bench {
    state: Arc<State>,
    paper: PathBuf,
    id: PaperId,
    lemma: Option<Child>,
    /// Last, so that what is open in it is closed first.
    dir: tempfile::TempDir,
}

struct Window {
    from: Receiver,
    to: Sender,
}

fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Bench {
    fn new(paper: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        let path = dir.path().join("main.tex");
        fs::write(&path, paper).unwrap();
        let id = PaperId::of(&path);
        let mut bench = Self { dir, state, paper: path, id, lemma: None };
        bench.start();
        bench
    }

    fn start(&mut self) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lemma"));
        command.env("EXPOSITION_STATE", self.state.folder()).env("EXPOSITION_TRACE", "1");
        command.env("EXPOSITION_TEST_ROOT", self.dir.path()).current_dir(self.dir.path());
        self.lemma = Some(command.spawn().unwrap());
    }

    fn kill(&mut self) {
        let mut lemma = self.lemma.take().unwrap();
        lemma.kill().unwrap();
        lemma.wait().unwrap();
    }

    /// A connection that has no paper open, so Lemma edits the file itself.
    fn connect(&self) -> Window {
        let (from, to) = wait_for("the pipe", || wire::connect(&self.state).ok());
        Window { from, to }
    }

    fn open(&self) -> Window {
        let window = self.connect();
        window.to.send(&ToLemma::Attach { paper: self.paper.clone() }).unwrap();
        window
    }

    fn request(&self) -> Ask {
        let source = fs::read_to_string(&self.paper).unwrap();
        let at = source.find("Every continuous real-valued").unwrap();
        let run = Run::new(&self.paper, REQUEST.into(), None);
        Ask { run, document: "test".into(), revision: 0, source, passage: Some(at..at + 20) }
    }

    /// A question about a proof, which needs no passage of the paper.
    fn question(&self, prompt: &str) -> Ask {
        let mut ask = self.request();
        ask.run.prompt = prompt.into();
        ask.passage = None;
        ask
    }

    fn run(&self, id: &str) -> Run {
        self.state.run(id).unwrap().unwrap()
    }

    fn ended(&self, id: &str) -> Run {
        wait_for("the end of the run", || self.state.run(id).unwrap().filter(|run| run.end.is_some()))
    }

    fn text(&self) -> String {
        fs::read_to_string(&self.paper).unwrap()
    }

    fn hash(&self) -> ContentHash {
        files::load(&self.paper).unwrap().hash
    }

    /// What Lemma did of one kind, from its trace.
    fn trace(&self, what: &str) -> Vec<String> {
        let trace = fs::read_to_string(self.state.folder().join("trace.jsonl")).unwrap_or_default();
        let events = trace.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok());
        let wanted = events.filter(|event| event["what"] == what && event["program"] == "lemma");
        wanted.map(|event| event["about"].as_str().unwrap().to_owned()).collect()
    }

    fn hold(&self, hold: Hold) {
        hold.set(self.state.folder(), true);
    }

    fn held(&self, hold: Hold) {
        wait_for("the hold", || self.trace("held").iter().any(|at| at.starts_with(&format!("{hold:?}"))).then_some(()));
    }

    fn release(&self, hold: Hold) {
        hold.set(self.state.folder(), false);
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let trace = fs::read_to_string(self.state.folder().join("trace.jsonl")).unwrap_or_default();
            eprintln!("{trace}{:#?}", self.state.runs(&self.id));
        }
        if let Some(mut lemma) = self.lemma.take() {
            let _ = lemma.kill();
            let _ = lemma.wait();
        }
    }
}

impl Window {
    fn ask(&self, ask: &Ask) {
        self.to.send(&ToLemma::Ask(Box::new(ask.clone()))).unwrap();
    }

    fn next(&mut self) -> ToDesktop {
        self.from.receive().expect("Lemma is there")
    }

    fn until(&mut self, stage: Stage) -> Run {
        loop {
            if let ToDesktop::Run(run) = self.next()
                && (run.stage == stage || run.end.is_some())
            {
                return *run;
            }
        }
    }

    /// What this side is asked to look up, for which run.
    fn inspection(&mut self) -> (String, String) {
        loop {
            if let ToDesktop::Inspect { run, declaration } = self.next() {
                return (run, declaration);
            }
        }
    }
}

fn is_corrected(text: &str) -> bool {
    text.contains("nonempty compact\nmetric space attains") && !text.contains("accumulate at some")
}

fn paper() -> String {
    PAPER.replace("\r\n", "\n")
}

fn is_running(process: &str) -> bool {
    let list = Command::new("tasklist").args(["/nh", "/fi", &format!("pid eq {process}")]).output().unwrap();
    String::from_utf8_lossy(&list.stdout).contains(&format!(" {process} "))
}

#[test]
fn a_request_delivered_again_is_done_once() {
    let bench = Bench::new(&paper());
    bench.hold(Hold::Accepted);
    let first = bench.open();
    let ask = bench.request();
    first.ask(&ask);
    bench.held(Hold::Accepted);
    // No answer came, so it is sent again, also by a window that opened since.
    first.ask(&ask);
    drop(first);
    let mut second = bench.open();
    let ToDesktop::Attached { runs, .. } = second.next() else { panic!("the state comes first") };
    assert_eq!((runs.len(), runs[0].stage), (1, Stage::Accepted));
    second.ask(&ask);
    let ToDesktop::Run(run) = second.next() else { panic!("the run it is known as") };
    assert_eq!((&run.id, run.stage), (&ask.run.id, Stage::Accepted));
    drop(second);
    bench.release(Hold::Accepted);

    let run = bench.ended(&ask.run.id);
    assert_eq!((run.end, run.edit.unwrap().standing), (Some(End::Corrected), Standing::Written));
    assert!(is_corrected(&bench.text()));
    // Once more after it ended.
    let mut third = bench.open();
    third.next();
    third.ask(&ask);
    let ToDesktop::Run(run) = third.next() else { panic!("the finished run") };
    assert_eq!(run.end, Some(End::Corrected));
    assert_eq!((bench.trace("accepted").len(), bench.trace("repeated").len()), (1, 3));
    assert_eq!(bench.trace("write").len(), 1);
    assert_eq!(bench.state.runs(&bench.id).unwrap().len(), 1);
    if Toolchain::discover().is_some() {
        assert_eq!(run.check, Some(Check::Built));
        assert_eq!(bench.state.count_builds(&bench.id, bench.hash()).unwrap().0, 1);
    }
}

#[test]
fn a_paper_that_is_open_is_not_written_behind_the_window() {
    let bench = Bench::new(&paper());
    let open = Lock::try_take(&bench.state.paper_lock(&bench.id)).unwrap().unwrap();
    bench.hold(Hold::Edits);
    let window = bench.open();
    let ask = bench.request();
    window.ask(&ask);
    bench.held(Hold::Edits);
    // The connection drops; the window is still there.
    drop(window);
    bench.release(Hold::Edits);
    wait_for("the pause", || (bench.run(&ask.run.id).stage == Stage::Paused).then_some(()));
    assert_eq!((bench.text(), bench.trace("write").len()), (paper(), 0));
    // The researcher typed and saved, then the window ended.
    fs::write(&bench.paper, paper().replace("\\begin{theorem}", "Mine.\n\\begin{theorem}")).unwrap();
    drop(open);
    assert_eq!(bench.ended(&ask.run.id).end, Some(End::Corrected));
    assert!(is_corrected(&bench.text()) && bench.text().contains("Mine."));
}

#[test]
fn a_passage_that_changed_in_the_file_is_left_alone() {
    let bench = Bench::new(&paper());
    bench.hold(Hold::Edits);
    let window = bench.open();
    let ask = bench.request();
    window.ask(&ask);
    bench.held(Hold::Edits);
    let mine = paper().replace("These points accumulate", "Some of these points accumulate");
    fs::write(&bench.paper, &mine).unwrap();
    drop(window);
    bench.release(Hold::Edits);
    let run = bench.ended(&ask.run.id);
    assert_eq!((run.end, run.edit), (Some(End::Withheld("Proof".into())), None));
    assert_eq!(bench.text(), mine);
}

#[test]
fn a_write_that_was_never_confirmed_is_recognised_and_not_repeated() {
    let mut bench = Bench::new(&paper());
    bench.hold(Hold::Written);
    let window = bench.open();
    let ask = bench.request();
    window.ask(&ask);
    drop(window);
    bench.held(Hold::Written);
    assert!(is_corrected(&bench.text()), "the file is replaced");
    assert_eq!(bench.run(&ask.run.id).edit.unwrap().standing, Standing::Writing, "the record does not know");
    bench.kill();
    bench.release(Hold::Written);

    // What the desktop does when it opens the paper.
    let lock = Lock::try_take(&bench.state.paper_lock(&bench.id)).unwrap().unwrap();
    bench.state.settle_edits(&bench.id, &bench.paper).unwrap();
    drop(lock);
    assert_eq!(bench.run(&ask.run.id).edit.unwrap().standing, Standing::Written);

    bench.start();
    let mut window = bench.open();
    let ToDesktop::Attached { runs, .. } = window.next() else { panic!("the state comes first") };
    assert_eq!((runs[0].stage, &runs[0].end), (Stage::Prepared, &Some(End::Interrupted(Cause::LemmaEnded))));
    window.ask(&ask);
    let ToDesktop::Run(run) = window.next() else { panic!("the interrupted run") };
    assert_eq!(run.end, Some(End::Interrupted(Cause::LemmaEnded)));
    assert_eq!((bench.trace("write").len(), bench.trace("accepted").len()), (1, 1));
}

#[test]
fn what_lemma_writes_with_no_window_is_in_the_history_of_the_project() {
    let bench = Bench::new(&paper());
    // The window kept the project before, and was closed since.
    let project = bench.paper.parent().unwrap().to_path_buf();
    let timeline = bench.state.timeline(&project).unwrap();
    assert!(timeline.observe(&[], || false).unwrap());
    let mut ask = bench.request();
    ask.run.project = Some(project.clone());
    let window = bench.open();
    window.ask(&ask);
    drop(window);
    assert!(bench.ended(&ask.run.id).edit.is_some());
    timeline.close().unwrap();
    let versions = timeline.versions().unwrap();
    let [after, before] = &versions[..] else { panic!("{versions:#?}") };
    assert_eq!((after.authors(), &after.runs), (vec![Author::Lemma], &vec![ask.run.id.clone()]));
    let text = |version: &Version| {
        let tree = timeline.tree(version.number).unwrap();
        let main = tree.values().find(|kept| kept.path == "main.tex").unwrap();
        String::from_utf8(timeline.history.bytes(main).unwrap()).unwrap()
    };
    assert_eq!((text(before), text(after)), (paper(), bench.text()));
}

#[test]
fn a_stopped_run_does_nothing_more_and_the_next_request_is_taken() {
    let bench = Bench::new(&paper());
    bench.hold(Hold::Edits);
    let mut window = bench.open();
    let ask = bench.request();
    window.ask(&ask);
    bench.held(Hold::Edits);
    window.to.send(&ToLemma::Stop { run: ask.run.id.clone() }).unwrap();
    assert_eq!(bench.ended(&ask.run.id).end, Some(End::Stopped));
    bench.release(Hold::Edits);
    let next = bench.request();
    window.ask(&next);
    while window.until(Stage::Prepared).id != next.run.id {}
    assert_eq!(bench.text(), paper());
    assert!(bench.trace("write").is_empty() && bench.trace("compiler").is_empty());
}

#[test]
fn a_goal_is_looked_up_by_the_window_and_kept_with_the_answer() {
    let bench = Bench::new(&paper());
    let mut window = bench.open();
    let ask = bench.question("What is the goal in Demo.B?");
    window.ask(&ask);
    let (run, declaration) = window.inspection();
    assert_eq!((&run, declaration.as_str()), (&ask.run.id, "Demo.B"), "the name keeps its case");
    let found = Inspection {
        declaration,
        place: "Demo/Order.lean · line 12".into(),
        tactic: "exact Nat.add_comm n m".into(),
        goals: Some(vec!["m n : ℕ\n⊢ n + m = m + n".into()]),
    };
    window.to.send(&ToLemma::Inspected { run, result: Ok(found.clone()) }).unwrap();
    let run = bench.ended(&ask.run.id);
    assert!(matches!(&run.end, Some(End::Answered(text)) if text[0].contains("Demo.B")), "{run:?}");
    assert_eq!((run.inspection, run.plan, run.edit), (Some(found), None, None));
    assert_eq!((bench.text(), bench.trace("write").len()), (paper(), 0));

    let next = bench.question("what is the goal in c");
    window.ask(&next);
    let (run, _) = window.inspection();
    let reason = "There is no declaration named “c” in this project.";
    window.to.send(&ToLemma::Inspected { run, result: Err(reason.into()) }).unwrap();
    let run = bench.ended(&next.run.id);
    assert_eq!((run.end, run.inspection), (Some(End::Failed(reason.into())), None));
}

#[test]
fn a_lookup_ends_with_the_window_and_when_it_is_stopped() {
    let bench = Bench::new(&paper());
    let mut window = bench.open();
    let ask = bench.question("What is the goal in B?");
    window.ask(&ask);
    let (run, _) = window.inspection();
    window.to.send(&ToLemma::Stop { run }).unwrap();
    assert_eq!(bench.ended(&ask.run.id).end, Some(End::Stopped));

    let ask = bench.question("What is the goal in B?");
    window.ask(&ask);
    window.inspection();
    drop(window);
    let run = bench.ended(&ask.run.id);
    assert_eq!((run.end, run.inspection), (Some(End::Interrupted(Cause::WindowLeft)), None));
    // A window that opens later is not asked to look it up.
    let mut later = bench.open();
    let ToDesktop::Attached { runs, .. } = later.next() else { panic!("the state comes first") };
    assert_eq!(runs.last().unwrap().end, Some(End::Interrupted(Cause::WindowLeft)));
    let next = bench.request();
    later.ask(&next);
    assert_eq!(later.until(Stage::Prepared).id, next.run.id);
}

/// The desktop saves the edits and builds the paper while Lemma checks it.
#[test]
fn both_processes_want_the_same_build_and_one_makes_it() {
    let Some(toolchain) = Toolchain::discover() else { return };
    let bench = Bench::new(&paper());
    let _open = Lock::try_take(&bench.state.paper_lock(&bench.id)).unwrap().unwrap();
    let mut window = bench.open();
    let ask = bench.request();
    window.ask(&ask);
    let (run, plan) = loop {
        if let ToDesktop::Apply { run, plan } = window.next() {
            break (run, plan);
        }
    };
    assert_eq!(plan.document, "test");
    let file = files::load(&bench.paper).unwrap();
    let (text, set) = plan.proposal.apply_to(&file.text, &plan.proposal.find(&file.text).unwrap());
    let edit = Edit {
        run: run.clone(),
        standing: Standing::Writing,
        before: file.hash,
        after: ContentHash::of(text.as_bytes()),
        changes: set.changes().to_vec(),
    };
    let hash = bench.state.save_edit(&edit, || files::save(&bench.paper, &text, file.bom, file.hash)).unwrap();
    window.to.send(&ToLemma::Applied { run: run.clone(), result: Applied::Saved }).unwrap();
    let engine = Engine::new(toolchain, State::open(bench.state.folder()).unwrap(), &bench.paper);
    let job = Job {
        revision: 1,
        path: bench.paper.clone(),
        source: Arc::from(text),
        hash,
        effort: Effort::Known,
        texts: Vec::new(),
    };
    assert!(matches!(engine.run(&job, &CancelFlag::default()), Outcome::Built(_)));
    let run = bench.ended(&run);
    assert_eq!((run.end, run.check), (Some(End::Corrected), Some(Check::Built)));
    assert_eq!(bench.state.count_builds(&bench.id, hash).unwrap().0, 1);
    assert!(bench.trace("write").is_empty(), "the window wrote it");
}

#[test]
fn stopping_after_the_write_keeps_the_record_of_it() {
    if Toolchain::discover().is_none() {
        return;
    }
    let bench = Bench::new(&paper().replace("\\end{document}", &format!("{SLOW}\\end{{document}}")));
    let window = bench.connect();
    let ask = bench.request();
    window.ask(&ask);
    let compiler = wait_for("the compiler", || bench.trace("compiler").pop());
    window.to.send(&ToLemma::Stop { run: ask.run.id.clone() }).unwrap();
    let run = bench.ended(&ask.run.id);
    assert_eq!((run.stage, run.end, run.check), (Stage::Checking, Some(End::Stopped), None));
    assert_eq!(run.edit.unwrap().standing, Standing::Written);
    let process = compiler.split(' ').next().unwrap();
    wait_for("the end of the compiler", || (!is_running(process)).then_some(()));
}

#[test]
fn quitting_during_a_build_leaves_nothing_running() {
    if Toolchain::discover().is_none() {
        return;
    }
    let mut bench = Bench::new(&paper().replace("\\end{document}", &format!("{SLOW}\\end{{document}}")));
    let mut window = bench.connect();
    let ask = bench.request();
    window.ask(&ask);
    let compiler = wait_for("the compiler", || bench.trace("compiler").pop());
    let process = compiler.split(' ').next().unwrap();
    assert!(is_running(process));
    window.to.send(&ToLemma::Quit).unwrap();
    while window.from.receive::<ToDesktop>().is_some() {}
    let mut lemma = bench.lemma.take().unwrap();
    assert!(lemma.wait().unwrap().success());
    assert!(!is_running(process));
    let run = bench.run(&ask.run.id);
    assert_eq!((run.stage, run.end), (Stage::Checking, Some(End::Interrupted(Cause::Quit))));
    let left = bench.text();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(bench.text(), left);
    assert!(wire::connect(&bench.state).is_err(), "nothing started again");
}

/// A launch that forgets the folder must not end up in the researcher's own, and
/// a build for tests needs one that it must not leave.
#[test]
fn a_runtime_that_is_not_told_its_folders_does_not_start() {
    for (missing, code) in [("EXPOSITION_STATE", 1), ("EXPOSITION_TEST_ROOT", 2)] {
        let home = tempfile::tempdir().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_lemma"));
        for folder in ["EXPOSITION_STATE", "EXPOSITION_TEST_ROOT", "LOCALAPPDATA", "HOME"] {
            command.env(folder, home.path());
        }
        let mut lemma = command.env_remove(missing).current_dir(home.path()).spawn().unwrap();
        let made = || fs::read_dir(home.path()).unwrap().next().is_some();
        wait_for("its end, or a folder it made", || (lemma.try_wait().unwrap().is_some() || made()).then_some(()));
        let _ = lemma.kill();
        let status = lemma.wait().unwrap();
        assert!(!made(), "it started without {missing}");
        assert_eq!(status.code(), Some(code), "{missing}");
    }
}

/// However abruptly the runtime ends, its compiler ends with it.
#[test]
fn a_killed_runtime_takes_its_compiler_along() {
    if Toolchain::discover().is_none() {
        return;
    }
    let mut bench = Bench::new(&paper().replace("\\end{document}", &format!("{SLOW}\\end{{document}}")));
    let window = bench.connect();
    window.ask(&bench.request());
    let compiler = wait_for("the compiler", || bench.trace("compiler").pop());
    bench.kill();
    let process = compiler.split(' ').next().unwrap();
    wait_for("the end of the compiler", || (!is_running(process)).then_some(()));
}
