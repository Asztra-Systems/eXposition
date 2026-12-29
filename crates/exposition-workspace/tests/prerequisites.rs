//! Says which programs the tests found on this machine. Cargo shows what a test prints only
//! when it fails, so this is a program of its own whose words are always in the report.
//!
//! LaTeX and Lean are installed by others, and tests that need them check nothing where they
//! are missing. The program that typesets Typst is built from here. Without it, or with one
//! that is older than its source, this fails.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::SystemTime;

use exposition_workspace::tex::Toolchain;
use exposition_workspace::typst;

fn main() -> ExitCode {
    let typst = typesets_typst();
    let latex = Toolchain::discover();
    let has = |name: &str| latex.as_ref().is_some_and(|latex| latex.program(name).is_some());
    let missing: Vec<&str> = ["xelatex", "lualatex", "bibtex", "biber"].into_iter().filter(|name| !has(name)).collect();
    println!("\nprograms that the tests need");
    println!("  exposition-typst  {}", typst.as_ref().map_or_else(|why| format!("FAILED: {why}"), Clone::clone));
    println!(
        "  LaTeX             {}",
        if latex.is_some() { "found" } else { "MISSING: papers in LaTeX are not tested" }
    );
    println!(
        "  latexmk           {}",
        match latex.as_ref().map(|latex| &latex.latexmk) {
            Some(Ok(_)) => "found".into(),
            Some(Err(why)) => format!("MISSING: bibliographies and versions in LaTeX are not tested. {why}"),
            None => "MISSING with it".to_owned(),
        }
    );
    if latex.is_some() && !missing.is_empty() {
        println!("                    without {}, whose tests check nothing or fail", missing.join(", "));
    }
    let lean = std::env::var_os("EXPOSITION_LEAN_PROJECT").map(PathBuf::from).filter(|root| root.is_dir());
    let lean = if lean.is_some() { "a project is named" } else { "NOT NAMED: Lean's own server is not tested" };
    println!("  Lean project      {lean}");
    println!("  TexLab, Tinymist  no test starts them\n");
    if typst.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn typesets_typst() -> Result<String, String> {
    const HOW: &str = "run `cargo build -p exposition-typst` first";
    let program = typst::locate().ok_or_else(|| format!("it was not built, {HOW}"))?;
    let said =
        Command::new(&program).arg("--version").output().map_err(|error| format!("it does not start: {error}"))?;
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap_or(Path::new(".."));
    let own = crates.join("exposition-typst");
    let mut sources: Vec<PathBuf> =
        fs::read_dir(own.join("src")).into_iter().flatten().flatten().map(|file| file.path()).collect();
    sources.extend([own.join("Cargo.toml"), crates.join("exposition-workspace/src/typst/wire.rs")]);
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let built = changed(&program);
    if let Some(newer) = sources.iter().find(|source| changed(source) > built) {
        let newer = newer.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("it is older than its source, {newer} was changed since, {HOW}"));
    }
    Ok(format!("{}, up to date with its source", String::from_utf8_lossy(&said.stdout).trim()))
}
