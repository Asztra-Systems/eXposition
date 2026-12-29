//! Which Lean declaration a statement of a paper corresponds to, as the author said.
//!
//! That is a judgement about two texts, so both are kept as they were when it was
//! made. A label and a name lead to what is there now, and that is compared. No number,
//! page or line is ever used to find anything, and what is found somewhere else or
//! under another name is never taken instead by itself.
//!
//! This is in a file of its own. Nothing of it is in a paper, in a PDF or in anything
//! that is handed on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::files;
use crate::lean::code::{self, Declared, Masked};
use crate::markup;
use crate::project::Kind;
use crate::research::library::{LibraryError, Scope};

pub type Result<T> = std::result::Result<T, LibraryError>;

// The paper

/// A statement under its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stated {
    pub file: PathBuf,
    /// Its key.
    pub label: std::ops::Range<usize>,
    /// All of it, as it is written.
    pub text: String,
}

/// How a label is found in a paper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Under {
    One(Stated),
    /// The label belongs to a heading, or to nothing.
    NoStatement,
    Nothing,
    /// The label is given this many times.
    Several(usize),
    /// One of the sources cannot be read, so nothing is certain.
    Unread(PathBuf),
}

/// Find what a label stands for in the sources of a paper, as they are now. A source
/// without a text is one that could not be read.
pub fn under(sources: &[(PathBuf, Option<String>)], key: &str) -> Under {
    let mut found = Vec::new();
    for (file, text) in sources {
        let Some(text) = text else { return Under::Unread(file.clone()) };
        let labels = markup::labels(Kind::of(file), text);
        let own = labels.into_iter().filter(|label| text[label.clone()].trim() == key);
        found.extend(own.map(|label| (file, text, label)));
    }
    match &found[..] {
        [] => Under::Nothing,
        [(file, text, label)] => match markup::stated(Kind::of(file), text, label) {
            Some(range) => {
                Under::One(Stated { file: file.to_path_buf(), label: label.clone(), text: text[range].to_owned() })
            }
            None => Under::NoStatement,
        },
        several => Under::Several(several.len()),
    }
}

// Lean

/// What a declaration says, and what its words mean there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    /// From the word before its name to its proof, as it is written. All of it when it
    /// cannot be told where the proof begins.
    pub statement: String,
    /// The same without comments. `None` when it cannot be told.
    plain: Option<String>,
    /// The variables and open namespaces that hold where it stands.
    pub context: Vec<String>,
    /// All of it without comments, with its proof.
    whole: String,
}

impl Said {
    fn of(text: &str, code: &Masked, found: &Declared) -> Self {
        let plain = |range: &std::ops::Range<usize>| code::plain(code, range);
        let shown = found.statement.as_ref().unwrap_or(&found.range);
        Self {
            statement: text[shown.clone()].trim_end().to_owned(),
            plain: found.statement.as_ref().map(plain),
            context: found.context.iter().map(plain).collect(),
            whole: plain(&found.range),
        }
    }

    /// Whether it can be told where the statement ends and the proof begins.
    pub fn is_certain(&self) -> bool {
        self.plain.is_some()
    }
}

/// A declaration of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// With all its namespaces.
    pub name: String,
    pub module: String,
    pub file: PathBuf,
    /// Its name, in the text it was read from.
    pub place: std::ops::Range<usize>,
    /// Counted from 1.
    pub line: usize,
    pub said: Said,
}

/// The module that a file of a Lean project is.
pub fn module_of(root: &Path, file: &Path) -> String {
    let inside = file.strip_prefix(root).unwrap_or(file).with_extension("");
    let parts = inside.components().map(|part| part.as_os_str().to_string_lossy().into_owned());
    parts.collect::<Vec<_>>().join(".")
}

