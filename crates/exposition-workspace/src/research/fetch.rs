//! Asks a public register about one number, when the researcher says so.
//!
//! Nothing but the number leaves this computer. It goes to one of three places that are
//! written down here, over a connection whose certificate Windows accepts, and nowhere
//! else: an answer that points somewhere else is not followed. A question that is no
//! longer wanted ends without a word.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use super::identifier::Identifier;
use super::records::{self, Provider, Record, Refusal};
use crate::server::hold;

const CROSSREF: &str = "https://api.crossref.org/works/";
const DATACITE: &str = "https://api.datacite.org/dois/";
const ARXIV: &str = "https://export.arxiv.org/api/query?max_results=1&id_list=";

/// For everything from the name of the server to the end of the answer. DataCite was seen
/// to take fifteen seconds.
const PATIENCE: Duration = Duration::from_secs(25);
/// Some papers have thousands of authors. No record is longer than this.
const LARGEST: u64 = 4 << 20;
/// arXiv wants one question at a time, and this long between two of them.
const ARXIV_PAUSE: Duration = Duration::from_millis(3100);
/// How long to leave a register alone that is busy and does not say how long.
const BUSY: Duration = Duration::from_secs(30);
/// Longer than this nobody is told to wait.
const LONGEST_WAIT: u64 = 3600;
/// So many questions are under way at most, with those that nobody waits for any more.
const AT_ONCE: usize = 4;
/// How often it is looked whether an answer is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// Why there is no record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nobody who was asked knows it.
    Unknown(Identifier),
    Refused(Provider, Refusal),
    /// With the seconds to wait.
    Busy(Provider, u64),
    Status(Provider, u16),
    Offline,
    TimedOut(Provider),
    TooLong(Provider),
    /// Windows does not trust the connection.
    Untrusted(Provider),
    /// The answer is not wanted any more.
    Stopped,
}

impl Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Unknown(what @ Identifier::Doi(_)) => write!(f, "Neither Crossref nor DataCite knows {what}."),
            Self::Unknown(what) => write!(f, "arXiv does not know {what}."),
            Self::Refused(provider, Refusal::Other(other)) => {
                write!(f, "{provider} answered about another work, {other}. Nothing was taken from it.")
            }
            Self::Refused(provider, Refusal::Malformed(why)) => {
                write!(f, "The answer of {provider} cannot be used: {why}.")
            }
            Self::Refused(provider, Refusal::Unknown) => write!(f, "{provider} does not know it."),
            Self::Busy(provider, seconds) => write!(f, "{provider} is busy. It can be asked again in {seconds} s."),
            Self::Status(provider, status) => write!(f, "{provider} has a problem ({status}). Try again later."),
            Self::Offline => f.write_str("There is no connection to the internet."),
            Self::TimedOut(provider) => write!(f, "{provider} did not answer in time."),
            Self::TooLong(provider) => write!(f, "The answer of {provider} is too long to be a record."),
            Self::Untrusted(provider) => {
                write!(f, "Windows does not trust the connection to {provider}, so nothing was asked.")
            }
            Self::Stopped => f.write_str("Stopped."),
        }
    }
}

pub struct Reply {
    pub status: u16,
    /// How many seconds it asks to be left alone.
    pub wait: Option<u64>,
    pub body: Vec<u8>,
}

/// What goes wrong before there is an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broken {
    Offline,
    TimedOut,
    TooLong,
    Untrusted,
}

/// How a question gets to a register. Tests have one that goes nowhere.
pub trait Wire: Send + Sync {
    fn get(&self, address: &str, accept: &str) -> Result<Reply, Broken>;
}

/// The real one.
struct Network(ureq::Agent);

impl Network {
    fn new() -> Self {
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent(concat!("eXposition/", env!("CARGO_PKG_VERSION"), " (interactive lookup of one record)"))
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_idle_connections(0)
            .timeout_global(Some(PATIENCE))
            .build();
        Self(config.new_agent())
    }
}

