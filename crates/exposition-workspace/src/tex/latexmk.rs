//! latexmk, for a paper that needs more than LaTeX itself: a bibliography or an
//! index. It decides which programs run, in which order and how often.
//!
//! LaTeX leaves behind what it wants from others, and that is what is looked at
//! here. No source is searched for it.
//!
//! latexmk is told the whole path of every program. By itself it starts them by
//! name, and Windows then prefers one of that name in the folder of the paper.
//! It reads no settings but those written here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use super::toolchain::{Compiler, Toolchain};

/// The script and the Perl that runs it. The small program that TeX Live has in
/// front of it finds its Perl by name.
#[derive(Clone, Debug)]
pub struct Latexmk {
    perl: PathBuf,
    script: PathBuf,
}

impl Latexmk {
    /// Or the name of what is missing.
    pub fn find(bin_dir: &Path) -> Result<Self, &'static str> {
        let above = || bin_dir.ancestors().skip(1).take(4);
        let first = |mut candidates: Box<dyn Iterator<Item = PathBuf> + '_>| candidates.find(|path| path.is_file());
        // TeX Live and TinyTeX, then MiKTeX.
        let inside = ["texmf-dist/scripts/latexmk/latexmk.pl", "scripts/latexmk/latexmk.pl"];
        let mut scripts: Box<dyn Iterator<Item = PathBuf>> =
            Box::new(above().flat_map(|root| inside.map(|script| root.join(script))));
        if cfg!(not(windows)) {
            scripts = Box::new(scripts.chain(fs::canonicalize(bin_dir.join("latexmk"))));
        }
        let script = first(scripts).ok_or("latexmk")?;
        let perl = if cfg!(windows) { "perl.exe" } else { "perl" };
        let path = std::env::var_os("PATH").unwrap_or_default();
        let known: Vec<PathBuf> = std::env::split_paths(&path).filter(|folder| folder.is_absolute()).collect();
        let own = above().map(|root| root.join("tlpkg/tlperl/bin").join(perl));
        let perl = first(Box::new(own.chain(known.into_iter().map(|folder| folder.join(perl)))));
        Ok(Self { perl: perl.ok_or("Perl, which latexmk runs with,")?, script })
    }

    /// A run for `main`, in its folder. `output` is ready to be written to.
    pub fn command(
        &self,
        toolchain: &Toolchain,
        compiler: Compiler,
        needs: Needs,
        arguments: &[&str],
        (main, output): (&Path, &Path),
    ) -> io::Result<Command> {
        let stem = main.file_stem().unwrap_or_default().to_string_lossy();
        let settings = output.join("settings.latexmkrc");
        fs::write(&settings, self.settings(toolchain, needs))?;
        compare_contents(&output.join(format!("{stem}.fdb_latexmk")))?;
        let mut command = Command::new(&self.perl);
        command.arg(&self.script).args(["-norc", "-r", &slashed(&settings)]);
        // Otherwise BibTeX gets the folder of the paper as an entry of a list,
        // which a comma in its name takes apart.
        command.arg("-bibtexfudge-");
        command.arg(match compiler {
            Compiler::PdfLatex => "-pdf",
            Compiler::XeLatex => "-pdfxe",
            Compiler::LuaLatex => "-pdflua",
        });
        command.args(arguments).arg(format!("-outdir={}", slashed(output)));
        command.arg(format!("-deps-out={}", slashed(&output.join(format!("{stem}.deps"))))).arg("-deps-escape=none");
        command.arg(main.file_name().unwrap_or_default());
        Ok(command)
    }

    fn settings(&self, toolchain: &Toolchain, needs: Needs) -> String {
        let program = |variable: &str, name: &str, arguments: &str| {
            let path = toolchain.program(name).unwrap_or_else(|| toolchain.bin_dir.join(name));
            format!("${variable} = '\"{}\" {arguments}';\n", slashed(&path).replace('\'', "\\'"))
        };
        let mut settings = String::from("# Written by eXposition for each run.\n");
        for compiler in Compiler::ALL {
            settings += &program(compiler.program(), compiler.program(), "%O %S");
        }
        settings += &program("xdvipdfmx", "xdvipdfmx", "-E -o %D %O %S");
        settings += &program("kpsewhich", "kpsewhich", "%S");
        settings += &program("bibtex", "bibtex", "%O %S");
        // Biber would read settings from the folder of the paper.
        settings += &program("biber", "biber", "--noconf %O %S");
        settings += &program("makeindex", "makeindex", "%O -o %D %S");
        // What is not installed is left out. The pages come all the same.
        if needs.bibtex && toolchain.program("bibtex").is_none() || needs.biber && toolchain.program("biber").is_none()
        {
            settings += "$bibtex_use = 0;\n";
        }
        if toolchain.program("makeindex").is_none() {
            settings +=
                "$makeindex = 'internal no_index %D';\nsub no_index { open(my $index, '>', $_[0]); return 0; }\n";
        }
        settings
    }
}

