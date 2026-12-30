//! A project that is opened again: what is open then and where, and what else has to be said of it in the folder that
//! versions of this program share.

use exposition_workspace::state::{Lock, PaperId};
use floem::kurbo::Point;
use serde_json::Value;
use xvc_core::Side;

use super::citing::old;
use super::projects::{Desk, desk};
use super::side_by_side::beside;
use super::strip::CHAPTER;
use super::*;

/// How the version before tabs could stand beside each other reads the projects and writes them, word for word. Who has
/// both opens the same folder with them in turn.
mod before {
    use serde::{Deserialize, Serialize};
    use serde_json::{Map, Value};

    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    pub struct Project {
        pub folder: PathBuf,
        pub main: Option<String>,
        pub tabs: Vec<Tab>,
        pub front: Option<String>,
        pub open: Vec<String>,
    }

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    pub struct Tab {
        pub path: String,
        pub left: Left,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    pub struct Left {
        pub caret: usize,
        pub top: usize,
        pub above: f64,
    }

    fn all(state: &Path) -> Map<String, Value> {
        fs::read(state.join("projects.json")).map_or_else(|_| Map::new(), |all| serde_json::from_slice(&all).unwrap())
    }

    fn projects(all: &Map<String, Value>) -> Vec<Project> {
        let projects = all.get("projects").and_then(Value::as_array).cloned().unwrap_or_default();
        let read = projects.into_iter().filter_map(|one| serde_json::from_value::<Project>(one).ok());
        read.filter(|one| one.folder.is_absolute()).collect()
    }

    pub fn find(state: &Path, folder: &Path) -> Option<Project> {
        projects(&all(state)).into_iter().find(|one| is_same(&one.folder, folder))
    }

    /// It opened a project, and kept how it was then.
    pub fn keep(state: &Path, project: Project) {
        let mut all = all(state);
        let mut projects = projects(&all);
        projects.retain(|one| !is_same(&one.folder, &project.folder));
        projects.push(project);
        all.insert("projects".into(), serde_json::to_value(projects).unwrap());
        fs::write(state.join("projects.json"), serde_json::to_vec_pretty(&all).unwrap()).unwrap();
    }

    impl Project {
        pub fn path(&self, below: &str) -> Option<PathBuf> {
            let path = self.folder.join(below);
            (!below.is_empty() && project::is_within(&self.folder, &path)).then_some(path)
        }

        /// The sources that it opens, with the caret in each.
        pub fn opens(&self) -> Vec<(&str, usize)> {
            let is_opened = |path: PathBuf| path.is_file() && Kind::of(&path).is_source();
            let tabs = self.tabs.iter().filter(|tab| self.path(&tab.path).is_some_and(is_opened));
            tabs.map(|tab| (tab.path.as_str(), tab.left.caret)).collect()
        }
    }
}

impl Desk {
    /// Start the program again and open the book.
    fn come_back(self) -> Self {
        self.come_back_after(|_| ())
    }

    /// The same, with something done to the folder of the state before.
    fn come_back_after(self, meanwhile: impl FnOnce(&Path)) -> Self {
        let mut desk = self.again_after(meanwhile);
        desk.open(&desk.at("Book"));
        desk
    }

    fn is_read(&self, paper: &str) -> bool {
        self.reader(paper).shown.with_untracked(Option::is_some)
    }

    /// The caret in the source of a file.
    fn caret_in(&self, path: &str) -> usize {
        self.test.shell.sources.find(&self.at(path)).unwrap().left().caret
    }

    /// Nothing is said that somebody would have to read.
    fn is_silent(&self) -> bool {
        let shell = &self.test.shell;
        shell.trouble.get_untracked().is_none() && shell.note.get_untracked().is_none()
    }
}

/// Change the file of the projects by hand.
fn rewrite(state: &Path, change: impl FnOnce(&mut Value)) {
    let file = state.join("projects.json");
    let mut all = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    change(&mut all);
    fs::write(file, serde_json::to_vec(&all).unwrap()).unwrap();
}

/// What the layout of the only project is in the file.
fn layout(all: &mut Value) -> &mut Value {
    all["work_areas"].as_object_mut().unwrap().values_mut().next().unwrap().get_mut("layout").unwrap()
}

/// A text, two papers and a Lean file beside each other. One of the papers is not from the project.
fn arranged() -> Desk {
    let mut desk = beside();
    desk.make(&[("Shelf/none.txt", "")]);
    fs::write(desk.at("Shelf/tao.pdf"), old()).unwrap();
    desk.press_in("proof.tex");
    desk.open(&desk.at("Shelf/tao.pdf"));
    desk.split("One.lean", "proof.tex", Side::Below);
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "[One.lean]", "nash.pdf [tao.pdf]"]);
    desk
}

