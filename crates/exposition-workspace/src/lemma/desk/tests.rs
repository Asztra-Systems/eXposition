use std::cell::RefCell;
use std::collections::BTreeMap;

use super::*;
use crate::lemma::receipts::Outcome;

/// A window in miniature: some files of a project are open in it.
struct Window {
    open: RefCell<BTreeMap<PathBuf, Document>>,
    active: RefCell<Option<PathBuf>>,
    main: PathBuf,
    unsure: RefCell<Vec<PathBuf>>,
}

struct Document {
    name: String,
    text: String,
    log: ChangeLog,
    opened: ContentHash,
}

impl Owner for Window {
    fn held(&self, path: &Path) -> Held {
        if self.unsure.borrow().iter().any(|one| one == path) {
            return Held::Unsure;
        }
        self.open.borrow().get(path).map_or(Held::Closed, |document| {
            Held::Live(Live {
                document: document.name.clone(),
                revision: document.log.revision(),
                text: Arc::from(document.text.as_str()),
                opened: document.opened,
                line_ending: if document.text.contains("\r\n") { "\r\n" } else { "\n" },
                is_writable: true,
            })
        })
    }

    fn with_log(&self, path: &Path, look: &mut dyn FnMut(&ChangeLog)) {
        if let Some(document) = self.open.borrow().get(path) {
            look(&document.log);
        }
    }

    fn active(&self) -> Option<PathBuf> {
        self.active.borrow().clone()
    }

    fn main(&self) -> Option<PathBuf> {
        Some(self.main.clone())
    }
}