/// What a Lean file declares, read without Lean.
pub fn declared(root: &Path, file: &Path, text: &str) -> Vec<Listed> {
    let code = Masked::of(text);
    let module = module_of(root, file);
    let (mut line, mut seen) = (1, 0);
    let read = |found: Declared| {
        let place = code::name_of(&code, &found);
        line += text[seen..place.start].matches('\n').count();
        seen = place.start;
        let said = Said::of(text, &code, &found);
        Listed { name: found.name, module: module.clone(), file: file.to_path_buf(), place, line, said }
    };
    code::declarations(&code).into_iter().map(read).collect()
}

/// The declaration that an offset is in, as it is written or proved there.
pub fn declared_at(root: &Path, file: &Path, text: &str, offset: usize) -> Option<Listed> {
    let code = Masked::of(text);
    let at =
        code::declarations(&code).iter().position(|found| (found.range.start..=found.range.end).contains(&offset))?;
    declared(root, file, text).into_iter().nth(at)
}

/// More files than this are no project that somebody writes by hand.
const MOST_FILES: usize = 4000;

/// The Lean files of a project itself, without those of its packages.
pub fn lean_files(root: &Path) -> Vec<PathBuf> {
    let (mut found, mut left) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let Ok(kind) = entry.file_type() else { continue };
            // A link to a folder leads somewhere else, or round in a circle.
            if kind.is_dir() && !name.to_string_lossy().starts_with('.') {
                left.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ending| ending == "lean") {
                found.push(path);
                if found.len() == MOST_FILES {
                    return found;
                }
            }
        }
    }
    found.sort();
    found
}

/// Everything that a project declares, from the texts that are open and from disk.
/// This does not need Lean.
pub fn project(root: &Path, open: &HashMap<PathBuf, String>) -> Vec<Listed> {
    let read = |file: &PathBuf| {
        let text = open.get(file).cloned().or_else(|| Some(files::load(file).ok()?.text))?;
        Some(declared(root, file, &text))
    };
    lean_files(root).iter().filter_map(read).flatten().collect()
}

// A link

/// A statement and the declaration that the author linked it to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub number: i64,
    /// Grows with every change. Who writes says which one was read.
    pub revision: i64,
    /// The main file of the paper.
    pub paper: PathBuf,
    pub label: String,
    /// What the paper said under it.
    pub statement: String,
    /// The folder of the Lean project.
    pub lean: PathBuf,
    /// The file of its module.
    pub file: PathBuf,
    pub module: String,
    /// With all its namespaces.
    pub name: String,
    pub said: Said,
}

/// What became of the statement since the author looked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Statement {
    Same,
    /// It says this now.
    Changed(String),
    Missing,
    Several(usize),
    Unread(PathBuf),
}

/// What became of the declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declaration {
    Same,
    /// It says the same. How it is proved is another matter now, which Lean checks.
    OtherProof(Listed),
    /// It says something else, or something that it depends on does.
    Changed(Listed),
    /// Something in it is another now, and it cannot be told whether that is the proof.
    Unsure(Listed),
    /// The file does not declare it any more.
    Missing,
    Several(usize),
    /// The file cannot be read, for this reason.
    Unread(String),
}

impl Declaration {
    /// Where it is now, if it is there once.
    pub fn found(&self) -> Option<&Listed> {
        match self {
            Self::OtherProof(found) | Self::Changed(found) | Self::Unsure(found) => Some(found),
            _ => None,
        }
    }
}

impl Link {
    pub fn paper_now(&self, now: &Under) -> Statement {
        match now {
            Under::One(stated) => {
                let kind = Kind::of(&stated.file);
                if markup::plain(kind, &stated.text) == markup::plain(kind, &self.statement) {
                    Statement::Same
                } else {
                    Statement::Changed(stated.text.clone())
                }
            }
            Under::NoStatement | Under::Nothing => Statement::Missing,
            Under::Several(count) => Statement::Several(*count),
            Under::Unread(file) => Statement::Unread(file.clone()),
        }
    }

