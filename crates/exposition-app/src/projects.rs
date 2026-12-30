//! The projects that were opened, and how each was left: its main document, the
//! sources in its tabs, and the folders that were open in the tree.
//!
//! They are kept in one small file of this user, never in the projects. Nothing
//! in it is needed to open one. The pages keep their place in `reading.json` and
//! the panes theirs in `preferences.json`.
//!
//! Where the tabs were, and which PDFs were among them, is in the same file but not
//! in the projects there. A version that knows nothing of it reads all else as it
//! always did, and leaves this alone when it writes.

use std::path::{Path, PathBuf};

use exposition_workspace::project::{self, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::kept::Kept;
use crate::reader::is_same;
use crate::source::Left;

/// The projects used longest ago are forgotten beyond this many.
const KEPT: usize = 100;

/// Where the file has the work areas, each with the folder of its project.
const WORK_AREAS: &str = "work_areas";

/// Everything but the folder is a path below it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub folder: PathBuf,
    pub main: Option<String>,
    pub tabs: Vec<Tab>,
    /// The source in front, if it is not the main document.
    pub front: Option<String>,
    pub open: Vec<String>,
    /// Kept beside the projects and not in them.
    #[serde(skip)]
    pub work_area: WorkArea,
}

/// The PDFs that were open, and where all of the tabs were.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WorkArea {
    /// Paths below the folder. A PDF from elsewhere has its whole path.
    pub pdfs: Vec<String>,
    /// What [`Dock::write`](xvc_core::Dock::write) makes of it. The names in it are the paths of the sources and
    /// the PDFs as they are kept beside it.
    pub layout: String,
}