impl Wire for Network {
    fn get(&self, address: &str, accept: &str) -> Result<Reply, Broken> {
        let broken = |error: ureq::Error| match error {
            ureq::Error::Timeout(_) => Broken::TimedOut,
            ureq::Error::BodyExceedsLimit(_) => Broken::TooLong,
            ureq::Error::Tls(_) | ureq::Error::NativeTls(_) => Broken::Untrusted,
            _ => Broken::Offline,
        };
        let mut reply = self.0.get(address).header("Accept", accept).call().map_err(broken)?;
        let wait = reply.headers().get("retry-after").and_then(|wait| wait.to_str().ok()?.trim().parse().ok());
        let body = reply.body_mut().with_config().limit(LARGEST).read_to_vec().map_err(broken)?;
        Ok(Reply { status: reply.status().as_u16(), wait, body })
    }
}

/// The three registers. There is one of this for the application.
pub struct Registers {
    wire: Box<dyn Wire>,
    /// Tells every window when arXiv was asked last.
    turns: PathBuf,
    pause: Duration,
    /// What is asked for now. Whoever asks for the same waits for the same answer.
    asked: Mutex<HashSet<String>>,
    known: Mutex<HashMap<String, Arc<Record>>>,
    /// Until when a register is left alone.
    busy: Mutex<HashMap<&'static str, Instant>>,
}

/// One part of an address, however it was written.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(char::from(byte)),
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

impl Registers {
    /// `folder` is the one for what the application remembers.
    pub fn new(folder: &Path) -> Self {
        Self::by(Box::new(Network::new()), folder, ARXIV_PAUSE)
    }

    pub fn by(wire: Box<dyn Wire>, folder: &Path, pause: Duration) -> Self {
        let turns = folder.join("arxiv.turn");
        Self { wire, turns, pause, asked: Mutex::default(), known: Mutex::default(), busy: Mutex::default() }
    }

    /// Ask for a record. This waits for the network, so it is for a thread of its own.
    pub fn look_up(&self, what: &Identifier, stopped: &AtomicBool) -> Result<Arc<Record>, Fault> {
        let name = match what {
            // Capitals do not count in a DOI.
            Identifier::Doi(doi) => format!("doi {}", doi.to_ascii_lowercase()),
            Identifier::Arxiv(arxiv) => format!("arxiv {arxiv}"),
        };
        // One that nobody waits for any more may still be under way, and holds up no other.
        let _asked = loop {
            if stopped.load(Ordering::Relaxed) {
                return Err(Fault::Stopped);
            }
            let mut asked = hold(&self.asked);
            if let Some(record) = hold(&self.known).get(&name) {
                return Ok(record.clone());
            }
            if asked.len() < AT_ONCE && asked.insert(name.clone()) {
                break Asked { all: &self.asked, name: name.clone() };
            }
            drop(asked);
            std::thread::sleep(LOOK);
        };
        let record = match what {
            Identifier::Doi(doi) => self.by_doi(doi, stopped)?,
            Identifier::Arxiv(arxiv) => {
                let _alone = self.wait_for_arxiv(stopped)?;
                let body = self.ask(Provider::Arxiv, &format!("{ARXIV}{}", escaped(&arxiv.to_string())), stopped)?;
                let body = body.ok_or_else(|| Fault::Unknown(what.clone()))?;
                records::arxiv(arxiv, &body).map_err(|refusal| match refusal {
                    Refusal::Unknown => Fault::Unknown(what.clone()),
                    refusal => Fault::Refused(Provider::Arxiv, refusal),
                })?
            }
        };
        let record = Arc::new(record);
        hold(&self.known).insert(name, record.clone());
        Ok(record)
    }

    /// Crossref has most DOIs. DataCite has others, all of arXiv's among them.
    fn by_doi(&self, doi: &str, stopped: &AtomicBool) -> Result<Record, Fault> {
        let is_arxiv = doi.to_ascii_lowercase().starts_with("10.48550/");
        if !is_arxiv
            && let Some(body) = self.ask(Provider::Crossref, &format!("{CROSSREF}{}", escaped(doi)), stopped)?
        {
            return records::crossref(doi, &body).map_err(|refusal| Fault::Refused(Provider::Crossref, refusal));
        }
        match self.ask(Provider::DataCite, &format!("{DATACITE}{}", escaped(doi)), stopped)? {
            Some(body) => records::datacite(doi, &body).map_err(|refusal| Fault::Refused(Provider::DataCite, refusal)),
            None => Err(Fault::Unknown(Identifier::Doi(doi.to_owned()))),
        }
    }