#[test]
fn documents_beside_each_other_come_back_as_they_were() {
    let mut desk = arranged();
    // One of them gets more room.
    let (left, right) = (desk.pane("proof.tex"), desk.pane("tao.pdf"));
    let (from, to) = ((left.x1 + right.x0) / 2.0, (left.x1 + right.x0) / 2.0 + 120.0);
    desk.test.window.pointer_down(from, 300.0);
    desk.test.window.pointer_move(to, 300.0);
    desk.drop(Point::new(to, 300.0));
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("Mine.");
    desk.test.press(NamedKey::ArrowLeft);
    desk.press_in("tao.pdf");
    desk.until("the paper is read", |desk| desk.is_read("tao.pdf"));
    desk.reader("tao.pdf").go_to_page(2);
    desk.test.settle();
    let place = desk.reader("tao.pdf").whereabouts().unwrap();
    assert!(place.1.spot.page > 0);
    let (text, paper) = (desk.pane("proof.tex"), desk.pane("tao.pdf"));
    assert!(text.width() > left.width() + 100.0);

    // More than once: nothing gets lost on the way.
    for _ in 0..2 {
        desk = desk.come_back();
        assert_eq!(desk.groups(), ["main.tex [proof.tex]", "nash.pdf [tao.pdf]"]);
        assert_eq!((desk.used().as_str(), desk.drawn()), ("tao.pdf", vec!["tao.pdf".into()]));
        assert!((desk.pane("tao.pdf").x0 - paper.x0).abs() <= 1.0, "{} {}", desk.pane("tao.pdf"), paper);
        // Lean is not started for a file that nobody asked for, and its place goes to the others.
        assert!(desk.test.shell.lean.files.with_untracked(Vec::is_empty));
        assert!(desk.pane("proof.tex").height() > text.height() + 100.0);
        assert!(desk.is_silent());
        // The text is still the last one, although a paper is worked with.
        let kept = desk.test.shell.projects.find(&desk.at("Book")).unwrap();
        assert_eq!(kept.front.as_deref(), Some("open/proof.tex"));
        desk.until("the paper is read", |desk| desk.is_read("tao.pdf"));
        desk.test.settle();
        assert!(desk.reader("tao.pdf").whereabouts().unwrap() == place);
    }
    // Only what is seen is read.
    assert!(!desk.is_read("nash.pdf"));
    desk.test.shell.look_again();
    desk.test.settle();
    assert!(!desk.is_read("nash.pdf"), "coming back to the window is no reason either");
    desk.click(desk.tab("nash.pdf"));
    desk.until("the other one is read too", |desk| desk.is_read("nash.pdf"));
    // One goes on where one was.
    assert_eq!(desk.caret_in(CHAPTER), 4);
    desk.click(desk.tab("proof.tex"));
    desk.test.type_in(" and yours");
    assert_eq!(desk.text_of(CHAPTER), "Mine and yours.");
}

#[test]
fn the_paper_that_was_read_is_drawn_again_and_not_two_others() {
    let mut desk = desk();
    let book = desk.book("Book");
    desk.open(&book);
    for name in ["a.pdf", "b.pdf", "c.pdf"] {
        fs::write(book.join(name), old()).unwrap();
        desk.open(&book.join(name));
    }
    desk.test.control("m");
    desk.split("b.pdf", "c.pdf", Side::Right);
    desk.split("c.pdf", "b.pdf", Side::Below);
    assert_eq!(
        (desk.groups(), desk.used()),
        (["main.tex [a.pdf]", "[b.pdf]", "[c.pdf]"].map(String::from).to_vec(), "c.pdf".into())
    );
    let desk = desk.come_back();
    assert_eq!(desk.used(), "c.pdf");
    assert!(desk.drawn().contains(&"c.pdf".into()) && desk.drawn().len() == 2, "{:?}", desk.drawn());
}

#[test]
fn another_main_document_comes_first_where_the_others_are() {
    let desk = arranged();
    desk.make(&[("Book/talk.tex", PAPER)]);
    let mut desk = desk.again();
    desk.open(&desk.at("Book/talk.tex"));
    assert_eq!(desk.test.session().paper.path(), desk.at("Book/talk.tex"));
    assert_eq!(desk.groups(), ["[talk.tex] main.tex proof.tex", "nash.pdf [tao.pdf]"]);
}