/// A path as LuaLaTeX repeats it, with a small letter for the drive. BibTeX only
/// writes where the letters of the folder are the same.
fn slashed(path: &Path) -> String {
    let mut path = path.to_string_lossy().replace('\\', "/");
    if path[..].as_bytes().get(1) == Some(&b':') {
        path[..1].make_ascii_lowercase();
    }
    path
}

/// latexmk takes a file for unchanged when its size and its second are what they
/// were, so it misses an edit made right after a run. Without the times it
/// compares what is in the files.
fn compare_contents(record: &Path) -> io::Result<()> {
    static TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^(  ".*" )[0-9.]+( [0-9]+ [0-9a-f]{32} )"#).expect("a valid pattern"));
    let Ok(bytes) = fs::read(record) else { return Ok(()) };
    let Ok(text) = String::from_utf8(bytes) else { return fs::remove_file(record) };
    fs::write(record, TIME.replace_all(&text, "${1}0${2}").as_bytes())
}

/// The characters that latexmk takes in no name.
const REFUSED: fn(char) -> bool = |c| matches!(c, '$' | '%' | '\\' | '~') || c.is_control();

/// What a paper needs besides LaTeX.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    pub bibtex: bool,
    pub biber: bool,
    pub index: bool,
    /// latexmk does not take the name of the main document.
    pub is_refused: bool,
}

impl Needs {
    /// As the last run left it: the main `.aux` file, and the record of what was
    /// read and written.
    pub fn of(main: &Path, references: &str, recorded: &str) -> Self {
        let writes = |extension: &str| {
            recorded.lines().any(|line| line.starts_with("OUTPUT ") && line.trim_end().ends_with(extension))
        };
        Self {
            bibtex: references.lines().any(|line| line.starts_with("\\bibdata{")),
            biber: writes(".bcf"),
            index: writes(".idx"),
            is_refused: main.file_name().is_some_and(|name| name.to_string_lossy().contains(REFUSED)),
        }
    }

    /// The programs for it, with what each is for.
    fn programs(self) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
        let all = [
            (self.bibtex, ("bibtex", "BibTeX", "bibliography")),
            (self.biber, ("biber", "Biber", "bibliography")),
            (self.index, ("makeindex", "MakeIndex", "index")),
        ];
        all.into_iter().filter_map(|(is_needed, program)| is_needed.then_some(program))
    }

    /// Whether there is something that latexmk can do here.
    pub fn can_be_met(self, toolchain: &Toolchain) -> bool {
        !self.is_refused
            && toolchain.latexmk.is_ok()
            && self.programs().any(|(program, ..)| toolchain.program(program).is_some())
    }

    /// What has to be left out, in words.
    pub fn unmet(self, toolchain: &Toolchain) -> Vec<String> {
        let missing = |(program, name, what)| {
            if self.is_refused {
                let name = "latexmk takes no document with $, %, ~ or a control character in its name";
                return Some(format!("The {what} is left out: {name}."));
            }
            let missing = match toolchain.latexmk {
                Err(missing) => missing,
                Ok(_) if toolchain.program(program).is_none() => name,
                Ok(_) => return None,
            };
            Some(format!("The {what} is left out: {missing} is not in this LaTeX installation."))
        };
        self.programs().filter_map(missing).collect()
    }
}

/// The files that latexmk names as those the pages were made from, also the ones
/// it looked for in vain.
pub fn dependencies(listed: &str) -> Vec<String> {
    let lines = listed.lines().filter(|line| line.starts_with("    "));
    lines.map(|line| line.trim_end().trim_end_matches('\\').trim_start().to_owned()).collect()
}

/// The programs that latexmk started, in their order.
pub fn runs(said: &str) -> Vec<&str> {
    let runs = said.lines().filter(|line| line.starts_with("Run number "));
    runs.filter_map(|line| line.split_once("of rule '")?.1.split(['\'', ' ']).next()).collect()
}

/// Something that is wrong with a bibliography.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Complaint {
    pub message: String,
    /// The file as it is named there, and its line from 1.
    pub place: Option<(String, u32)>,
}

