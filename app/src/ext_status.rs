//! What is known about the browser extension: which browsers said hello, and the
//! verdict the extension page draws from it. No I/O; time is handed in.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::updater::SemVer;

/// Settings key of the last-known record. Not part of `Settings`, so saving
/// settings leaves it alone and importing a file never writes it.
pub const STATE_KEY: &str = "extension_seen";

/// Browsers an extension may name in `hello`; anything else is [`UNKNOWN`].
pub const KNOWN_BROWSERS: [&str; 8] = [
    "firefox",
    "librewolf",
    "waterfox",
    "chrome",
    "edge",
    "brave",
    "vivaldi",
    "chromium",
];
pub const UNKNOWN: &str = "unknown";

/// A hello this recent means connected. The extension's watchdog alarm says
/// hello once a minute; two missed alarms and some slack are allowed.
pub const FRESH_WINDOW: Duration = Duration::from_secs(150);

/// How old the saved time may get before an unchanged version is written again.
const RESAVE_AFTER_SECS: i64 = 24 * 60 * 60;

pub fn browser_id(raw: Option<&str>) -> &'static str {
    let raw = raw.unwrap_or_default().trim();
    KNOWN_BROWSERS
        .into_iter()
        .find(|id| raw.eq_ignore_ascii_case(id))
        .unwrap_or(UNKNOWN)
}

/// The id a detected browser (`BrowserRegistrationStatus::name`) says hello with.
/// Zen and Floorp share Firefox's entry.
pub fn id_for_name(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    [
        ("librewolf", "librewolf"),
        ("waterfox", "waterfox"),
        ("firefox", "firefox"),
        ("edge", "edge"),
        ("brave", "brave"),
        ("vivaldi", "vivaldi"),
        ("chromium", "chromium"),
        ("chrome", "chrome"),
    ]
    .into_iter()
    .find(|(part, _)| name.contains(part))
    .map_or(UNKNOWN, |(_, id)| id)
}

/// A hello received since the app started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub at: Instant,
    /// Position among all hellos, to tell a new one from an old one.
    pub seq: u64,
}

/// What is saved for a browser: version and time, nothing else.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    pub version: String,
    pub at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub version: String,
    pub last_seen: i64,
    pub live: Option<Live>,
}

impl Record {
    /// Time since the last hello of this run.
    pub fn live_age(&self, now: Instant) -> Option<Duration> {
        self.live
            .as_ref()
            .map(|live| now.saturating_duration_since(live.at))
    }

    pub fn is_fresh(&self, now: Instant) -> bool {
        self.live_age(now).is_some_and(|age| age <= FRESH_WINDOW)
    }
}

#[derive(Default)]
pub struct Link {
    pub records: BTreeMap<&'static str, Record>,
    /// What the database holds.
    saved: BTreeMap<&'static str, Saved>,
    pub hellos: u64,
    /// Repaints the window after a hello, if it is visible.
    pub waker: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Link {
    pub fn from_saved(json: Option<&str>) -> Self {
        let stored: BTreeMap<String, Saved> = json
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let mut link = Self::default();
        for (key, saved) in stored {
            let id = browser_id(Some(&key));
            link.records.insert(
                id,
                Record {
                    version: saved.version.clone(),
                    last_seen: saved.at,
                    live: None,
                },
            );
            link.saved.insert(id, saved);
        }
        link
    }

    /// Records a hello. Returns the value to save when the saved one is out of date.
    pub fn note_hello(
        &mut self,
        browser: Option<&str>,
        version: Option<&str>,
        now: Instant,
        now_unix: i64,
    ) -> Option<String> {
        let id = browser_id(browser);
        self.hellos = self.hellos.saturating_add(1);
        let record = self.records.entry(id).or_default();
        if let Some(version) = version.map(str::trim).filter(|v| !v.is_empty()) {
            // A version is a short string; do not keep whatever else was sent.
            record.version = version.chars().take(32).collect();
        }
        record.last_seen = now_unix;
        record.live = Some(Live {
            at: now,
            seq: self.hellos,
        });
        let version = record.version.clone();
        if !needs_save(self.saved.get(id), &version, now_unix) {
            return None;
        }
        self.saved.insert(
            id,
            Saved {
                version,
                at: now_unix,
            },
        );
        serde_json::to_string(&self.saved).ok()
    }

    /// Whether `browser`, or a browser that does not name itself, said hello after `mark`.
    pub fn hello_after(&self, browser: &str, mark: u64) -> Option<&Record> {
        [browser_id(Some(browser)), UNKNOWN]
            .into_iter()
            .filter_map(|id| self.records.get(id))
            .find(|record| record.live.as_ref().is_some_and(|live| live.seq > mark))
    }
}

/// A new version, a day-old time or a clock that moved back.
pub fn needs_save(saved: Option<&Saved>, version: &str, now_unix: i64) -> bool {
    saved.is_none_or(|s| {
        s.version != version || now_unix < s.at || now_unix - s.at > RESAVE_AFTER_SECS
    })
}

pub fn is_outdated(extension: &str, app: &str) -> bool {
    matches!(
        (SemVer::parse(extension), SemVer::parse(app)),
        (Some(ext), Some(app)) if app.is_newer_than(&ext)
    )
}

/// State of one browser, or of the whole page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Connected,
    Outdated,
    /// The registration is missing or wrong, though the extension was seen there.
    Problem,
    /// Seen before, nothing within [`FRESH_WINDOW`].
    Waiting,
    /// Never seen.
    Setup,
}