#[test]
fn what_is_gone_is_left_out_and_nobody_waits_for_it() {
    let mut desk = arranged();
    desk.open(&desk.at("Book/notes.md"));
    desk.split("notes.md", "tao.pdf", Side::Below);
    desk.press_in("tao.pdf");
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "[One.lean]", "nash.pdf [tao.pdf]", "[notes.md]"]);
    // A drive that is not there, or else a folder.
    let absent = |letter: &char| cfg!(windows) && !Path::new(&format!("{letter}:/")).exists();
    let drive = ('d'..='z').rev().find(absent).map_or("/nowhere".into(), |letter| format!("{letter}:"));
    let shelf = desk.at("Shelf").to_string_lossy().replace('\\', "/");
    let book = desk.at("Book");
    let mut desk = desk.again_after(|state| {
        let file = state.join("projects.json");
        let kept = fs::read_to_string(&file).unwrap();
        assert_eq!(kept.matches(&shelf).count(), 2, "{kept}");
        fs::write(file, kept.replace(&shelf, &drive)).unwrap();
        fs::remove_file(book.join("nash.pdf")).unwrap();
        fs::remove_file(book.join("notes.md")).unwrap();
    });
    desk.test.shell.open(&desk.at("Book"));
    // The window goes on before anybody knows what there is.
    assert_eq!(desk.groups(), ["main.tex [proof.tex]", "nash.pdf [tao.pdf]"]);
    desk.until("the papers are missed", |desk| desk.test.shell.references.with_untracked(Vec::is_empty));
    desk.test.settle();
    assert_eq!((desk.groups(), desk.used()), (vec!["main.tex [proof.tex]".into()], "proof.tex".into()));
    assert!(desk.is_silent());
    desk.test.type_in("On.");
    assert_eq!(desk.text_of(CHAPTER), "An open proof.\nOn.");
}

#[test]
fn a_file_that_another_window_has_is_not_forgotten() {
    let mut desk = beside();
    desk.press_in("proof.tex");
    desk.test.control("a");
    desk.test.type_in("Mine.");
    desk.until("it is saved", |desk| desk.read(CHAPTER).as_deref() == Some("Mine."));
    let path = desk.at(CHAPTER);
    let mut desk = desk.again();
    let taken = |desk: &Desk| Lock::try_take(&desk.test.shell.state.paper_lock(&PaperId::of(&path))).unwrap().unwrap();
    let kept = |desk: &Desk| {
        let project = desk.test.shell.projects.find(&desk.at("Book")).unwrap();
        project.tabs.iter().find(|tab| tab.path == "open/proof.tex").map(|tab| tab.left)
    };
    let left = kept(&desk);
    assert_eq!(left.map(|left| left.caret), Some(5));
    let held = taken(&desk);
    desk.open(&desk.at("Book"));
    assert_eq!((desk.groups(), desk.is_silent()), (["[main.tex]", "[nash.pdf]"].map(String::from).to_vec(), true));
    // It stays in the record whatever else is done.
    desk.open(&desk.at("Book/notes.md"));
    desk.split("notes.md", "nash.pdf", Side::Below);
    for _ in 0..10 {
        desk.test.settle();
    }
    assert_eq!(kept(&desk), left);
    drop(held);
    let mut desk = desk.come_back();
    assert_eq!(desk.tabs(), ["main.tex", "notes.md", "open/proof.tex"]);
    assert_eq!((desk.groups()[0].as_str(), desk.caret_in(CHAPTER)), ("[main.tex]", 5));
    // Once it was open, it can be closed like any other.
    desk = desk.again();
    let held = taken(&desk);
    desk.open(&desk.at("Book"));
    drop(held);
    desk.open(&path);
    desk.test.shell.close_document(&desk.test.shell.document_at(&path).unwrap());
    desk.test.settle();
    let desk = desk.come_back();
    assert_eq!(desk.tabs(), ["main.tex", "notes.md"]);
}