struct Bench {
    desk: Desk,
    window: Window,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

const MAIN: &str = "\\documentclass{article}\n\\begin{document}\n\\input{chapters/one}\n\\end{document}\n";
const CHAPTER: &str = "\\begin{theorem}\nEvery ℚ-map 𝔭 is continuous.\n\\end{theorem}\nA closing e\u{301} line.\n";

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Study");
        fs::create_dir_all(root.join("chapters")).unwrap();
        fs::write(root.join("main.tex"), MAIN).unwrap();
        fs::write(root.join("chapters/one.tex"), CHAPTER).unwrap();
        let state = State::open(&dir.path().join("state")).unwrap();
        let desk = Desk::new(state, &root).unwrap();
        let window = Window {
            open: RefCell::default(),
            active: RefCell::default(),
            main: root.join("main.tex"),
            unsure: RefCell::default(),
        };
        Self { desk, window, root, _dir: dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn open(&self, name: &str) {
        let text = fs::read_to_string(self.path(name)).unwrap();
        let opened = ContentHash::of(text.as_bytes());
        let count = self.window.open.borrow().len();
        let document =
            Document { name: format!("{name}-{count}-{}", fresh("t")), text, log: ChangeLog::default(), opened };
        self.window.open.borrow_mut().insert(self.path(name), document);
    }

    fn close(&self, name: &str) {
        self.window.open.borrow_mut().remove(&self.path(name));
    }

    fn type_over(&self, name: &str, old: &str, new: &str) {
        let mut open = self.window.open.borrow_mut();
        let document = open.get_mut(&self.path(name)).unwrap();
        let at = document.text.find(old).unwrap();
        document.text.replace_range(at..at + old.len(), new);
        document.log.record(vec![Splice::new(at..at + old.len(), new.len())]);
    }

    /// Do what a window does with an edit.
    fn apply(&mut self, edit: &Edit, run: &str) {
        let mut open = self.window.open.borrow_mut();
        let document = open.get_mut(&edit.path).unwrap();
        for splice in edit.splices().into_iter().rev() {
            let part = edit.parts.iter().find(|part| part.range == splice.range).unwrap();
            document.text.replace_range(part.range.clone(), &part.new);
        }
        let revision = document.log.record(edit.splices());
        for part in &edit.parts {
            assert_eq!(&document.text[part.after.clone()], part.new);
        }
        self.desk.note_own(&document.name, revision, run);
    }

    fn document(&self, name: &str) -> String {
        self.desk.document(&self.path(name)).unwrap()
    }

    fn step(&mut self, tool: &str, arguments: Value) -> Step {
        let request = self.request(tool, arguments);
        self.desk.ask(&self.window, &request)
    }

    fn request(&self, tool: &str, arguments: Value) -> Request {
        let project = &self.desk.project;
        serde_json::from_value(json!({
            "event": "request", "run": "r1", "operation": "q1", "tool": tool, "project": project, "arguments": arguments,
        }))
        .unwrap()
    }

    fn answer(&mut self, tool: &str, arguments: Value) -> Answer {
        match self.step(tool, arguments) {
            Step::Answer(answer) => answer,
            step => panic!("{step:?}"),
        }
    }

    fn read(&mut self, name: &str) -> Value {
        let document = self.document(name);
        let answer = self.answer("read_document", json!({ "document": document, "start": 0 }));
        assert_eq!(answer.outcome, Outcome::Completed, "{answer:?}");
        answer.result.unwrap()
    }

    fn edit(&mut self, name: &str, revision: &Value, changes: &[(&str, &str)]) -> Step {
        let document = self.document(name);
        let changes: Vec<Value> = changes.iter().map(|(old, new)| json!({ "old": old, "new": new })).collect();
        self.step("edit_document", json!({ "document": document, "revision": revision, "changes": changes }))
    }

    fn changes(&mut self, name: &str, revision: &Value) -> Value {
        let document = self.document(name);
        self.answer("read_changes", json!({ "document": document, "revision": revision })).result.unwrap()
    }
}

fn refused(step: Step) -> Code {
    match step {
        Step::Answer(Answer { outcome: Outcome::Refused, code: Some(code), .. }) => code,
        step => panic!("{step:?}"),
    }
}

fn edit_of(step: Step) -> Edit {
    match step {
        Step::Edit(edit) => edit,
        step => panic!("{step:?}"),
    }
}

#[test]
fn what_is_not_saved_wins_over_the_disk() {
    let mut bench = Bench::new();
    let on_disk = bench.read("chapters/one.tex");
    assert_eq!(on_disk["text"], CHAPTER);
    bench.open("chapters/one.tex");
    bench.type_over("chapters/one.tex", "continuous", "compact");
    let live = bench.read("chapters/one.tex");
    assert!(live["text"].as_str().unwrap().contains("𝔭 is compact"));
    assert_ne!(live["revision"], on_disk["revision"]);
    // The text that was read from the disk is the one that was opened then.
    let changes = bench.changes("chapters/one.tex", &on_disk["revision"]);
    let at = CHAPTER.find("continuous").unwrap();
    assert_eq!(changes["changes"], json!([{ "start": at, "end": at + 10, "length": 7, "own": false }]));
}

#[test]
fn a_text_that_nobody_can_vouch_for_is_not_read_from_the_disk() {
    let mut bench = Bench::new();
    let document = bench.document("chapters/one.tex");
    let path = bench.path("chapters/one.tex");
    bench.window.unsure.borrow_mut().push(path.clone());
    let read = json!({ "document": document, "start": 0 });
    assert_eq!(refused(bench.step("read_document", read.clone())), Code::Unavailable);
    bench.window.unsure.borrow_mut().clear();
    // Another window has it open.
    let lock = Lock::try_take(&bench.desk.state.paper_lock(&PaperId::of(&path))).unwrap();
    assert!(lock.is_some());
    assert_eq!(refused(bench.step("read_document", read.clone())), Code::Unavailable);
    drop(lock);
    assert!(matches!(bench.step("read_document", read.clone()), Step::Answer(Answer { code: None, .. })));
    // A window that is gone has left something that was never saved.
    let kept = unsaved::Unsaved {
        path: path.display().to_string(),
        text: "newer".into(),
        bom: false,
        base: ContentHash::of(CHAPTER.as_bytes()),
        kept: 1,
        earlier: None,
    };
    unsaved::keep(&bench.desk.state, &PaperId::of(&path), Some(&kept)).unwrap();
    assert_eq!(refused(bench.step("read_document", read)), Code::Unavailable);
}

#[test]
fn pieces_end_at_characters_and_count_lines_from_one() {
    let mut bench = Bench::new();
    let document = bench.document("chapters/one.tex");
    let whole = CHAPTER.to_owned();
    let (mut start, mut text) = (0, String::new());
    while start < whole.len() {
        let mut request = bench.request("read_document", json!({ "document": document, "start": start }));
        request.most_bytes = Some(5);
        let Step::Answer(answer) = bench.desk.ask(&bench.window, &request) else { panic!() };
        let result = answer.result.unwrap();
        assert_eq!(result["line"], whole[..start].matches('\n').count() + 1);
        assert_eq!(result["total"], whole.len());
        text += result["text"].as_str().unwrap();
        let end = result["end"].as_u64().unwrap() as usize;
        assert!(end > start && end - start <= 5);
        start = end;
    }
    assert_eq!(text, whole);
    let inside = whole.find('ℚ').unwrap() + 1;
    for start in [inside, whole.len() + 1] {
        assert_eq!(
            refused(bench.step("read_document", json!({ "document": document, "start": start }))),
            Code::Invalid
        );
    }
    let control = "\u{1}".repeat(40_000);
    fs::write(bench.path("odd.txt"), &control).unwrap();
    let odd = bench.read("odd.txt");
    assert!(odd.to_string().len() < 128 * 1024 && odd["end"].as_u64().unwrap() < 32 * 1024);
}

#[test]
fn an_edit_follows_its_place_and_says_where_it_went() {
    let mut bench = Bench::new();
    bench.open("chapters/one.tex");
    let read = bench.read("chapters/one.tex");
    bench.type_over("chapters/one.tex", "\\begin{theorem}\n", "\\begin{theorem}\nLet ℚ be dense.\n");
    let changes = [("continuous", "uniformly continuous"), ("ℚ-map", "map")];
    let edit = edit_of(bench.edit("chapters/one.tex", &read["revision"], &changes));
    let result = edit.answer.result.clone().unwrap();
    bench.apply(&edit, "r1");
    let text = bench.window.open.borrow()[&edit.path].text.clone();
    for (place, (_, new)) in result["changes"].as_array().unwrap().iter().zip(changes) {
        let at = |name: &str| place[name].as_u64().unwrap() as usize;
        assert_eq!(&text[at("start")..at("end")], new);
    }
    assert!(text.contains("Let ℚ be dense.\nEvery map 𝔭 is uniformly continuous."));
    // That is the state it was named.
    assert_eq!(bench.read("chapters/one.tex")["revision"], result["revision"]);
    let since = bench.changes("chapters/one.tex", &read["revision"]);
    let own: Vec<bool> = since["changes"].as_array().unwrap().iter().map(|one| one["own"] == true).collect();
    assert_eq!(own, [false, true, true]);
}

#[test]
fn an_edit_is_refused_where_somebody_was_before_it() {
    let mut bench = Bench::new();
    bench.open("chapters/one.tex");
    let revision = bench.read("chapters/one.tex")["revision"].clone();
    let edit = |bench: &mut Bench, old: &str| refused(bench.edit("chapters/one.tex", &revision, &[(old, "x")]));
    assert_eq!(edit(&mut bench, "theorem"), Code::Ambiguous);
    assert_eq!(edit(&mut bench, "discontinuous"), Code::NoMatch);
    assert_eq!(edit(&mut bench, ""), Code::NoMatch);
    let overlapping = bench.edit("chapters/one.tex", &revision, &[("is continuous", "a"), ("continuous.", "b")]);
    assert_eq!(refused(overlapping), Code::Invalid);
    // Changed, and changed back: it reads the same and is not the same.
    bench.type_over("chapters/one.tex", "continuous", "open");
    bench.type_over("chapters/one.tex", "open", "continuous");
    let step = bench.edit("chapters/one.tex", &revision, &[("continuous", "compact")]);
    let Step::Answer(answer) = step else { panic!() };
    assert_eq!(answer.code, Some(Code::Conflict));
    let (at, result) = (CHAPTER.find("continuous").unwrap(), answer.result.unwrap());
    assert_eq!((result["start"].as_u64(), result["end"].as_u64()), (Some(at as u64), Some(at as u64 + 10)));
    // One part that does not fit holds the others back.
    let both = bench.edit("chapters/one.tex", &revision, &[("closing", "last"), ("continuous", "compact")]);
    assert_eq!(refused(both), Code::Conflict);
    // Read again, it works.
    let revision = bench.read("chapters/one.tex")["revision"].clone();
    edit_of(bench.edit("chapters/one.tex", &revision, &[("continuous", "compact")]));
}

#[test]
fn a_bibliography_gets_no_key_twice() {
    let mut bench = Bench::new();
    fs::write(bench.path("refs.bib"), "@book{one,\n  title = {One}\n}\n@book{two,\n  title = {Two}\n}\n").unwrap();
    bench.open("refs.bib");
    let revision = bench.read("refs.bib")["revision"].clone();
    let mut edit = |old: &str, new: &str| bench.edit("refs.bib", &revision, &[(old, new)]);
    let step = edit("@book{two,", "@misc{One,\n  title = {Another}\n}\n@book{two,");
    let Step::Answer(answer) = step else { panic!() };
    assert_eq!(answer.code, Some(Code::Conflict));
    // It says where the one is that has it.
    assert_eq!(answer.result.unwrap()["start"], 0);
    assert_eq!(refused(edit("@book{two,", "@book{one,")), Code::Conflict);
    edit_of(edit("{Two}", "{Two, as in {one}}"));
    edit_of(edit("@book{one,", "@book{uno,"));
    edit_of(edit("@book{two,", "@misc{three,\n  title = {Three}\n}\n@book{two,"));
}

#[test]
fn an_edit_of_a_closed_file_waits_until_it_is_open() {
    let mut bench = Bench::new();
    let revision = bench.read("chapters/one.tex")["revision"].clone();
    let step = bench.edit("chapters/one.tex", &revision, &[("continuous", "compact")]);
    assert_eq!(step, Step::Open(bench.path("chapters/one.tex")));
    bench.open("chapters/one.tex");
    edit_of(bench.edit("chapters/one.tex", &revision, &[("continuous", "compact")]));
    // Somebody else wrote it before it was opened.
    bench.close("chapters/one.tex");
    fs::write(bench.path("chapters/one.tex"), CHAPTER.replace("closing", "final")).unwrap();
    bench.open("chapters/one.tex");
    let step = bench.edit("chapters/one.tex", &revision, &[("continuous", "compact")]);
    assert_eq!(refused(step), Code::Conflict);
    assert_eq!(bench.changes("chapters/one.tex", &revision)["reset"], true);
}

#[test]
fn a_document_that_is_opened_again_has_new_revisions() {
    let mut bench = Bench::new();
    bench.open("chapters/one.tex");
    let first = bench.read("chapters/one.tex")["revision"].clone();
    bench.close("chapters/one.tex");
    bench.open("chapters/one.tex");
    let again = bench.read("chapters/one.tex")["revision"].clone();
    assert_ne!(first, again);
    assert_eq!(bench.changes("chapters/one.tex", &first)["reset"], true);
    // An undo leads to the same text and to another state.
    bench.type_over("chapters/one.tex", "continuous", "open");
    bench.type_over("chapters/one.tex", "open", "continuous");
    assert_ne!(bench.read("chapters/one.tex")["revision"], again);
    // After an earlier version came back, nothing of before counts.
    bench.desk.forget();
    let changes = bench.changes("chapters/one.tex", &again);
    assert_eq!((&changes["reset"], changes.get("changes")), (&json!(true), None));
    assert_eq!(refused(bench.edit("chapters/one.tex", &again, &[("continuous", "compact")])), Code::Outdated);
}

#[test]
fn line_ends_and_marks_stay_as_they_are_in_the_file() {
    let mut bench = Bench::new();
    let path = bench.path("windows.tex");
    fs::write(&path, b"\xEF\xBB\xBFOne.\r\nTwo.\r\n").unwrap();
    let read = bench.read("windows.tex");
    assert_eq!((&read["text"], &read["total"]), (&json!("One.\r\nTwo.\r\n"), &json!(12)));
    fs::write(&path, "One.\r\nTwo.\r\n").unwrap();
    bench.open("windows.tex");
    let revision = bench.read("windows.tex")["revision"].clone();
    let edit = edit_of(bench.edit("windows.tex", &revision, &[("Two.", "Two.\nThree.")]));
    assert_eq!(edit.parts[0].new, "Two.\r\nThree.");
    assert_eq!(edit.answer.result.unwrap()["changes"], json!([{ "start": 6, "end": 18 }]));
}

#[test]
fn a_selection_is_the_one_that_the_question_had() {
    let mut bench = Bench::new();
    bench.open("chapters/one.tex");
    let path = bench.path("chapters/one.tex");
    let at = CHAPTER.find("Every").unwrap();
    let end = CHAPTER.find(" is").unwrap();
    let selection = bench.desk.select(&bench.window, &path, at..end).unwrap();
    assert_eq!((selection.text.as_str(), selection.line), ("Every ℚ-map 𝔭", 2));
    let caret = bench.desk.select(&bench.window, &path, end..end).unwrap();
    assert_eq!((caret.text.as_str(), caret.start, caret.end), ("", end, end));
    // The caret goes elsewhere, and so does the text.
    bench.window.active.replace(Some(bench.path("main.tex")));
    bench.type_over("chapters/one.tex", "Every", "No");
    let mut request = bench.request("read_selection", json!({}));
    request.selection = Some(selection.name.clone());
    request.most_bytes = Some(8);
    let Step::Answer(answer) = bench.desk.ask(&bench.window, &request) else { panic!() };
    let result = answer.result.unwrap();
    assert_eq!((&result["text"], &result["start"], &result["end"]), (&json!("Every "), &json!(at), &json!(end)));
    assert_eq!(result["revision"], selection.revision);
    // In another window it is still that one. What it was read from is not.
    let mut other = Desk::new(bench.desk.state.clone(), &bench.root).unwrap();
    let Step::Answer(answer) = other.ask(&bench.window, &request) else { panic!() };
    assert_eq!(answer.result.unwrap()["text"], "Every ");
    request.selection = Some("s-other".into());
    assert_eq!(refused(bench.desk.ask(&bench.window, &request)), Code::NotFound);
}

#[test]
fn only_what_belongs_to_the_project_is_shown() {
    let mut bench = Bench::new();
    fs::write(bench.root.parent().unwrap().join("private.tex"), "MARKER").unwrap();
    fs::create_dir_all(bench.path(".hidden")).unwrap();
    for name in [".hidden/notes.tex", ".latexmkrc", "main.aux", "data.bin", "refs.bib", "Proof.lean", "lakefile.toml"] {
        fs::write(bench.path(name), "x").unwrap();
    }
    bench.window.active.replace(Some(bench.path("chapters/one.tex")));
    let request = bench.request("list_documents", json!({ "after": "" }));
    let entries = project::walk(&bench.root, 1000, || false);
    let result = bench.desk.listed(&bench.window, &request, entries).result.unwrap();
    let listed = result["documents"].as_array().unwrap();
    let names: Vec<&str> = listed.iter().map(|one| one["name"].as_str().unwrap()).collect();
    assert_eq!(names[..2], ["chapters/one.tex", "main.tex"]);
    assert!(names.contains(&"refs.bib") && names.contains(&"Proof.lean"));
    assert!(names.iter().all(|name| !name.contains("hidden") && !name.contains("aux") && !name.contains("bin")));
    assert_eq!((&listed[0]["active"], &listed[1]["main"]), (&json!(true), &json!(true)));
    for (name, kind) in [("Proof.lean", "lean"), ("lakefile.toml", "lean-setup")] {
        let listed = listed.iter().find(|one| one["name"] == name);
        assert!(listed.is_none_or(|one| one["kind"] == kind));
    }
    // A name of another project, and one that was never given out.
    let outside = bench.desk.state.document_name("p-other", "main.tex").unwrap();
    for name in [outside.as_str(), "main.tex", "../private.tex"] {
        assert_eq!(refused(bench.step("read_document", json!({ "document": name, "start": 0 }))), Code::NotFound);
    }
    let mut request = bench.request("list_documents", json!({}));
    request.project = "p-other".into();
    assert_eq!(refused(bench.desk.ask(&bench.window, &request)), Code::NotAllowed);
    assert_eq!(bench.desk.document(&bench.root.parent().unwrap().join("private.tex")), None);
}

#[test]
fn a_long_list_comes_in_pages() {
    let mut bench = Bench::new();
    for number in 0..450 {
        fs::write(bench.path(&format!("note {number}.md")), "x").unwrap();
    }
    let (mut names, mut after) = (Vec::new(), String::new());
    loop {
        let request = bench.request("list_documents", json!({ "after": after }));
        let entries = project::walk(&bench.root, 1000, || false);
        let result = bench.desk.listed(&bench.window, &request, entries).result.unwrap();
        let page = result["documents"].as_array().unwrap();
        assert!(page.len() <= 200);
        names.extend(page.iter().map(|one| one["name"].as_str().unwrap().to_owned()));
        match result.get("next") {
            Some(next) => after = next.as_str().unwrap().to_owned(),
            None => break,
        }
    }
    assert_eq!(names.len(), 452);
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 452);
}