impl WorkArea {
    /// What can be made out of it. If the layout makes no sense, the PDFs are still known.
    fn read(kept: &Value) -> Self {
        let pdfs = kept.get("pdfs").and_then(Value::as_array).into_iter().flatten();
        Self {
            pdfs: pdfs.filter_map(Value::as_str).map(String::from).collect(),
            layout: kept.get("layout").and_then(Value::as_str).unwrap_or_default().into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tab {
    pub path: String,
    pub left: Left,
}

impl Project {
    /// A path that was kept, if it still leads into the project.
    pub fn path(&self, below: &str) -> Option<PathBuf> {
        let path = self.folder.join(below);
        (!below.is_empty() && project::is_within(&self.folder, &path)).then_some(path)
    }

    /// The same for a file that may be elsewhere.
    pub fn path_anywhere(&self, name: &str) -> Option<PathBuf> {
        // It is shown as the system writes it.
        (!name.is_empty()).then(|| self.folder.join(name).components().collect())
    }
}

pub struct Projects {
    pub kept: Kept,
}

impl Projects {
    pub fn in_folder(folder: &Path) -> Self {
        Self { kept: Kept::new(folder.join("projects.json")) }
    }

    /// Everything in the file. `None` if there is one that cannot be read now.
    fn all(&self) -> Option<Map<String, Value>> {
        self.kept.read()
    }

    /// The latest last. One that cannot be read is left out.
    fn projects(all: &Map<String, Value>) -> Vec<Project> {
        let projects = all.get("projects").and_then(Value::as_array).cloned().unwrap_or_default();
        let read = projects.into_iter().filter_map(|one| serde_json::from_value::<Project>(one).ok());
        let work_area = |of: &Project| all.get(WORK_AREAS)?.get(of.folder.to_str()?).map(WorkArea::read);
        let whole = |one| Project { work_area: work_area(&one).unwrap_or_default(), ..one };
        read.filter(|one| one.folder.is_absolute()).map(whole).collect()
    }

    /// Another window may have written since, so the file is read again first.
    fn change(&self, change: impl FnOnce(&mut Vec<Project>)) {
        let Some(mut all) = self.all() else { return };
        let before = Self::projects(&all);
        let mut projects = before.clone();
        change(&mut projects);
        projects.drain(..projects.len().saturating_sub(KEPT));
        if projects == before {
            return;
        }
        let is_kept = |one: &&Project| one.work_area != WorkArea::default();
        let work_area = |of: &Project| Some((of.folder.to_str()?.into(), serde_json::to_value(&of.work_area).ok()?));
        let work_areas: Map<String, Value> = projects.iter().filter(is_kept).filter_map(work_area).collect();
        if let Ok(projects) = serde_json::to_value(projects) {
            all.insert("projects".into(), projects);
            all.insert(WORK_AREAS.into(), Value::Object(work_areas));
            self.kept.write(&all);
        }
    }

    /// The latest first.
    pub fn recent(&self) -> Vec<Project> {
        let mut projects = self.all().map(|all| Self::projects(&all)).unwrap_or_default();
        projects.reverse();
        projects
    }

    pub fn find(&self, folder: &Path) -> Option<Project> {
        self.recent().into_iter().find(|one| is_same(&one.folder, folder))
    }

    /// The nearest project around a file.
    pub fn around(&self, file: &Path) -> Option<Project> {
        let around = self.recent().into_iter().filter(|one| project::is_within(&one.folder, file));
        around.max_by_key(|one| one.folder.components().count())
    }

    /// A project was opened, so it is the latest.
    pub fn opened(&self, folder: &Path) {
        self.change(|projects| {
            let known = projects.iter().position(|one| is_same(&one.folder, folder));
            let known = known.map(|at| projects.remove(at));
            projects.push(known.unwrap_or_else(|| Project { folder: folder.to_path_buf(), ..Project::default() }));
        });
    }

    /// Keep how a project is. One that was forgotten meanwhile stays so.
    pub fn keep(&self, project: Project) {
        self.change(|projects| {
            if let Some(known) = projects.iter_mut().find(|one| is_same(&one.folder, &project.folder)) {
                *known = project;
            }
        });
    }

    /// Forget a project. Its files are left alone.
    pub fn forget(&self, folder: &Path) {
        self.change(|projects| projects.retain(|one| !is_same(&one.folder, folder)));
    }

    /// The folder of a project is somewhere else now.
    pub fn moved(&self, from: &Path, to: &Path) {
        self.change(|projects| {
            projects.retain(|one| !is_same(&one.folder, to));
            if let Some(known) = projects.iter_mut().find(|one| is_same(&one.folder, from)) {
                known.folder = to.to_path_buf();
            }
        });
    }

    /// Where the last new paper was put.
    pub fn place_for_papers(&self) -> Option<PathBuf> {
        let place = self.all()?.remove("papers_in")?;
        Some(PathBuf::from(place.as_str()?)).filter(|place| place.is_dir())
    }

    pub fn set_place_for_papers(&self, place: &Path) {
        let Some(mut all) = self.all() else { return };
        all.insert("papers_in".into(), Value::String(place.to_string_lossy().into_owned()));
        self.kept.write(&all);
    }

    /// What the last new paper was written in.
    pub fn language_for_papers(&self) -> Kind {
        let is_typst = self.all().is_some_and(|all| all.get("papers_as").is_some_and(|name| name == "typst"));
        if is_typst { Kind::Typst } else { Kind::Tex }
    }

    pub fn set_language_for_papers(&self, language: Kind) {
        let Some(mut all) = self.all() else { return };
        let name = if language == Kind::Typst { "typst" } else { "latex" };
        all.insert("papers_as".into(), Value::String(name.into()));
        self.kept.write(&all);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn the_latest_project_comes_first_and_keeps_how_it_was() {
        let state = tempfile::tempdir().unwrap();
        let folder = |name: &str| state.path().join("papers").join(name);
        let projects = Projects::in_folder(state.path());
        assert!(projects.recent().is_empty());
        for name in ["one", "two", "three"] {
            projects.opened(&folder(name));
        }
        let left = Left { caret: 12, top: 3, above: 4.5 };
        let tabs = vec![Tab { path: "a/proof.tex".into(), left }, Tab { path: "../else.tex".into(), left }];
        let one = Project {
            folder: folder("one"),
            main: Some("main.tex".into()),
            tabs,
            front: Some("a/proof.tex".into()),
            ..Project::default()
        };
        projects.keep(one.clone());
        // Another window.
        Projects::in_folder(state.path()).opened(&folder("ONE"));
        let recent = projects.recent();
        assert_eq!(recent.len(), if cfg!(windows) { 3 } else { 4 });
        #[cfg(windows)]
        assert_eq!(recent[0], one);
        assert_eq!(one.path("a/proof.tex"), Some(folder("one").join("a/proof.tex")));
        assert_eq!(one.path("../else.tex"), None);
        assert_eq!(projects.around(&folder("two").join("b/c.tex")).map(|p| p.folder), Some(folder("two")));
        assert_eq!(projects.around(&folder("two2").join("c.tex")), None);

        projects.forget(&folder("two"));
        projects.keep(Project { folder: folder("two"), main: Some("x.tex".into()), ..Project::default() });
        assert_eq!(projects.find(&folder("two")), None, "what was forgotten does not come back by itself");
        projects.moved(&folder("three"), &folder("elsewhere"));
        assert!(projects.find(&folder("three")).is_none() && projects.find(&folder("elsewhere")).is_some());
    }

    #[test]
    fn a_work_area_goes_where_its_project_goes() {
        let state = tempfile::tempdir().unwrap();
        let folder = |name: &str| state.path().join("papers").join(name);
        let projects = Projects::in_folder(state.path());
        let elsewhere = state.path().join("nash.pdf");
        for name in ["one", "two"] {
            projects.opened(&folder(name));
            let pdfs = vec!["b/tao.pdf".into(), project::relative(&folder(name), &elsewhere)];
            let work_area = WorkArea { pdfs, layout: format!("tabs 1 0 used\n{name}.tex\n") };
            projects.keep(Project { folder: folder(name), work_area, ..Project::default() });
        }
        projects.moved(&folder("one"), &folder("three"));
        projects.forget(&folder("two"));
        projects.opened(&folder("two"));
        let three = projects.find(&folder("three")).unwrap();
        assert_eq!(three.work_area.layout, "tabs 1 0 used\none.tex\n");
        let pdfs: Vec<_> = three.work_area.pdfs.iter().map(|name| three.path_anywhere(name).unwrap()).collect();
        assert_eq!(pdfs, [folder("three").join("b").join("tao.pdf"), elsewhere]);
        assert_eq!(projects.find(&folder("two")).unwrap().work_area, WorkArea::default(), "it was forgotten");
    }

    #[test]
    fn a_damaged_record_costs_only_what_is_damaged() {
        let state = tempfile::tempdir().unwrap();
        let (file, projects) = (state.path().join("projects.json"), Projects::in_folder(state.path()));
        let folder = if cfg!(windows) { "C:/a" } else { "/a" };
        let some = format!(r#"{{"projects": [3, {{"folder": "{folder}", "tabs": [], "later": 1}}, {{}}], "more": 1}}"#);
        fs::write(&file, some).unwrap();
        assert_eq!(projects.recent().len(), 1);
        projects.opened(state.path());
        assert!(fs::read_to_string(&file).unwrap().contains("more"));
        for damaged in ["", "[]", "{\"projects\": {}}", "\0\0"] {
            fs::write(&file, damaged).unwrap();
            assert!(projects.recent().is_empty());
        }
        projects.opened(state.path());
        assert_eq!(projects.recent().len(), 1, "a damaged file is started over");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        projects.opened(state.path());
        assert!(projects.recent().is_empty());
    }
}
