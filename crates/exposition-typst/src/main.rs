//! Typesets a Typst paper for the desktop.
//!
//! A question comes in with the text of every open file, and an answer goes out
//! with the PDF, where each glyph of it was written, what is wrong, and which
//! files were read. Both are about one text by construction: nobody else writes
//! to this process, and it does one thing after another. What it learned of a
//! paper stays, so the next answer about it comes quickly.
//!
//! It is a process of its own since the compiler is large, may take a lot of
//! memory for a long paper, and is not the one that should go down when the
//! paper is one that it cannot stand. It ends when the desktop does.

mod glyphs;
mod world;

/// The language is that of the desktop, which has the same file.
#[path = "../../exposition-workspace/src/typst/wire.rs"]
#[allow(dead_code, reason = "each side needs its half")]
mod wire;

use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use typst::diag::{SourceDiagnostic, Warned};
use typst::foundations::{Datetime, Smart};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, Timestamp};

use crate::wire::{Answer, Pages, Question};
use crate::world::Paper;

/// What was laid out in so many answers before is kept to go on from.
const KEPT: usize = 3;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("exposition-typst {} with Typst {}", env!("CARGO_PKG_VERSION"), world::TYPST);
        return ExitCode::SUCCESS;
    }
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> io::Result<()> {
    let (mut from, mut to) = (io::stdin().lock(), io::stdout().lock());
    let mut paper: Option<Paper> = None;
    while let Some(message) = wire::receive(&mut from)? {
        let question = Question::decode(&message)?;
        if paper.as_ref().is_none_or(|paper| !paper.is_in(&question.root)) {
            paper = Some(Paper::new(&question.root)?);
        }
        let paper = paper.as_mut().expect("there is one now");
        wire::send(&mut to, &answer(paper, question)?.encode())?;
        typst::comemo::evict(KEPT);
    }
    Ok(())
}

fn answer(paper: &mut Paper, question: Question) -> io::Result<Answer> {
    let (number, ahead) = (question.number, question.ahead);
    paper.ask(question)?;
    let spent = |since: Instant| since.elapsed().as_secs_f32() * 1000.0;
    let started = Instant::now();
    let Warned { output, warnings } = typst::compile::<PagedDocument>(&*paper);
    let laid_out = spent(started);
    let mut said: Vec<SourceDiagnostic> = Vec::new();
    let mut pages = None;
    let (mut written, mut mapped) = (0.0, 0.0);
    match output {
        Err(errors) => said.extend(errors),
        Ok(document) => {
            let started = Instant::now();
            let pdf = typst_pdf::pdf(&document, &options(ahead));
            written = spent(started);
            match pdf {
                Err(errors) => said.extend(errors),
                Ok(pdf) => {
                    let started = Instant::now();
                    pages = Some(Pages { pdf, sheets: glyphs::sheets(paper, &document) });
                    mapped = spent(started);
                }
            }
        }
    }
    said.extend(warnings);
    let numbers = paper.numbers();
    let problems = said.iter().map(|problem| paper.problem(problem, &numbers)).collect();
    let (files, packages) = paper.read();
    Ok(Answer { number, files, packages, problems, pages, spent: [laid_out, written, mapped] })
}

fn options(ahead: i32) -> PdfOptions {
    // A PDF says to the second when it was made. Within one day two of the same
    // paper are the same.
    let today = world::date(SystemTime::now(), ahead);
    let today = today.and_then(|(year, month, day)| Datetime::from_ymd_hms(year, month, day, 0, 0, 0));
    PdfOptions {
        ident: Smart::Auto,
        creator: Smart::Auto,
        timestamp: today.map(Timestamp::new_utc),
        ..PdfOptions::default()
    }
}

/// So that a clock is not read twice in one answer.
pub fn since_1970(time: SystemTime) -> Duration {
    time.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default()
}