#[test]
fn nothing_that_lean_reads_is_changed() {
    let mut bench = Bench::new();
    for name in ["Proof.lean", "lakefile.toml", "table.txt"] {
        fs::write(bench.path(name), "text").unwrap();
    }
    fs::write(bench.path("Proof.lean"), "-- text\ndef table := include_str \"data\" / \"Table.txt\"").unwrap();
    fs::write(bench.path("notes.txt"), "text").unwrap();
    for name in ["Proof.lean", "lakefile.toml", "table.txt"] {
        let read = bench.read(name);
        assert!(read["kind"].as_str().unwrap().starts_with("lean"), "{name}");
        bench.open(name);
        assert_eq!(refused(bench.edit(name, &read["revision"], &[("text", "other")])), Code::NotAllowed);
        let document = bench.document(name);
        let moved = json!({ "document": document, "revision": read["revision"], "name": "other.txt" });
        assert_eq!(refused(bench.step("move_document", moved.clone())), Code::NotAllowed);
        assert_eq!(refused(bench.step("delete_document", moved)), Code::NotAllowed);
    }
    // One that Lean has begun to read since is safe as well, also before it is saved.
    let notes = bench.read("notes.txt");
    assert_eq!(notes["kind"], "text");
    fs::write(bench.path("Later.lean"), "def notes := include_str \"notes.txt\"").unwrap();
    bench.open("notes.txt");
    assert_eq!(refused(bench.edit("notes.txt", &notes["revision"], &[("text", "other")])), Code::NotAllowed);
    for name in ["New.lean", "lakefile.lean", "lean-toolchain", "sub/table.txt"] {
        let new = json!({ "name": name, "kind": "lean", "text": "x" });
        assert_eq!(refused(bench.step("create_document", new)), Code::NotAllowed, "{name}");
    }
}