    /// Compare with the text of its file. The declaration is the one with all of its
    /// name, and nothing that has only the end of it.
    pub fn lean_now(&self, text: std::result::Result<&str, String>) -> (Declaration, Option<Listed>) {
        let text = match text {
            Ok(text) => text,
            Err(reason) => return (Declaration::Unread(reason), None),
        };
        let mut found: Vec<_> =
            declared(&self.lean, &self.file, text).into_iter().filter(|found| found.name == self.name).collect();
        match found.len() {
            0 => return (Declaration::Missing, None),
            1 => {}
            count => return (Declaration::Several(count), None),
        }
        let now = found.remove(0);
        let (old, new) = (&self.said, &now.said);
        let has_context = old.context == new.context;
        let is = if has_context && old.whole == new.whole {
            Declaration::Same
        } else if !has_context || (old.is_certain() && new.is_certain() && old.plain != new.plain) {
            Declaration::Changed(now.clone())
        } else if old.is_certain() && new.is_certain() {
            Declaration::OtherProof(now.clone())
        } else {
            Declaration::Unsure(now.clone())
        };
        (is, Some(now))
    }
}

// Where they are kept

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS links (
        number INTEGER PRIMARY KEY AUTOINCREMENT,
        revision INTEGER NOT NULL DEFAULT 1,
        project TEXT NOT NULL,
        paper TEXT NOT NULL,
        paper_path TEXT NOT NULL,
        label TEXT NOT NULL,
        statement TEXT NOT NULL,
        lean TEXT NOT NULL,
        file TEXT NOT NULL,
        module TEXT NOT NULL,
        name TEXT NOT NULL,
        said TEXT NOT NULL,
        UNIQUE (project, paper, label)
    );
";

pub struct Proofs {
    db: Mutex<Connection>,
}

/// What a new link is to say.
pub struct New<'a> {
    pub paper: &'a Path,
    pub label: &'a str,
    pub statement: &'a str,
    pub lean: &'a Path,
    pub listed: &'a Listed,
}

/// A path as it is kept, from the folder of the project if it is inside.
fn kept(scope: &Scope, path: &Path) -> String {
    let (name, shown) = scope.name(path);
    // The folder itself is no path inside of it.
    if name == scope.folder() { String::new() } else { shown }
}

fn link_in(scope: &Scope, row: &Row) -> rusqlite::Result<(Link, String)> {
    let path = |column: &str| -> rusqlite::Result<PathBuf> {
        Ok(scope.path(&row.get::<_, String>(column)?).components().collect())
    };
    let said: String = row.get("said")?;
    let link = Link {
        number: row.get("number")?,
        revision: row.get("revision")?,
        paper: path("paper_path")?,
        label: row.get("label")?,
        statement: row.get("statement")?,
        lean: path("lean")?,
        file: path("file")?,
        module: row.get("module")?,
        name: row.get("name")?,
        said: Said { statement: String::new(), plain: None, context: Vec::new(), whole: String::new() },
    };
    Ok((link, said))
}