pub fn browser_state(
    registration_ok: bool,
    record: Option<&Record>,
    app_version: &str,
    now: Instant,
) -> State {
    let Some(record) = record else {
        return State::Setup;
    };
    if !registration_ok {
        State::Problem
    } else if !record.is_fresh(now) {
        State::Waiting
    } else if is_outdated(&record.version, app_version) {
        State::Outdated
    } else {
        State::Connected
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    HostMissing,
    /// Index of the browser concerned, in the slice given to [`verdict`].
    Problem(usize),
    Outdated(Option<usize>),
    Connected,
    Waiting,
    Setup,
}

/// The page's verdict from each browser's state and that of the unnamed record.
pub fn verdict(host_exists: bool, browsers: &[State], unknown: State) -> Verdict {
    if !host_exists {
        return Verdict::HostMissing;
    }
    let first = |state| browsers.iter().position(|s| *s == state);
    if let Some(index) = first(State::Problem) {
        return Verdict::Problem(index);
    }
    let outdated = first(State::Outdated);
    if outdated.is_some() || unknown == State::Outdated {
        return Verdict::Outdated(outdated);
    }
    let any = |state| browsers.contains(&state) || unknown == state;
    if any(State::Connected) {
        Verdict::Connected
    } else if any(State::Waiting) {
        Verdict::Waiting
    } else {
        Verdict::Setup
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "0.4.3";

    fn seen(link: &mut Link, browser: Option<&str>, version: &str, at: Instant) -> Option<String> {
        link.note_hello(browser, Some(version), at, 1_000_000)
    }

    #[test]
    fn only_known_browser_ids_are_accepted() {
        assert_eq!(browser_id(Some("firefox")), "firefox");
        assert_eq!(browser_id(Some(" Brave ")), "brave");
        for odd in [None, Some(""), Some("netscape"), Some("chrome/../x")] {
            assert_eq!(browser_id(odd), UNKNOWN);
        }
        assert_eq!(id_for_name("Firefox / Zen / Floorp"), "firefox");
        assert_eq!(id_for_name("LibreWolf"), "librewolf");
        assert_eq!(id_for_name("Google Chrome"), "chrome");
        assert_eq!(id_for_name("Microsoft Edge"), "edge");
        assert_eq!(id_for_name("Chromium"), "chromium");
    }

    #[test]
    fn browser_state_follows_registration_age_and_version() {
        let start = Instant::now();
        let mut link = Link::default();
        seen(&mut link, Some("chrome"), APP, start);
        let record = link.records.get("chrome");
        let at = |secs| start + Duration::from_secs(secs);
        assert_eq!(browser_state(true, None, APP, at(0)), State::Setup);
        assert_eq!(browser_state(false, None, APP, at(0)), State::Setup);
        assert_eq!(browser_state(false, record, APP, at(0)), State::Problem);
        assert_eq!(browser_state(true, record, APP, at(0)), State::Connected);
        assert_eq!(browser_state(true, record, APP, at(150)), State::Connected);
        assert_eq!(browser_state(true, record, APP, at(151)), State::Waiting);
        assert_eq!(browser_state(true, record, "0.5.0", at(1)), State::Outdated);
        assert_eq!(browser_state(true, record, "0.4.2", at(1)), State::Connected);
    }

    #[test]
    fn saved_data_alone_is_never_connected_whatever_the_clock_says() {
        for at in [0, i64::MAX / 2] {
            let json = format!(r#"{{"edge":{{"version":"{APP}","at":{at}}}}}"#);
            let link = Link::from_saved(Some(&json));
            let record = link.records.get("edge");
            assert_eq!(
                browser_state(true, record, APP, Instant::now()),
                State::Waiting
            );
        }
        assert!(Link::from_saved(Some("not json")).records.is_empty());
    }

    #[test]
    fn verdict_takes_the_most_urgent_state() {
        use State as S;
        let cases = [
            (false, vec![S::Connected], S::Connected, Verdict::HostMissing),
            (true, vec![S::Connected, S::Problem], S::Setup, Verdict::Problem(1)),
            (true, vec![S::Connected, S::Outdated], S::Setup, Verdict::Outdated(Some(1))),
            (true, vec![S::Setup], S::Outdated, Verdict::Outdated(None)),
            (true, vec![S::Waiting, S::Connected], S::Setup, Verdict::Connected),
            (true, vec![S::Waiting], S::Connected, Verdict::Connected),
            (true, vec![S::Setup, S::Waiting], S::Setup, Verdict::Waiting),
            (true, vec![S::Setup], S::Waiting, Verdict::Waiting),
            (true, vec![S::Setup], S::Setup, Verdict::Setup),
            (true, vec![], S::Setup, Verdict::Setup),
        ];
        for (host, browsers, unknown, expected) in cases {
            assert_eq!(
                verdict(host, &browsers, unknown),
                expected,
                "{host} {browsers:?} {unknown:?}"
            );
        }
    }

    #[test]
    fn saving_happens_on_a_new_version_or_a_day_later() {
        let now = Instant::now();
        let mut link = Link::default();
        let first = link.note_hello(Some("firefox"), Some("0.4.2"), now, 1_000_000);
        assert!(first.is_some_and(|json| json.contains("0.4.2")));
        assert!(link
            .note_hello(Some("firefox"), Some("0.4.2"), now, 1_000_060)
            .is_none());
        assert!(link
            .note_hello(Some("firefox"), Some("0.4.2"), now, 1_000_000 + 86_400)
            .is_none());
        assert!(link
            .note_hello(Some("firefox"), Some("0.4.2"), now, 1_000_000 + 86_401)
            .is_some());
        assert!(link
            .note_hello(Some("firefox"), Some("0.4.3"), now, 1_000_000 + 86_402)
            .is_some());
        // The clock moved back.
        assert!(link
            .note_hello(Some("firefox"), Some("0.4.3"), now, 500)
            .is_some());
        // Reloaded, the same hello writes nothing.
        let json = link
            .note_hello(Some("nonsense"), None, now, 500)
            .expect("new record");
        let mut again = Link::from_saved(Some(&json));
        assert!(again
            .note_hello(Some("firefox"), Some("0.4.3"), now, 501)
            .is_none());
        assert!(again.note_hello(None, None, now, 501).is_none());
    }

    #[test]
    fn a_test_accepts_the_chosen_or_an_unnamed_browser() {
        let now = Instant::now();
        let mut link = Link::default();
        seen(&mut link, Some("chrome"), APP, now);
        let mark = link.hellos;
        assert!(link.hello_after("chrome", mark).is_none());
        seen(&mut link, Some("edge"), APP, now);
        assert!(link.hello_after("chrome", mark).is_none());
        seen(&mut link, None, APP, now);
        assert!(link.hello_after("chrome", mark).is_some());
        seen(&mut link, Some("chrome"), APP, now);
        assert!(link.hello_after("chrome", mark).is_some());
    }
}