#[test]
fn new_names_stay_in_the_project_and_take_no_place() {
    let mut bench = Bench::new();
    let new = |bench: &mut Bench, name: &str| bench.step("create_document", json!({ "name": name, "text": "x" }));
    for name in [
        "../out.tex",
        "C:/out.tex",
        "/out.tex",
        "a\\..\\..\\out.tex",
        ".hidden.tex",
        ".git/x.tex",
        "con.tex",
        "stream.tex:x",
        "script.ps1",
        "main.aux",
        "",
    ] {
        assert_eq!(refused(new(&mut bench, name)), Code::NotAllowed, "{name}");
    }
    assert_eq!(refused(new(&mut bench, "main.tex")), Code::Conflict);
    let Step::Create { path, answer, .. } = new(&mut bench, "chapters/two.tex") else { panic!() };
    assert_eq!(path, bench.root.join("chapters/two.tex"));
    assert_eq!(answer.result.unwrap()["name"], "chapters/two.tex");

    let revision = bench.read("chapters/one.tex")["revision"].clone();
    let document = bench.document("chapters/one.tex");
    let to = |name: &str| json!({ "document": document, "revision": revision, "name": name });
    assert!(matches!(bench.step("move_document", to("parts/one.tex")), Step::Move { .. }));
    assert_eq!(refused(bench.step("move_document", to("main.tex"))), Code::Conflict);
    assert_eq!(refused(bench.step("move_document", to("one.typ"))), Code::NotAllowed);
    bench.open("chapters/one.tex");
    bench.type_over("chapters/one.tex", "Every", "No");
    assert_eq!(refused(bench.step("move_document", to("parts/one.tex"))), Code::Conflict);
    // The main document stays.
    let (main, revision) = (bench.document("main.tex"), bench.read("main.tex")["revision"].clone());
    let delete = json!({ "document": main, "revision": revision });
    assert_eq!(refused(bench.step("delete_document", delete)), Code::NotAllowed);
}