impl Proofs {
    /// Open it in the folder of the state.
    pub fn open(folder: &Path) -> Result<Arc<Self>> {
        crate::fence::check(folder)?;
        let db = Connection::open(folder.join("proofs.db"))?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // It is the only place where this judgement is.
        db.pragma_update(None, "synchronous", "FULL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Arc::new(Self { db: Mutex::new(db) }))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(db: &Connection, scope: &Scope, and: &str, with: &[&dyn rusqlite::ToSql]) -> Result<Vec<Link>> {
        let mut query = db.prepare(&format!("SELECT * FROM links WHERE project = ?1 {and} ORDER BY number"))?;
        let project = scope.folder();
        let mut all: Vec<&dyn rusqlite::ToSql> = vec![&project];
        all.extend(with);
        let rows = query.query_map(&all[..], |row| link_in(scope, row))?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(|(link, said)| Ok(Link { said: serde_json::from_str(&said)?, ..link })).collect()
    }

    /// The link of a statement. Asking writes nothing.
    pub fn of(&self, scope: &Scope, paper: &Path, label: &str) -> Result<Option<Link>> {
        let paper = scope.name(paper).0;
        Ok(Self::read(&self.db(), scope, "AND paper = ?2 AND label = ?3", &[&paper, &label])?.pop())
    }

    /// All links of a paper.
    pub fn of_paper(&self, scope: &Scope, paper: &Path) -> Result<Vec<Link>> {
        Self::read(&self.db(), scope, "AND paper = ?2", &[&scope.name(paper).0])
    }

    /// All links of a project.
    pub fn all(&self, scope: &Scope) -> Result<Vec<Link>> {
        Self::read(&self.db(), scope, "", &[])
    }

    /// Link a statement. `over` is the link that the author had before them, which this
    /// takes the place of. If another one is there, nothing is written.
    pub fn link(&self, scope: &Scope, new: &New, over: Option<(i64, i64)>) -> Result<Link> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paper = scope.name(new.paper);
        let there = Self::read(&tx, scope, "AND paper = ?2 AND label = ?3", &[&paper.0, &new.label])?.pop();
        if there.map(|there| (there.number, there.revision)) != over {
            return Err(LibraryError::Changed);
        }
        let Listed { file, module, name, said, .. } = new.listed;
        let values = params![
            scope.folder(),
            paper.0,
            paper.1,
            new.label,
            new.statement,
            kept(scope, new.lean),
            kept(scope, file),
            module,
            name,
            serde_json::to_string(said)?
        ];
        tx.execute(
            "INSERT INTO links (project, paper, paper_path, label, statement, lean, file, module, name, said)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT (project, paper, label) DO UPDATE SET revision = revision + 1, statement = ?5,
                    lean = ?6, file = ?7, module = ?8, name = ?9, said = ?10",
            values,
        )?;
        let link = Self::read(&tx, scope, "AND paper = ?2 AND label = ?3", &[&paper.0, &new.label])?.pop();
        tx.commit()?;
        link.ok_or(LibraryError::Gone)
    }

    /// The author no longer says so.
    pub fn unlink(&self, link: &Link) -> Result<()> {
        let db = self.db();
        let gone = db.execute("DELETE FROM links WHERE number = ?1 AND revision = ?2", [link.number, link.revision])?;
        if gone > 0 {
            return Ok(());
        }
        let is_there = db.query_row("SELECT 1 FROM links WHERE number = ?1", [link.number], |_| Ok(())).optional()?;
        Err(if is_there.is_some() { LibraryError::Changed } else { LibraryError::Gone })
    }

