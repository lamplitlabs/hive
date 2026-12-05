//! "Is there a newer Hive?" (TASK-087). The runner and the console each ask
//! when they start and once an hour after that: [`tend_update_check`] reads
//! the JSON document `update.latest_url` names - Hive's own releases unless
//! the owner pointed it elsewhere - at most once every
//! `hive_cli::update::CHECK_HOURS`, and sooner when the program asking
//! started after the last read or the setting changed. What it found is kept
//! in the `meta` row `update`; `hive version` and the hub's banner read it
//! from there. One row serves both programs, so two that start together
//! read once. With the setting `off` there is no request at all. Nothing is
//! downloaded or installed: the look only says that a release exists;
//! `hive update` and the console install it (release_update.rs). A GitHub
//! API address a private repository refuses is read again through `gh api`.

use hive_cli::update::{
    CHECK_HOURS, LATEST_URL_SETTING, META_KEY, RETRY_MINUTES, START_GAP_MINUTES, UpdateState,
    notice, parse_release, release_source,
};
use serde_json::Value;

/// Fetches the release document: the URL in, the parsed JSON (or why not) out.
pub(crate) type Fetch = fn(&str) -> Result<Value, String>;

/// Whether the look may fall back to `gh api`, and so to the account gh
/// is signed in with, when the plain request fails: only for an address
/// the owner stored (a private fork answers 404 without an account). The
/// address nobody chose, Hive's own public releases, is read without an
/// account or not at all, so the look a fresh install makes by itself
/// names no one.
pub(crate) fn may_use_account(s: &hive_store::Store) -> bool {
    !hive_cli::update::chosen_source(s).is_empty()
}

/// The fetcher: HTTP, and for an address the owner stored also `gh api`
/// (release_update.rs).
#[cfg(not(test))]
fn fetcher(s: &hive_store::Store) -> Option<Fetch> {
    Some(if may_use_account(s) {
        crate::release_update::fetch_json
    } else {
        crate::release_update::fetch_json_anonymous
    })
}

// The setting names Hive's own releases by default, so every test's daemon
// pass would ask GitHub. Under test nothing is read unless a test put a
// fetcher in for its own store (by the store's home): the stores of other
// tests, whatever their settings, never reach the network or another
// test's fake.
#[cfg(test)]
static FETCH: std::sync::Mutex<Vec<(String, Fetch)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn fetcher(s: &hive_store::Store) -> Option<Fetch> {
    FETCH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(home, _)| *home == s.home)
        .map(|(_, f)| *f)
}

/// Takes the fetcher out again that [`set_fetch`] put in, when dropped.
#[cfg(test)]
pub(crate) struct FetchGuard(String, Fetch);

#[cfg(test)]
impl Drop for FetchGuard {
    fn drop(&mut self) {
        let mut all = FETCH.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = all
            .iter()
            .rposition(|(home, f)| *home == self.0 && std::ptr::fn_addr_eq(*f, self.1))
        {
            all.remove(i);
        }
    }
}

/// The looks of store `s` read from `f` until the guard is dropped.
#[cfg(test)]
pub(crate) fn set_fetch(s: &hive_store::Store, f: Fetch) -> FetchGuard {
    FETCH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((s.home.clone(), f));
    FetchGuard(s.home.clone(), f)
}

/// Whether a look is due at `now` for `url`, given what the last one left.
/// `started` is when the program asking started: it looks at once unless
/// one was made since [`START_GAP_MINUTES`] before that (empty: only the
/// hour counts).
pub(crate) fn due(state: Option<&UpdateState>, url: &str, now: &str, started: &str) -> bool {
    let Some(st) = state else {
        return true;
    };
    if st.source != url || st.checked_at.is_empty() {
        return true;
    }
    if crate::util::plus_hours(&st.checked_at, CHECK_HOURS).as_str() <= now {
        return true;
    }
    // A read that failed is tried again sooner than a good one.
    if !st.error.is_empty()
        && crate::util::plus_minutes(&st.checked_at, RETRY_MINUTES).as_str() <= now
    {
        return true;
    }
    !started.is_empty()
        && crate::util::plus_minutes(&st.checked_at, START_GAP_MINUTES).as_str() < started
}