#[test]
fn a_figure_is_where_the_document_finds_it() {
    let mut bench = Bench::new();
    fs::write(bench.path("chapters/two.typ"), "= Two\n").unwrap();
    bench.open("chapters/one.tex");
    bench.open("chapters/two.typ");
    let mut place = |document: &str, name: &str, old: &str, new: &str| {
        let revision = bench.read(document)["revision"].clone();
        let arguments = json!({
            "document": bench.document(document), "revision": revision, "artifact": "art-1", "name": name,
            "changes": [{ "old": old, "new": new }],
        });
        let mut request = bench.request("insert_figure", arguments);
        request.figure =
            Some(Figure { item: "art-1".into(), sha256: String::new(), bytes: 1, name: "plot.png".into() });
        match bench.desk.ask(&bench.window, &request) {
            Step::Figure { picture, .. } => {
                picture.strip_prefix(&bench.root).unwrap().to_string_lossy().replace('\\', "/")
            }
            step => panic!("{step:?}"),
        }
    };
    let end = "\\end{theorem}";
    let tex = "\\end{theorem}\n\\includegraphics{plot.png}";
    assert_eq!(place("chapters/one.tex", "plot.png", end, tex), "plot.png");
    assert_eq!(place("chapters/two.typ", "plot.png", "= Two", "= Two\n#image(\"plot.png\")"), "chapters/plot.png");
    let below = place("chapters/two.typ", "art/plot.png", "= Two", "= Two\n#image(\"art/plot.png\")");
    assert_eq!(below, "chapters/art/plot.png");
    let from_root = place("chapters/two.typ", "art/plot.png", "= Two", "= Two\n#image(\"/art/plot.png\")");
    assert_eq!(from_root, "art/plot.png");
}

#[test]
fn a_result_that_is_too_long_is_shortened_and_says_so() {
    let messages: Vec<Value> = (0..100).map(|at| json!({ "message": "ℚ".repeat(4_000), "at": at })).collect();
    let whole = json!({ "goals": [{ "text": "⊢ p" }], "messages": messages });
    let short = shortened(whole, &["goals", "messages"]);
    let left = short["messages"].as_array().unwrap();
    assert!(short.to_string().len() <= LARGEST_RESULT && left.len() > 5, "{}", left.len());
    assert_eq!((&left[0]["at"], &short["more"]), (&json!(0), &json!(true)));
    assert_eq!(short["goals"].as_array().unwrap().len(), 1, "the shorter list stays whole");
    let small = json!({ "goals": [], "messages": [] });
    assert_eq!(shortened(small.clone(), &["goals", "messages"]), small);
}