    /// A file or a folder of a project was moved by the application.
    pub fn moved(&self, scope: &Scope, from: &Path, to: &Path) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (old, inside) = (scope.name(from).0, |path: &Path| {
            let (own, folder) = (scope.name(path).0, scope.name(from).0);
            let rest = own.strip_prefix(&folder)?.strip_prefix('/')?.split('/').count();
            let parts: Vec<_> = path.components().collect();
            Some(parts[parts.len() - rest..].iter().fold(to.to_path_buf(), |to, part| to.join(part)))
        });
        let now = |path: &Path| if scope.name(path).0 == old { Some(to.to_path_buf()) } else { inside(path) };
        for link in Self::read(&tx, scope, "", &[])? {
            let (paper, lean, file) = (now(&link.paper), now(&link.lean), now(&link.file));
            if paper.is_none() && lean.is_none() && file.is_none() {
                continue;
            }
            let paper = scope.name(paper.as_deref().unwrap_or(&link.paper));
            let (lean, file) = (lean.unwrap_or(link.lean), file.unwrap_or(link.file));
            tx.execute(
                // A link that is there already is of a paper that was deleted, since
                // nothing can be moved to where there is something.
                "UPDATE OR REPLACE links SET paper = ?2, paper_path = ?3, lean = ?4, file = ?5, module = ?6,
                    revision = revision + 1 WHERE number = ?1",
                params![link.number, paper.0, paper.1, kept(scope, &lean), kept(scope, &file), module_of(&lean, &file)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The folder of a project is now another one. A statement that is linked there
    /// already stays as it is.
    pub fn project_moved(&self, from: &Path, to: &Path) -> Result<()> {
        let (old, new) = (Scope::project(from).folder(), Scope::project(to).folder());
        if old != new {
            self.db().execute("UPDATE OR IGNORE links SET project = ?2 WHERE project = ?1", [old, new])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOUR: &str =
        "\\chapter{Four}\n\\begin{theorem}[Pairs]\\label{thm:pair}\n  If $n>0$ then $s(n)=n+1$. % why\n\\end{theorem}\n
\\begin{theorem}\\label{thm:next}\n  Another one.\n\\end{theorem}\n";
    const STUDY: &str = "import Basis\n\nnamespace Paper\nvariable (k : Nat)\n
/-- Pairs. -/\ntheorem pair (n : Nat) (h : 0 < n) : shift n = n + 1 ∧ 0 < n := by\n  constructor\n  · rfl\n  · exact h\nend Paper\n
namespace Other\ntheorem pair (n : Nat) : n = n := rfl\nend Other\n";

    struct Desk {
        proofs: Arc<Proofs>,
        scope: Scope,
        root: PathBuf,
        folder: tempfile::TempDir,
    }

    impl Desk {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let root = folder.path().join("thesis");
            std::fs::create_dir_all(&root).unwrap();
            let proofs = Proofs::open(folder.path()).unwrap();
            Self { proofs, scope: Scope::project(&root), root, folder }
        }

        fn sources(&self, four: &str, five: &str) -> Vec<(PathBuf, Option<String>)> {
            vec![(self.root.join("four.tex"), Some(four.into())), (self.root.join("five.tex"), Some(five.into()))]
        }

        fn link(&self, name: &str) -> Link {
            let Under::One(stated) = under(&self.sources(FOUR, ""), "thm:pair") else { panic!("the statement") };
            let listed = declared(&self.root, &self.root.join("Study.lean"), STUDY);
            let listed = listed.iter().find(|listed| listed.name == name).unwrap();
            let paper = self.root.join("main.tex");
            let new = New { paper: &paper, label: "thm:pair", statement: &stated.text, lean: &self.root, listed };
            self.proofs.link(&self.scope, &new, None).unwrap()
        }

        fn of(&self, label: &str) -> Option<Link> {
            self.proofs.of(&self.scope, &self.root.join("main.tex"), label).unwrap()
        }
    }

    fn cut(text: &str, from: &str, to: &str) -> (String, String) {
        let start = text.find(from).unwrap();
        let end = start + text[start..].find(to).unwrap() + to.len();
        (format!("{}{}", &text[..start], &text[end..]), text[start..end].to_owned())
    }

    /// What was 4.7 is 5.2 now, and another theorem is 4.7.
    #[test]
    fn a_link_goes_with_its_theorem_and_not_with_its_number() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        let (four, theorem) = cut(FOUR, "\\begin{theorem}[", "\\end{theorem}\n");
        // Between the two steps it is nowhere.
        assert_eq!(link.paper_now(&under(&desk.sources(&four, ""), &link.label)), Statement::Missing);
        let five = format!("\\chapter{{Five}}\nMore.\n\n{}", theorem.replace("  If", "    If"));
        let now = under(&desk.sources(&four, &five), &link.label);
        assert_eq!(link.paper_now(&now), Statement::Same);
        let Under::One(stated) = now else { panic!("once") };
        assert!(stated.file.ends_with("five.tex"));
        assert_eq!(desk.of("thm:next"), None);
        // The one that has its number now gets its label too. That is seen.
        let reused = four.replace("thm:next", "thm:pair");
        let Statement::Changed(now) = link.paper_now(&under(&desk.sources(&reused, ""), "thm:pair")) else {
            panic!("another statement");
        };
        assert!(now.contains("Another one."));
        // Copied, it is in two places.
        assert_eq!(link.paper_now(&under(&desk.sources(FOUR, &five), "thm:pair")), Statement::Several(2));
        // The chapter comes back as it was.
        assert_eq!(link.paper_now(&under(&desk.sources(FOUR, ""), "thm:pair")), Statement::Same);
        // A chapter that cannot be read may have another one.
        let mut sources = desk.sources(FOUR, "");
        sources[1].1 = None;
        assert_eq!(link.paper_now(&under(&sources, "thm:pair")), Statement::Unread(desk.root.join("five.tex")));
    }

    #[test]
    fn a_statement_in_typst_is_followed_the_same_way() {
        let theorem = "#theorem(title: [Pairs])[\n  If $n > 0$ then $s(n) = n + 1$. // why\n] <thm-pair>\n";
        let four = PathBuf::from("four.typ");
        let of = |text: String| under(&[(four.clone(), Some(text))], "thm-pair");
        let Under::One(stated) = of(format!("= Four\n{theorem}")) else { panic!("once") };
        assert_eq!(
            markup::plain(Kind::Typst, &stated.text),
            "#theorem(title: [Pairs])[ If $n > 0$ then $s(n) = n + 1$. ] <thm-pair>"
        );
        let Under::One(moved) = of(format!("= Five <five>\n\nMore.\n\n{}", theorem.replace("// why", "/* so */")))
        else {
            panic!("once")
        };
        assert_eq!(markup::plain(Kind::Typst, &stated.text), markup::plain(Kind::Typst, &moved.text));
        assert_eq!(of(format!("{theorem}\n{theorem}")), Under::Several(2));
        assert_eq!(of("= Four <thm-pair>\n".into()), Under::NoStatement);
    }

    #[test]
    fn a_changed_proof_is_told_from_a_changed_statement() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        let now = |text: &str| link.lean_now(Ok(text)).0;
        assert_eq!(now(STUDY), Declaration::Same);
        assert_eq!(
            now(&STUDY.replace("Pairs.", "Pairs, as in 4.7.").replace("  · rfl", "  /- a -/ · rfl")),
            Declaration::Same
        );
        assert!(matches!(now(&STUDY.replace("exact h", "omega")), Declaration::OtherProof(_)));
        for (old, new) in [
            ("(h : 0 < n)", "(h : 1 < n)"),
            ("∧ 0 < n :=", "∧ 0 ≤ n :="),
            ("variable (k : Nat)", "variable (k : Int)"),
            ("variable (k : Nat)", "open Other"),
        ] {
            assert!(matches!(now(&STUDY.replace(old, new)), Declaration::Changed(_)), "{old}");
        }
        // Where the proof begins cannot be told here, so it is not said to be only that.
        assert!(matches!(
            now(&STUDY.replace(" := by\n  constructor", " where\n  a := by\n  constructor")),
            Declaration::Unsure(_)
        ));
        let twice = STUDY.replace("namespace Other", "namespace Paper").replace("end Other", "end Paper");
        assert_eq!(now(&twice), Declaration::Several(2));
        assert_eq!(link.lean_now(Err("gone".into())).0, Declaration::Unread("gone".into()));
    }

    #[test]
    fn a_renamed_declaration_is_missing_though_another_has_the_end_of_its_name() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        assert_eq!(link.lean_now(Ok(&STUDY.replacen("theorem pair", "theorem pairs", 1))).0, Declaration::Missing);
        let other = Desk::new().link("Other.pair");
        assert_eq!(other.lean_now(Ok(STUDY)).1.unwrap().line, 14);
    }

    #[test]
    fn two_projects_with_the_same_labels_have_nothing_in_common() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        assert_eq!((link.paper.clone(), link.lean.clone()), (desk.root.join("main.tex"), desk.root.clone()));
        let other = desk.folder.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        assert_eq!(desk.proofs.of(&Scope::project(&other), &other.join("main.tex"), "thm:pair").unwrap(), None);
        assert_eq!(desk.proofs.all(&Scope::project(&other)).unwrap(), []);
        assert_eq!(desk.proofs.of(&desk.scope, &desk.root.join("other.tex"), "thm:pair").unwrap(), None);
    }

