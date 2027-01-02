//! What the desktop and its runtime know about Lemma.
//!
//! Lemma is a program of its own that comes with this one, in a folder that
//! [`bundle`] checks before anything in it is started. The runtime starts it and
//! passes on what it says. Lemma keeps its conversations, its accounts and what its
//! programs made. What it may see and change of a project goes through the window
//! that has the files open: [`desk`] decides what a request of it means, and
//! [`receipts`] keep what became of every change, so that none happens twice and
//! none is forgotten.

pub mod attached;
pub mod brought;
pub mod bundle;
pub mod context;
pub mod desk;
pub mod kept;
pub mod papers;
pub mod receipts;
pub mod said;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::state::State;

/// Names this application to Lemma, whose conversations of others stay apart.
pub const PROFILE: &str = "exposition";
/// What somebody reads where they sign in with ChatGPT.
pub const PRODUCT: &str = "eXposition";
pub const PROTOCOL: u64 = 1;

/// Whose models answer. A process of Lemma works with one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    OpenAi,
    Anthropic,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::OpenAi, Self::Anthropic];

    /// As Lemma is told on its command line, and says itself.
    pub fn word(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
        }
    }
}

/// One process of Lemma. A provider has several while several conversations are answered at
/// once, since one process works on one question at a time. They share everything that is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Lane {
    pub provider: Provider,
    /// The first one is always there, the others for as long as they are needed.
    pub seat: u8,
}

/// So many processes of one provider can be there.
pub const SEATS: u8 = 3;

impl Lane {
    pub fn all() -> impl Iterator<Item = Self> {
        Provider::ALL.into_iter().flat_map(|provider| (0..SEATS).map(move |seat| Self { provider, seat }))
    }
}

impl From<Provider> for Lane {
    fn from(provider: Provider) -> Self {
        Self { provider, seat: 0 }
    }
}

/// What Lemma is started with. A plan pays only where somebody has switched it on,
/// where this Lemma was built with it, and only at OpenAI.
pub fn arguments(provider: Provider, variant: bundle::Variant, with_plan: bool) -> Vec<&'static str> {
    let mut arguments = vec!["serve", "--stdio", "--profile", PROFILE, "--provider", provider.word()];
    if with_plan && provider == Provider::OpenAi && variant == bundle::Variant::Full {
        arguments.extend(["--allow-chatgpt", PRODUCT]);
    }
    arguments
}

/// Where Lemma keeps what belongs to this application.
pub fn home(state: &State) -> PathBuf {
    state.folder().join("lemma")
}

/// What the runtime asks of Lemma for every session: without these there is no
/// conversation here.
pub const REQUIRED: [&str; 2] = ["durable", "recovery"];

/// What else it asks for. Lemma leaves out what it does not have, and `ready` says
/// what there is.
pub const WANTED: &[&str] = &[
    "durable",
    "recovery",
    "attach",
    "history",
    "usage",
    "models",
    "web",
    "services",
    "binding",
    "computation",
    "evidence",
    "tools",
    "delegation",
    "deletion",
    "accounts",
    "approvals",
    "workspace",
    "selection",
    "changes",
    "edits",
    "creates",
    "moves",
    "deletes",
    "figures",
    "builds",
    "artifacts",
    "lean",
    "unlimited_requests",
    "papers",
    "page_images",
    "acquisition",
];

/// One line of the protocol, without its end. It can hold a key, so nothing ever
/// prints it, and it is wiped once it is gone.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Line(String);

impl Line {
    pub fn new(line: String) -> Self {
        Self(line)
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Line {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Line({} bytes)", self.0.len())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        wipe(std::mem::take(&mut self.0).into_bytes());
    }
}

/// Leave nothing of it behind in memory that is used again.
pub fn wipe(mut bytes: Vec<u8>) {
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

/// How the Lemma of one provider stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Engine {
    /// It does not run, and nobody has asked for it.
    Away,
    /// It is being checked and started.
    Starting,
    Ready(Ready),
    /// It does not run, for this reason.
    Gone(Gone),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ready {
    /// Another number with every process.
    pub session: u64,
    pub process: u32,
    pub variant: bundle::Variant,
    /// The revision that it was built from.
    pub revision: String,
    pub capabilities: Vec<String>,
    /// Whether it was told that a plan may pay.
    pub with_plan: bool,
    /// Parts that are missing or were changed, which only programs need.
    pub damaged: Vec<String>,
}

impl Ready {
    pub fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|one| one == capability)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gone {
    /// The folder of Lemma is not there.
    Missing,
    /// It is not what came with this program, for this reason.
    Unfit(String),
    /// It could not be started, or did not say what it had to.
    NotStarted(String),
    /// It cannot save conversations. This is the code of Lemma's.
    NotDurable(String),
    /// It has ended by itself.
    Ended,
    /// Nobody needed it any more, or somebody quit.
    Closed,
}

impl Gone {
    /// In a sentence or two, with what can be done.
    pub fn said(&self) -> String {
        match self {
            Self::Missing => "Lemma is not installed with this copy of eXposition. Everything else works without it. \
                              Install eXposition again to get it back."
                .into(),
            Self::Unfit(why) => {
                format!(
                    "Lemma was not started, because its files are not the ones that came with eXposition: {why}. \
                         Install eXposition again."
                )
            }
            Self::NotStarted(why) => format!("Lemma did not start. {why}"),
            Self::NotDurable(code) => match code.as_str() {
                "history_newer" => {
                    "The saved conversations are from a newer version of Lemma. Nothing was changed.".into()
                }
                "history_damaged" => "The saved conversations cannot be read. Lemma left the file as it is.".into(),
                "history_full" => "There is no room on the disk to open the saved conversations.".into(),
                _ => "The saved conversations are out of reach, and Lemma does not work without saving.".into(),
            },
            Self::Ended => "Lemma stopped unexpectedly. What it had finished is saved.".into(),
            Self::Closed => "Lemma is not running.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bundle::Variant;
    use super::*;

    #[test]
    fn a_plan_is_allowed_only_where_all_of_it_holds() {
        let allows = |provider, variant, on| arguments(provider, variant, on).contains(&"--allow-chatgpt");
        assert!(allows(Provider::OpenAi, Variant::Full, true));
        assert!(!allows(Provider::OpenAi, Variant::Full, false));
        assert!(!allows(Provider::OpenAi, Variant::KeyOnly, true));
        assert!(!allows(Provider::Anthropic, Variant::Full, true));
        assert_eq!(
            arguments(Provider::OpenAi, Variant::Full, true).join(" "),
            "serve --stdio --profile exposition --provider openai --allow-chatgpt eXposition"
        );
    }

    #[test]
    fn a_line_never_shows_what_is_in_it() {
        let line = Line::new(r#"{"op":"set_key","key":"SYNTHETIC-MARKER"}"#.into());
        assert!(!format!("{line:?}").contains("SYNTHETIC"));
        assert_eq!(serde_json::to_string(&line).unwrap().matches("SYNTHETIC-MARKER").count(), 1);
    }
}