/// The errors in what BibTeX or Biber wrote down.
pub fn complaints(log: &str) -> Vec<Complaint> {
    static BIBTEX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.*)---(?:line (\d+) of|while reading) file (.+)$").expect("a valid pattern"));
    static BIBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[\d+\] \S+> (\w+) - (.*)$").expect("a valid pattern"));
    static WITHIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^BibTeX subsystem: .*, line (\d+), (?:syntax error: )?(.*?)(?: \(skipping.*)?$")
            .expect("a valid pattern")
    });
    let mut found = Vec::new();
    let (mut before, mut source) = ("", None);
    for line in log.lines() {
        if let Some(parts) = BIBER.captures(line) {
            let text = parts.get(2).map_or("", |text| text.as_str());
            if let Some(name) = text.strip_prefix("Found BibTeX data source '") {
                source = Some(name.trim_end_matches('\'').to_owned());
            }
            if &parts[1] == "ERROR" {
                let within = WITHIN.captures(text);
                let place = within.as_ref().and_then(|within| Some((source.clone()?, within[1].parse().ok()?)));
                let message = within.map_or_else(|| text.to_owned(), |within| within[2].to_owned());
                found.push(Complaint { message, place });
            }
        } else if let Some(parts) = BIBTEX.captures(line) {
            // A long message has a line of its own above its place.
            let message = if parts[1].is_empty() { before } else { parts.get(1).map_or("", |text| text.as_str()) };
            let place = parts.get(2).and_then(|line| Some((parts[3].to_owned(), line.as_str().parse().ok()?)));
            // Warnings are printed in the same form.
            if !message.starts_with("Warning--") {
                found.push(Complaint { message: message.to_owned(), place });
            }
        }
        before = line;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_latex_leaves_behind_says_what_a_paper_needs() {
        let plain = Needs::of(
            Path::new("main.tex"),
            "\\relax \n\\citation{a}\n",
            "PWD c:/p\nINPUT c:/p/x.bcf\nOUTPUT main.aux\n",
        );
        assert_eq!(plain, Needs::default());
        assert_eq!(Needs::of(Path::new("main.tex"), "\\relax\n\\bibdata{refs}\n", ""), Needs { bibtex: true, ..plain });
        let both = Needs::of(Path::new("main.tex"), "", "OUTPUT main.bcf\r\nOUTPUT c:/out put/main.idx\r\n");
        assert_eq!(both, Needs { biber: true, index: true, ..plain });
    }

    #[test]
    fn dependencies_are_read_as_they_are_written() {
        let listed = "#===Dependents, and related info, for main.tex:\nC:/out x/main.pdf :\\\n    ./refs/a.bib\\\n    my réfs.bib\\\n    main.tex\n#===End dependents for main.tex:\n";
        assert_eq!(dependencies(listed), ["./refs/a.bib", "my réfs.bib", "main.tex"]);
        let said = "Run number 1 of rule 'bibtex C:/a b/main'\nx\nRun number 1 of rule 'pdflatex'\n";
        assert_eq!(runs(said), ["bibtex", "pdflatex"]);
    }

    #[test]
    fn errors_in_a_bibliography_have_their_place() {
        let bibtex = "The style file: plain.bst\nDatabase file #1: refs.bib\nI was expecting a `,' or a `}'---line 50 of file refs.bib\n : @book{a\n : \nI'm skipping whatever remains of this entry\nWarning--empty title in entry050\nWarning--missing brace---line 9 of file refs.bib\n(There was 1 error message)\n";
        let place = Some(("refs.bib".to_owned(), 50));
        assert_eq!(complaints(bibtex), [Complaint { message: "I was expecting a `,' or a `}'".into(), place }]);
        let style = "I couldn't open style file mine.bst\n---line 3 of file main.aux\n : \\bibstyle{mine\nI found no style file---while reading file main.aux\n";
        let messages: Vec<String> = complaints(style).into_iter().map(|one| one.message).collect();
        assert_eq!(messages, ["I couldn't open style file mine.bst", "I found no style file"]);
        let biber = "[1] Biber.pm:1> INFO - Found BibTeX data source 'one.bib'\n[2] Biber.pm:1> INFO - Found BibTeX data source 'two.bib'\n[711] Utils.pm:480> ERROR - BibTeX subsystem: C:\\T\\biber_tmp\\x.utf8, line 50, syntax error: found \"title\", expected end of entry (\"}\" or \")\") (skipping to next \"@\")\n[711] Biber.pm:137> INFO - ERRORS: 1\n[9] Biber.pm:1> ERROR - Cannot find 'three.bib'!\n";
        let found = complaints(biber);
        assert_eq!(found[0].message, "found \"title\", expected end of entry (\"}\" or \")\")");
        assert_eq!(found[0].place, Some(("two.bib".into(), 50)));
        assert_eq!((found[1].message.as_str(), &found[1].place), ("Cannot find 'three.bib'!", &None));
    }

    #[test]
    fn the_record_of_latexmk_forgets_only_the_times() {
        let folder = tempfile::tempdir().unwrap();
        let record = folder.path().join("main.fdb_latexmk");
        let md5 = "63d8bacaf52e5abf4db3bc322373e1d4";
        let text = format!(
            "# Fdb version 4\n[\"bibtex\"] 1766867.5 \"a\" \"b\" \"c\" 1766868.1 0\n  \"./a 1 b.bib\" 1766867.25 1201 {md5} \"\"\n  (generated)\n"
        );
        fs::write(&record, &text).unwrap();
        compare_contents(&record).unwrap();
        assert_eq!(fs::read_to_string(&record).unwrap(), text.replace("1766867.25", "0"));
        compare_contents(&folder.path().join("none")).unwrap();
    }
}