#[test]
fn a_damaged_arrangement_costs_nothing_else() {
    let mut desk = arranged();
    desk.press_in("proof.tex");
    desk.test.press(NamedKey::ArrowUp);
    desk.test.press(NamedKey::ArrowRight);
    let all = ["main.tex", "[proof.tex]", "nash.pdf", "tao.pdf"];
    let half = |whole: &str| whole[..whole.len() / 2].to_owned();
    let damages: [&dyn Fn(&mut Value); 5] = [
        &|layout| *layout = half(layout.as_str().unwrap()).into(),
        &|layout| *layout = 3.into(),
        &|layout| *layout = "tabs 99999999999 0 used\nmain.tex\n".into(),
        &|layout| *layout = "row 0.5\ntabs 1 0 used\nno.tex\ntabs 1 0\n../no.pdf\n".into(),
        &|layout| *layout = Value::Null,
    ];
    for damage in damages {
        desk = desk.come_back_after(|state| {
            rewrite(state, |all| {
                damage(layout(all));
                all["later"] = "kept".into();
            });
        });
        assert_eq!(desk.groups(), [all.join(" ")]);
        assert_eq!((desk.caret_in(CHAPTER), desk.is_silent()), (1, true));
        desk.split("tao.pdf", "proof.tex", Side::Right);
        desk.click(desk.tab("proof.tex"));
    }
    // Even without any of it there are the sources, and what else is in the file stays.
    for damaged in [Value::Null, 3.into(), serde_json::json!([{ "layout": "" }]), serde_json::json!({ "x": [] })] {
        desk = desk.come_back_after(|state| rewrite(state, |all| all["work_areas"] = damaged));
        assert_eq!((desk.groups(), desk.is_silent()), (vec!["main.tex [proof.tex]".into()], true));
    }
    let kept = desk.test.folder.path().join("state/projects.json");
    let kept: Value = serde_json::from_slice(&fs::read(kept).unwrap()).unwrap();
    assert_eq!(kept["later"], "kept");
}

#[test]
fn the_version_before_finds_all_that_it_knows_and_leaves_the_rest() {
    let mut desk = arranged();
    let book = desk.at("Book");
    desk.press_in("proof.tex");
    desk.test.press(NamedKey::ArrowUp);
    desk.test.press(NamedKey::ArrowRight);
    desk.test.press(NamedKey::ArrowRight);
    desk.press_in("tao.pdf");
    let desk = desk.again_after(|state| {
        let known = before::find(state, &book).unwrap();
        assert_eq!(known.opens(), [("main.tex", 0), ("open/proof.tex", 2)]);
        assert_eq!(known.tabs.len(), 2, "nothing is there that it would have to pass over");
        assert_eq!((known.main.as_deref(), known.front.as_deref()), (Some("main.tex"), Some("open/proof.tex")));
        assert!(known.open.contains(&"open".into()));
        // It opens the project, and another file in it, and says so in its own words.
        let notes = before::Tab { path: "notes.md".into(), left: before::Left { caret: 3, ..before::Left::default() } };
        let mut after = known.clone();
        after.tabs.push(notes);
        after.front = Some("notes.md".into());
        before::keep(state, after);
    });
    let mut desk = desk;
    desk.open(&book);
    // That one goes to the texts, and all else is where it was.
    assert_eq!(desk.groups(), ["main.tex [proof.tex] notes.md", "nash.pdf [tao.pdf]"]);
    assert_eq!((desk.caret_in(CHAPTER), desk.caret_in("Book/notes.md")), (2, 3));
    // Closed there, it is not opened here.
    desk.press_in("proof.tex");
    let desk = desk.come_back_after(|state| {
        let mut known = before::find(state, &book).unwrap();
        known.tabs.retain(|tab| tab.path != "open/proof.tex");
        known.front = Some("notes.md".into());
        before::keep(state, known);
    });
    assert_eq!(
        (desk.groups(), desk.used()),
        (["main.tex [notes.md]", "nash.pdf [tao.pdf]"].map(String::from).to_vec(), "notes.md".into())
    );
    // What it wrote where there was nothing yet.
    desk.book("Other");
    let other = desk.at("Other");
    let mut desk = desk.again_after(|state| {
        let tab = |path: &str, caret| before::Tab {
            path: path.into(),
            left: before::Left { caret, ..before::Left::default() },
        };
        before::keep(
            state,
            before::Project {
                folder: other.clone(),
                main: Some("main.tex".into()),
                tabs: vec![tab("main.tex", 7), tab("closed/proof.tex", 2), tab("notes.md", 0)],
                front: Some("closed/proof.tex".into()),
                open: vec!["closed".into()],
            },
        );
    });
    desk.open(&other);
    assert_eq!(desk.groups(), ["main.tex [proof.tex] notes.md"]);
    assert_eq!((desk.caret_in("Other/main.tex"), desk.caret_in("Other/closed/proof.tex")), (7, 2));
    assert!(desk.test.shell.tree.open.with_untracked(|open| open.contains(&other.join("closed"))));
    // And the book is as it was left.
    desk.open(&book);
    assert_eq!(desk.groups(), ["main.tex [notes.md]", "nash.pdf [tao.pdf]"]);
}