    /// The answer, or nothing if the register has no such record.
    fn ask(&self, provider: Provider, address: &str, stopped: &AtomicBool) -> Result<Option<Vec<u8>>, Fault> {
        debug_assert!([CROSSREF, DATACITE, ARXIV].iter().any(|known| address.starts_with(known)));
        if stopped.load(Ordering::Relaxed) {
            return Err(Fault::Stopped);
        }
        let name = match provider {
            Provider::Crossref => "crossref",
            Provider::DataCite => "datacite",
            Provider::Arxiv => "arxiv",
        };
        let until = hold(&self.busy).get(name).and_then(|until| until.checked_duration_since(Instant::now()));
        if let Some(rest) = until.filter(|rest| !rest.is_zero()) {
            return Err(Fault::Busy(provider, rest.as_secs() + 1));
        }
        let accept = if provider == Provider::Arxiv { "application/atom+xml" } else { "application/json" };
        let reply = self.wire.get(address, accept).map_err(|broken| match broken {
            Broken::Offline => Fault::Offline,
            Broken::TimedOut => Fault::TimedOut(provider),
            Broken::TooLong => Fault::TooLong(provider),
            Broken::Untrusted => Fault::Untrusted(provider),
        })?;
        if stopped.load(Ordering::Relaxed) {
            return Err(Fault::Stopped);
        }
        match reply.status {
            200 => Ok(Some(reply.body)),
            404 | 410 => Ok(None),
            429 | 503 => {
                let seconds = reply.wait.unwrap_or(BUSY.as_secs()).clamp(1, LONGEST_WAIT);
                hold(&self.busy).insert(name, Instant::now() + Duration::from_secs(seconds));
                Err(Fault::Busy(provider, seconds))
            }
            status => Err(Fault::Status(provider, status)),
        }
    }

    /// Wait until arXiv may be asked. No other window asks it until this is let go of.
    fn wait_for_arxiv(&self, stopped: &AtomicBool) -> Result<Option<Turn>, Fault> {
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&self.turns);
        // Without the file this window still keeps to it by itself.
        let Ok(mut file) = file else {
            std::thread::sleep(self.pause);
            return Ok(None);
        };
        loop {
            if stopped.load(Ordering::Relaxed) {
                return Err(Fault::Stopped);
            }
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) => std::thread::sleep(LOOK),
                Err(TryLockError::Error(_)) => {
                    std::thread::sleep(self.pause);
                    return Ok(None);
                }
            }
        }
        let mut said = String::new();
        let last: Option<u64> = file.read_to_string(&mut said).ok().and_then(|_| said.trim().parse().ok());
        loop {
            // A clock that was set back must not make anyone wait for years.
            let passed = last.and_then(|last| now().checked_sub(last)).map(Duration::from_millis);
            if passed.is_none_or(|passed| passed >= self.pause) {
                return Ok(Some(Turn(file)));
            }
            if stopped.load(Ordering::Relaxed) {
                return Err(Fault::Stopped);
            }
            std::thread::sleep(LOOK);
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// Something that is asked for, until there is an answer.
struct Asked<'a> {
    all: &'a Mutex<HashSet<String>>,
    name: String,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        hold(self.all).remove(&self.name);
    }
}

/// The right to ask arXiv. When it ends, the time is written down for whoever is next.
struct Turn(File);