    #[test]
    fn a_link_is_changed_by_who_has_seen_it() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        let listed = declared(&desk.root, &link.file, STUDY).remove(1);
        let new = New { paper: &link.paper, label: "thm:pair", statement: "other", lean: &desk.root, listed: &listed };
        assert!(matches!(desk.proofs.link(&desk.scope, &new, None), Err(LibraryError::Changed)));
        let seen = Some((link.number, link.revision));
        let now = desk.proofs.link(&desk.scope, &new, seen).unwrap();
        assert_eq!((now.name.as_str(), now.revision), ("Other.pair", 2));
        assert!(matches!(desk.proofs.link(&desk.scope, &new, seen), Err(LibraryError::Changed)));
        assert!(matches!(desk.proofs.unlink(&link), Err(LibraryError::Changed)));
        desk.proofs.unlink(&now).unwrap();
        assert!(matches!(desk.proofs.unlink(&now), Err(LibraryError::Gone)));
        assert_eq!(desk.of("thm:pair"), None);
    }

    #[test]
    fn a_link_is_kept_when_a_folder_is_moved() {
        let desk = Desk::new();
        let link = desk.link("Paper.pair");
        let folder = desk.root.join("Proofs");
        desk.proofs.moved(&desk.scope, &link.file, &folder.join("Study.lean")).unwrap();
        desk.proofs.moved(&desk.scope, &folder, &desk.root.join("Lean")).unwrap();
        desk.proofs.moved(&desk.scope, &link.paper, &desk.root.join("thesis.tex")).unwrap();
        assert_eq!(desk.of("thm:pair"), None);
        let now = desk.proofs.of(&desk.scope, &desk.root.join("thesis.tex"), "thm:pair").unwrap().unwrap();
        assert_eq!((now.module.as_str(), now.file), ("Lean.Study", desk.root.join("Lean").join("Study.lean")));
        let to = desk.folder.path().join("book");
        std::fs::rename(&desk.root, &to).unwrap();
        desk.proofs.project_moved(&desk.root, &to).unwrap();
        let now = desk.proofs.of(&Scope::project(&to), &to.join("thesis.tex"), "thm:pair").unwrap().unwrap();
        assert_eq!((now.lean, now.file), (to.clone(), to.join("Lean").join("Study.lean")));
    }

    #[test]
    fn a_paper_does_not_get_the_links_of_a_deleted_one_with_its_name() {
        let desk = Desk::new();
        let old = desk.link("Paper.pair");
        // A copy, with a link of its own. Then the first is deleted, and the copy renamed.
        let copy = desk.root.join("copy.tex");
        let listed = declared(&desk.root, &old.file, STUDY).into_iter().find(|one| one.name == "Other.pair").unwrap();
        let new = New { paper: &copy, label: "thm:pair", statement: &old.statement, lean: &desk.root, listed: &listed };
        desk.proofs.link(&desk.scope, &new, None).unwrap();
        desk.proofs.moved(&desk.scope, &copy, &old.paper).unwrap();
        assert_eq!(desk.of("thm:pair").unwrap().name, "Other.pair");
        assert_eq!(desk.proofs.of(&desk.scope, &copy, "thm:pair").unwrap(), None);
    }

    #[test]
    fn a_project_lists_its_own_files_as_they_are_open() {
        let desk = Desk::new();
        for (name, text) in
            [("Study.lean", STUDY), ("Deep/Er.lean", "lemma a : p := h"), (".lake/packages/M.lean", STUDY)]
        {
            let path = desk.root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let open = HashMap::from([(desk.root.join("Study.lean"), "def new := 1".to_owned())]);
        let listed = project(&desk.root, &open);
        let listed: Vec<_> = listed.iter().map(|listed| (listed.module.as_str(), listed.name.as_str())).collect();
        assert_eq!(listed, [("Deep.Er", "a"), ("Study", "new")]);
    }
}