/// One look: reads the release document when due, keeps what it found, and
/// returns the lines for the log of the program that asked - one when a
/// newer release first shows up, one when a read fails for a new reason.
/// `started` is when that program started ([`due`]).
pub(crate) fn tend_update_check(
    s: &hive_store::Store,
    now: &str,
    running: &str,
    started: &str,
) -> Vec<String> {
    let url = release_source(s);
    if url.is_empty() {
        return Vec::new();
    }
    let Some(fetch) = fetcher(s) else {
        return Vec::new();
    };
    let before = match s.meta(META_KEY) {
        Ok((raw, true)) => UpdateState::from_json(&raw),
        _ => None,
    };
    if !due(before.as_ref(), &url, now, started) {
        return Vec::new();
    }
    let mut next = UpdateState {
        checked_at: now.to_string(),
        source: url.clone(),
        ..UpdateState::default()
    };
    // A failed read keeps the release the last good one named, so a flaky
    // network does not hide a notice the owner already has.
    if let Some(b) = before.as_ref().filter(|b| b.source == url) {
        next.latest = b.latest.clone();
        next.url = b.url.clone();
    }
    match fetch(&url).and_then(|doc| parse_release(&doc)) {
        Ok(r) => {
            next.latest = r.version;
            next.url = r.url;
        }
        Err(e) => next.error = e,
    }
    let _ = s.set_meta(META_KEY, &serde_json::to_string(&next).unwrap_or_default());
    let mut lines = Vec::new();
    let known = before
        .as_ref()
        .filter(|b| b.source == url)
        .map(|b| b.latest.as_str())
        .unwrap_or("");
    if next.latest != known
        && let Some(line) = notice(running, &next)
    {
        lines.push(format!("update check: {line}"));
    }
    if !next.error.is_empty() && before.as_ref().is_none_or(|b| b.error != next.error) {
        lines.push(format!(
            "update check: could not read {LATEST_URL_SETTING}: {}",
            next.error
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{TEST_NOW, new_store};
    use hive_cli::update::PROJECT_RELEASES_URL;
    use serde_json::json;

    fn github(url: &str) -> Result<Value, String> {
        assert!(url.starts_with("https://"), "{url}");
        Ok(json!({"tag_name": "v0.2.0", "html_url": "https://github.com/o/r/releases/tag/v0.2.0"}))
    }

    fn down(_: &str) -> Result<Value, String> {
        Err("connection refused".into())
    }

    /// What the last look left; each test has a store of its own, so the
    /// time of the last read says whether a call read anything.
    fn stored(s: &hive_store::Store) -> UpdateState {
        UpdateState::from_json(&s.meta(META_KEY).unwrap().0).unwrap()
    }

    /// A store as a fresh install has it: `new_store` turns the look off for
    /// every other test, and this takes that row out again.
    fn fresh_install() -> crate::test_helpers::TestStore {
        let s = new_store();
        s.conn()
            .unwrap()
            .execute("DELETE FROM settings WHERE name = ?", [LATEST_URL_SETTING])
            .unwrap();
        s
    }

    fn at(minutes: f64) -> String {
        crate::util::plus_minutes(TEST_NOW, minutes)
    }

    const NEWER: &str = "update check: A newer Hive is available: v0.2.0 (running v0.1.0) - https://github.com/o/r/releases/tag/v0.2.0";

    #[test]
    fn due_once_an_hour_at_a_start_and_when_the_url_changes() {
        let st = UpdateState {
            checked_at: "2026-09-06T10:00:00Z".into(),
            source: "https://a.test/x".into(),
            ..UpdateState::default()
        };
        let a = "https://a.test/x";
        assert!(due(None, a, TEST_NOW, ""));
        // An hour between two looks of a program that keeps running.
        assert!(!due(Some(&st), a, "2026-09-06T10:59:59Z", ""));
        assert!(due(Some(&st), a, "2026-09-06T11:00:00Z", ""));
        // A changed address is read at once.
        assert!(due(
            Some(&st),
            "https://b.test/y",
            "2026-09-06T10:00:01Z",
            ""
        ));
        // A program that started after the last look reads at once...
        assert!(due(
            Some(&st),
            a,
            "2026-09-06T10:20:01Z",
            "2026-09-06T10:20:00Z"
        ));
        // ...unless another program looked in the minutes before it started
        // (the runner and the console start together)...
        assert!(!due(
            Some(&st),
            a,
            "2026-09-06T10:04:01Z",
            "2026-09-06T10:04:00Z"
        ));
        assert!(!due(
            Some(&st),
            a,
            "2026-09-06T10:05:00Z",
            "2026-09-06T10:05:00Z"
        ));
        assert!(due(
            Some(&st),
            a,
            "2026-09-06T10:05:02Z",
            "2026-09-06T10:05:01Z"
        ));
        // ...and once it has looked, its start asks for nothing more.
        assert!(!due(
            Some(&st),
            a,
            "2026-09-06T10:30:00Z",
            "2026-09-06T09:00:00Z"
        ));
        // A read that failed is tried again ten minutes later, not an hour.
        let failed = UpdateState {
            error: "connection refused".into(),
            ..st.clone()
        };
        assert!(!due(Some(&failed), a, "2026-09-06T10:09:59Z", ""));
        assert!(due(Some(&failed), a, "2026-09-06T10:10:00Z", ""));
    }

    #[test]
    fn a_fresh_install_looks_at_hives_own_releases_when_it_starts_and_every_hour() {
        let s = fresh_install();
        let _fetch = set_fetch(&s, github);
        // Nobody set anything: the first look of a program that just
        // started reads Hive's own releases and says what it found.
        let lines = tend_update_check(&s, TEST_NOW, "v0.1.0", TEST_NOW);
        assert_eq!(lines, vec![NEWER.to_string()]);
        let st = stored(&s);
        assert_eq!(
            (
                st.checked_at.as_str(),
                st.source.as_str(),
                st.latest.as_str()
            ),
            (TEST_NOW, PROJECT_RELEASES_URL, "v0.2.0")
        );
        assert_eq!(
            hive_cli::update::notice("v0.1.0", &hive_cli::update::stored_state(&s).unwrap())
                .unwrap(),
            "A newer Hive is available: v0.2.0 (running v0.1.0) - https://github.com/o/r/releases/tag/v0.2.0"
        );

        // Inside the hour the same program reads nothing, however often
        // its pass comes round.
        for minutes in [1.0, 30.0, 59.0] {
            assert!(tend_update_check(&s, &at(minutes), "v0.1.0", TEST_NOW).is_empty());
            assert_eq!(stored(&s).checked_at, TEST_NOW, "read at {minutes} min");
        }
        // An hour on it reads again; the same release is not announced twice.
        assert!(tend_update_check(&s, &at(60.0), "v0.1.0", TEST_NOW).is_empty());
        assert_eq!(stored(&s).checked_at, at(60.0));

        // A program that starts twenty minutes later (Hive restarted) reads
        // at once, and one that starts a minute after that does not.
        assert!(tend_update_check(&s, &at(80.0), "v0.1.0", &at(80.0)).is_empty());
        assert_eq!(stored(&s).checked_at, at(80.0));
        assert!(tend_update_check(&s, &at(81.0), "v0.1.0", &at(81.0)).is_empty());
        assert_eq!(stored(&s).checked_at, at(80.0));
    }

    #[test]
    fn off_stops_the_look_and_hides_what_the_store_holds() {
        let s = fresh_install();
        let _fetch = set_fetch(&s, github);
        for off in ["off", ""] {
            s.set_setting("human", LATEST_URL_SETTING, off).unwrap();
            assert_eq!(s.setting(LATEST_URL_SETTING, ""), "off");
            assert!(tend_update_check(&s, TEST_NOW, "v0.1.0", TEST_NOW).is_empty());
        }
        assert!(!s.meta(META_KEY).unwrap().1, "off made a request");

        // A row an earlier Hive stored empty is off too.
        s.conn()
            .unwrap()
            .execute(
                "UPDATE settings SET value = '' WHERE name = ?",
                [LATEST_URL_SETTING],
            )
            .unwrap();
        assert!(tend_update_check(&s, TEST_NOW, "v0.1.0", TEST_NOW).is_empty());
        assert!(!s.meta(META_KEY).unwrap().1, "an empty row made a request");

        // On again it reads at once; off again hides the notice kept.
        let url = "https://api.github.com/repos/o/r/releases/latest";
        s.set_setting("human", LATEST_URL_SETTING, url).unwrap();
        assert_eq!(
            tend_update_check(&s, TEST_NOW, "v0.1.0", ""),
            vec![NEWER.to_string()]
        );
        assert_eq!(stored(&s).source, url);
        s.set_setting("human", LATEST_URL_SETTING, "off").unwrap();
        assert!(hive_cli::update::stored_state(&s).is_none());
    }

    #[test]
    fn a_failed_read_keeps_the_last_release_and_is_said_once() {
        let s = new_store();
        let url = "https://example.test/latest.json";
        s.set_setting("human", LATEST_URL_SETTING, url).unwrap();
        {
            let _good = set_fetch(&s, github);
            tend_update_check(&s, TEST_NOW, "v0.1.0", "");
        }
        let _down = set_fetch(&s, down);
        let lines = tend_update_check(&s, "2026-09-08T10:00:00Z", "v0.1.0", "");
        assert_eq!(
            lines,
            vec![format!(
                "update check: could not read {LATEST_URL_SETTING}: connection refused"
            )]
        );
        let st = stored(&s);
        assert_eq!(
            (st.latest.as_str(), st.error.as_str()),
            ("v0.2.0", "connection refused")
        );
        // It is tried again ten minutes later; the same failure is not
        // said again.
        assert!(tend_update_check(&s, "2026-09-08T10:09:00Z", "v0.1.0", "").is_empty());
        assert_eq!(stored(&s).checked_at, "2026-09-08T10:00:00Z");
        assert!(tend_update_check(&s, "2026-09-08T10:10:00Z", "v0.1.0", "").is_empty());
        assert_eq!(stored(&s).checked_at, "2026-09-08T10:10:00Z");
    }

    /// The look a fresh install makes by itself uses no account; an address
    /// the owner stored may be read through gh, as a private fork needs.
    #[test]
    fn only_an_address_the_owner_stored_may_be_read_with_an_account() {
        let s = fresh_install();
        assert_eq!(release_source(&s), PROJECT_RELEASES_URL);
        assert!(!may_use_account(&s), "the default must stay anonymous");
        // The same address, stored by the owner, is the owner's choice.
        s.set_setting("human", LATEST_URL_SETTING, PROJECT_RELEASES_URL)
            .unwrap();
        assert!(may_use_account(&s));
        s.set_setting("human", LATEST_URL_SETTING, "off").unwrap();
        assert!(!may_use_account(&s));
    }

    /// The stores of every other test in this crate have the look off, and
    /// a store no test put a fetcher in for reads nothing even with it on:
    /// a daemon's pass in a test never reaches the network.
    #[test]
    fn a_store_no_test_put_a_fetcher_in_for_reads_nothing() {
        let s = new_store();
        assert_eq!(s.setting(LATEST_URL_SETTING, ""), "off");
        let s = fresh_install();
        assert_eq!(s.setting(LATEST_URL_SETTING, ""), PROJECT_RELEASES_URL);
        // Another store's fetcher is not this one's.
        let other = fresh_install();
        let _fetch = set_fetch(&other, github);
        assert!(tend_update_check(&s, TEST_NOW, "v0.1.0", TEST_NOW).is_empty());
        assert!(!s.meta(META_KEY).unwrap().1);
        assert_eq!(
            tend_update_check(&other, TEST_NOW, "v0.1.0", TEST_NOW),
            vec![NEWER.to_string()]
        );
        // And it is gone with its guard.
        drop(_fetch);
        assert!(fetcher(&other).is_none());
    }
}