impl Drop for Turn {
    fn drop(&mut self) {
        let file = &mut self.0;
        let _ = file.set_len(0).and_then(|()| file.seek(SeekFrom::Start(0))).and_then(|_| write!(file, "{}", now()));
        let _ = file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers with what it was given, and keeps what it was asked.
    type Given = Result<(u16, Option<u64>, String), Broken>;

    #[derive(Clone, Default)]
    struct Made {
        replies: Arc<Mutex<Vec<Given>>>,
        asked: Arc<Mutex<Vec<(String, Instant)>>>,
    }

    impl Wire for Made {
        fn get(&self, address: &str, _: &str) -> Result<Reply, Broken> {
            hold(&self.asked).push((address.to_owned(), Instant::now()));
            let (status, wait, body) = hold(&self.replies).remove(0)?;
            Ok(Reply { status, wait, body: body.into_bytes() })
        }
    }

    struct Desk {
        registers: Registers,
        made: Made,
        folder: tempfile::TempDir,
    }

    fn desk(replies: Vec<Given>) -> Desk {
        let made = Made { replies: Arc::new(Mutex::new(replies)), ..Made::default() };
        let folder = tempfile::tempdir().unwrap();
        let registers = Registers::by(Box::new(made.clone()), folder.path(), Duration::from_millis(300));
        Desk { registers, made, folder }
    }

    impl Desk {
        fn look_up(&self, text: &str) -> Result<Arc<Record>, Fault> {
            self.registers.look_up(&Identifier::parse(text).unwrap(), &AtomicBool::new(false))
        }

        fn asked(&self) -> Vec<String> {
            hold(&self.made.asked).iter().map(|(address, _)| address.clone()).collect()
        }
    }

    fn found(body: &str) -> Given {
        Ok((200, None, body.to_owned()))
    }

    const NASH: &str = r#"{"message":{"DOI":"10.1073/PNAS.36.1.48","type":"journal-article","title":["Points"]}}"#;

    fn atom(id: &str) -> String {
        format!(
            "<feed xmlns=\"http://www.w3.org/2005/Atom\"><entry><id>http://arxiv.org/abs/{id}</id><title>One</title></entry></feed>"
        )
    }

    #[test]
    fn only_the_number_is_sent_and_it_is_one_part_of_the_address() {
        let desk = desk(vec![found(NASH)]);
        let record = desk.look_up("https://doi.org/10.1073/pnas.36.1.48").unwrap();
        assert_eq!(record.doi.as_deref(), Some("10.1073/PNAS.36.1.48"));
        // The second time it is known, whatever its capitals are.
        desk.look_up("10.1073/PNAS.36.1.48").unwrap();
        assert_eq!(desk.asked(), ["https://api.crossref.org/works/10.1073%2Fpnas.36.1.48"]);
        assert_eq!(escaped("a/b?c#d%e&f=ü"), "a%2Fb%3Fc%23d%25e%26f%3D%C3%BC");
    }

    #[test]
    fn datacite_is_asked_only_about_what_crossref_does_not_have() {
        let made = r#"{"data":{"attributes":{"doi":"10.5281/zenodo.1","titles":[{"title":"Data"}]}}}"#;
        let one = desk(vec![Ok((404, None, String::new())), found(made)]);
        assert_eq!(one.look_up("10.5281/zenodo.1").unwrap().provider, Provider::DataCite);
        assert_eq!(one.asked().len(), 2);
        let none = desk(vec![Ok((404, None, String::new())), Ok((404, None, String::new()))]);
        assert_eq!(
            none.look_up("10.5281/none").unwrap_err().to_string(),
            "Neither Crossref nor DataCite knows DOI 10.5281/none."
        );
        // A problem is not an answer, and nobody else is asked for it.
        let broken = desk(vec![Ok((500, None, String::new()))]);
        assert_eq!(broken.look_up("10.5281/zenodo.1"), Err(Fault::Status(Provider::Crossref, 500)));
        let moved = desk(vec![Ok((302, None, String::new()))]);
        assert_eq!(moved.look_up("10.5281/zenodo.1"), Err(Fault::Status(Provider::Crossref, 302)));
        assert_eq!(moved.asked().len(), 1);
    }

    #[test]
    fn a_register_that_is_busy_is_left_alone() {
        let desk = desk(vec![Ok((429, Some(7), String::new())), found(&atom("1706.03762v7"))]);
        assert_eq!(desk.look_up("10.1073/x"), Err(Fault::Busy(Provider::Crossref, 7)));
        assert!(matches!(desk.look_up("10.1073/x"), Err(Fault::Busy(Provider::Crossref, 1..=7))));
        assert_eq!(desk.asked().len(), 1);
        // Another one is not.
        assert!(desk.look_up("1706.03762").is_ok());
    }

    #[test]
    fn arxiv_is_asked_one_after_the_other_with_a_pause_in_every_window() {
        let one = desk(vec![found(&atom("1706.03762v7")), found(&atom("math/0211159v1"))]);
        // Another window has the same folder.
        let other = Registers::by(Box::new(one.made.clone()), one.folder.path(), Duration::from_millis(300));
        one.look_up("1706.03762").unwrap();
        other.look_up(&Identifier::parse("math/0211159v1").unwrap(), &AtomicBool::new(false)).unwrap();
        let asked = hold(&one.made.asked);
        assert!(asked[1].1 - asked[0].1 >= Duration::from_millis(290));
        assert!(asked[1].0.ends_with("&id_list=math%2F0211159v1"));
    }

    #[test]
    fn what_is_not_wanted_any_more_asks_nobody() {
        let desk = desk(vec![found(&atom("1706.03762v7"))]);
        desk.look_up("1706.03762").unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            stop.store(true, Ordering::Relaxed);
        });
        // It is waiting for its turn when it is stopped.
        let answer = desk.registers.look_up(&Identifier::parse("1706.03763").unwrap(), &stopped);
        stopper.join().unwrap();
        assert_eq!((answer.unwrap_err(), desk.asked().len()), (Fault::Stopped, 1));
    }

    /// A register that takes its time.
    struct Slow(Made);

    impl Wire for Slow {
        fn get(&self, address: &str, accept: &str) -> Result<Reply, Broken> {
            let reply = self.0.get(address, accept);
            std::thread::sleep(Duration::from_millis(if address.starts_with(CROSSREF) { 1500 } else { 0 }));
            reply
        }
    }

    #[test]
    fn a_question_that_was_given_up_holds_up_no_other_one() {
        let made =
            Made { replies: Arc::new(Mutex::new(vec![found(NASH), found(&atom("1706.03762v7"))])), ..Made::default() };
        let folder = tempfile::tempdir().unwrap();
        let registers = Registers::by(Box::new(Slow(made.clone())), folder.path(), Duration::from_millis(10));
        let ask = |text: &str| registers.look_up(&Identifier::parse(text).unwrap(), &AtomicBool::new(false));
        std::thread::scope(|scope| {
            let slow = scope.spawn(|| ask("10.1073/pnas.36.1.48"));
            while hold(&made.asked).is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
            let begun = Instant::now();
            // The same is not asked twice, and the other does not wait.
            let same = scope.spawn(|| ask("10.1073/PNAS.36.1.48"));
            assert!(ask("1706.03762").is_ok());
            assert!(begun.elapsed() < Duration::from_millis(1200), "{:?}", begun.elapsed());
            assert_eq!(slow.join().unwrap(), same.join().unwrap());
        });
        assert_eq!(hold(&made.asked).len(), 2);
    }

    #[test]
    fn what_goes_wrong_is_said_and_not_kept() {
        for (broken, fault) in [
            (Broken::Offline, Fault::Offline),
            (Broken::TimedOut, Fault::TimedOut(Provider::Crossref)),
            (Broken::TooLong, Fault::TooLong(Provider::Crossref)),
            (Broken::Untrusted, Fault::Untrusted(Provider::Crossref)),
        ] {
            let desk = desk(vec![Err(broken), found(NASH)]);
            assert_eq!(desk.look_up("10.1073/pnas.36.1.48"), Err(fault));
            assert!(desk.look_up("10.1073/pnas.36.1.48").is_ok());
        }
        let wrong = desk(vec![found(&NASH.replace("36.1", "37.1")), found("<html>")]);
        let said = |desk: &Desk| desk.look_up("10.1073/pnas.36.1.48").unwrap_err().to_string();
        assert_eq!(
            said(&wrong),
            "Crossref answered about another work, 10.1073/PNAS.37.1.48. Nothing was taken from it."
        );
        assert_eq!(said(&wrong), "The answer of Crossref cannot be used: it is not in the format of the register.");
    }
}
