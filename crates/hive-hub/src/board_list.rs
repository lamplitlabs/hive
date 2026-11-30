//! A project's Board lists, what is live by default and the finished rows a
//! page at a time: `GET /api/v1/projects/<slug>/threads`, `.../suggestions`
//! and `.../claims` (TASK-205, after the tasks list in `task_list.rs`).
//!
//! A busy project piles up thousands of closed threads, settled suggestions
//! and claims that ran out; the console refreshes these lists every 30 s,
//! so each answers with the live rows unless the owner asks for the others.
//!
//! # `threads`
//!
//! Query, every part optional:
//!
//! - `status=`: `open` (the default), `stale` (open, but nobody posted for
//!   `stale_days`), `closed` (a post resolved it) or `all`.
//! - `in=AREA`: only the threads of that board area.
//! - `q=TEXT`: only the threads whose key or summary contains the text,
//!   whatever its case.
//! - `limit=N`: at most N rows, 1 to 200. Absent: every row.
//! - `before=CURSOR`: only the rows after the one the cursor names. A cursor
//!   is `<last>~<key>`: the `next_before` of an earlier answer, sent back
//!   unchanged.
//!
//! Order: the last post's time descending, then the key descending.
//!
//! ```json
//! {"threads": [...], "counts": {"open": 37, "stale": 1873, "closed": 4461},
//!  "total": 4461, "has_more": true, "next_before": "2026-11-20T08:00:00Z~api/limits",
//!  "areas": ["api", "evolution"], "stale_days": 30}
//! ```
//!
//! `counts` and `areas` (every area with a thread, sorted) are the whole project, whatever `status`, `in`, `q`, `limit` and
//! `before` asked; `total` is how many rows the status, area and text match
//! before the page is cut.
//!
//! # `suggestions`
//!
//! - `status=`: `live` (the default: `eligible` and `needs votes`, the two
//!   a vote or the planner still moves - the same pair the tally treats as
//!   open), `finished` (every other status: `carded`, `built`, `tried`,
//!   `rejected`, `expired`, `closed`), `all`, or one status word.
//! - `limit`, `before` as above; the cursor is `<date>~<id>`.
//!
//! The live ones come whole and in rank order, as the board ranks them
//! (status, score, then the oldest first), so `limit` and `before` are
//! refused with them. Every other scope reads newest first: the date
//! descending, then the id descending.
//!
//! ```json
//! {"suggestions": [...], "counts": {"eligible": 64, "needs votes": 3, "built": 179, ...},
//!  "live": 67, "finished": 1405, "total": 1405, "has_more": true, "next_before": "..."}
//! ```
//!
//! # `claims`
//!
//! The claims that ran out (`status=stale`, the only scope): newest expiry
//! first, then the id descending, with `limit` and a `<expires>~<id>`
//! cursor. The overview carries the 20 newest and `claims_expired`.
//!
//! ```json
//! {"claims": [...], "total": 939, "has_more": true, "next_before": "..."}
//! ```
//!
//! A bad `status`, `limit` or `before` is a 400 with `error`, `why` and
//! `fix`, like every route of the hub.

use crate::board::{BoardData, JsonMap, str_value};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The most rows one page holds.
pub const BOARD_LIST_MAX_LIMIT: usize = 200;
/// The suggestion statuses a vote or the planner still moves.
pub const LIVE_SUGGESTIONS: [&str; 2] = ["eligible", "needs votes"];
/// The thread statuses, in the order the counts name them.
pub const THREAD_STATUSES: [&str; 3] = ["open", "stale", "closed"];
/// How many stale claims the overview carries.
pub const OVERVIEW_STALE_CLAIMS: usize = 20;
/// How many open threads the overview carries.
pub const OVERVIEW_OPEN_THREADS: usize = 5;

/// A refused query: what the 400 says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bad {
    pub what: String,
    pub why: String,
    pub fix: String,
}

fn bad(what: &str, why: &str, fix: &str) -> Bad {
    Bad {
        what: what.into(),
        why: why.into(),
        fix: fix.into(),
    }
}

/// The row a cursor names: its time and its key or id.
type Cursor = (String, String);

/// A page of a list: at most `limit` rows (0 for all) after `before`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    limit: usize,
    before: Option<Cursor>,
}

/// One request for a Board list, its query checked.
#[derive(Debug, Clone)]
pub(crate) enum Ask {
    Threads {
        statuses: Vec<&'static str>,
        area: String,
        words: String,
        page: Page,
    },
    Suggestions {
        scope: SuggestionScope,
        page: Page,
    },
    Claims {
        page: Page,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SuggestionScope {
    Live,
    Finished,
    All,
    One(String),
}

impl SuggestionScope {
    fn holds(&self, status: &str) -> bool {
        let live = LIVE_SUGGESTIONS.contains(&status);
        match self {
            SuggestionScope::Live => live,
            SuggestionScope::Finished => !live,
            SuggestionScope::All => true,
            SuggestionScope::One(one) => one == status,
        }
    }
}

/// The query of a Board list route, checked: `Ok(None)` for a route this
/// module does not answer.
pub(crate) fn ask(route: &str, query: impl Fn(&str) -> String) -> Result<Option<Ask>, Bad> {
    let ask = match route {
        "threads" => {
            let status = query("status");
            let statuses: Vec<&'static str> = match status.as_str() {
                "" | "open" => vec!["open"],
                "stale" => vec!["stale"],
                "closed" => vec!["closed"],
                "all" => THREAD_STATUSES.to_vec(),
                _ => {
                    return Err(bad(
                        "Invalid thread status",
                        "status must be open, stale, closed or all.",
                        "Leave status out for the open threads, or send stale, closed or all.",
                    ));
                }
            };
            Ask::Threads {
                statuses,
                area: query("in").trim().to_string(),
                words: query("q").trim().to_lowercase(),
                page: page(&query, "<last>~<key>")?,
            }
        }
        "suggestions" => {
            let status = query("status");
            let scope = match status.trim() {
                "" | "live" => SuggestionScope::Live,
                "finished" => SuggestionScope::Finished,
                "all" => SuggestionScope::All,
                one if one
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == ' ' || c == ':') =>
                {
                    SuggestionScope::One(one.to_string())
                }
                _ => {
                    return Err(bad(
                        "Invalid suggestion status",
                        "status must be live, finished, all or one suggestion status.",
                        "Leave status out for the live suggestions, or send finished, all, or a status such as built.",
                    ));
                }
            };
            let page = page(&query, "<date>~<id>")?;
            if scope == SuggestionScope::Live && (page.limit > 0 || page.before.is_some()) {
                return Err(bad(
                    "Invalid limit",
                    "The live suggestions come whole, in rank order; only the finished ones come a page at a time.",
                    "Leave limit and before out, or ask for status=finished.",
                ));
            }
            Ask::Suggestions { scope, page }
        }
        "claims" => {
            let status = query("status");
            if !status.is_empty() && status != "stale" {
                return Err(bad(
                    "Invalid claim status",
                    "Only the claims that ran out are listed here; the live ones are on the overview.",
                    "Leave status out, or send status=stale.",
                ));
            }
            Ask::Claims {
                page: page(&query, "<expires>~<id>")?,
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(ask))
}

/// `limit` and `before`, checked. `shape` names the cursor in the 400.
fn page(query: &impl Fn(&str) -> String, shape: &str) -> Result<Page, Bad> {
    let raw = query("limit");
    let limit = if raw.is_empty() {
        0
    } else {
        match raw.parse::<usize>() {
            Ok(n) if (1..=BOARD_LIST_MAX_LIMIT).contains(&n) => n,
            _ => {
                return Err(bad(
                    "Invalid limit",
                    "limit must be a positive integer within the supported range.",
                    &format!(
                        "Send a limit from 1 to {BOARD_LIST_MAX_LIMIT}, or leave it out for every row."
                    ),
                ));
            }
        }
    };
    let before = query("before");
    let cursor = if before.is_empty() {
        None
    } else {
        // The time half may be empty (a claim without an expiry); the key
        // half never is. A time never holds `~`, so the first one splits.
        match before.split_once('~') {
            Some((at, key)) if !key.is_empty() => Some((at.to_string(), key.to_string())),
            _ => {
                return Err(bad(
                    "Invalid before",
                    &format!("before must be {shape}, the next_before of an earlier answer."),
                    "Send the next_before of the previous page unchanged, or leave before out to start with the newest row.",
                ));
            }
        }
    };
    Ok(Page {
        limit,
        before: cursor,
    })
}

fn text(row: &JsonMap, key: &str) -> String {
    row.get(key).map(str_value).unwrap_or_default()
}

/// Newest first: `at` descending, then `key` descending.
fn newest_first(a: &JsonMap, b: &JsonMap, at: &str, key: &str) -> Ordering {
    text(b, at)
        .cmp(&text(a, at))
        .then_with(|| text(b, key).cmp(&text(a, key)))
}

/// Cut `rows` (sorted newest first by `at` then `key`) to the page asked
/// for: `(rows, has_more, next_before)`.
fn cut(mut rows: Vec<JsonMap>, page: &Page, at: &str, key: &str) -> (Vec<JsonMap>, bool, Value) {
    if let Some((c_at, c_key)) = &page.before {
        rows.retain(|row| {
            let (r_at, r_key) = (text(row, at), text(row, key));
            r_at < *c_at || (r_at == *c_at && r_key < *c_key)
        });
    }
    let has_more = page.limit > 0 && rows.len() > page.limit;
    if has_more {
        rows.truncate(page.limit);
    }
    let next = match rows.last() {
        Some(last) if has_more => json!(format!("{}~{}", text(last, at), text(last, key))),
        _ => Value::Null,
    };
    (rows, has_more, next)
}

/// The answer to a checked Board list request.
pub(crate) fn answer(d: &BoardData, ask: &Ask) -> Value {
    match ask {
        Ask::Threads {
            statuses,
            area,
            words,
            page,
        } => {
            let mut counts = BTreeMap::<&str, i64>::new();
            for status in THREAD_STATUSES {
                counts.insert(status, 0);
            }
            let mut rows = Vec::new();
            let mut areas = std::collections::BTreeSet::new();
            for t in &d.threads {
                let status = text(t, "status");
                areas.insert(text(t, "area"));
                if let Some(n) = counts.get_mut(status.as_str()) {
                    *n += 1;
                }
                if !statuses.contains(&status.as_str()) {
                    continue;
                }
                if !area.is_empty() && text(t, "area") != *area {
                    continue;
                }
                if !words.is_empty()
                    && !text(t, "key").to_lowercase().contains(words)
                    && !text(t, "summary").to_lowercase().contains(words)
                {
                    continue;
                }
                rows.push(t.clone());
            }
            rows.sort_by(|a, b| newest_first(a, b, "last", "key"));
            let total = rows.len();
            let (rows, has_more, next) = cut(rows, page, "last", "key");
            json!({
                "threads": rows,
                "counts": counts,
                "areas": areas,
                "total": total,
                "has_more": has_more,
                "next_before": next,
                "stale_days": d.params.get("stale_days").cloned().unwrap_or(Value::Null),
            })
        }
        Ask::Suggestions { scope, page } => {
            let mut counts = BTreeMap::<String, i64>::new();
            for status in LIVE_SUGGESTIONS {
                counts.insert(status.into(), 0);
            }
            let (mut live, mut finished) = (0, 0);
            let mut rows = Vec::new();
            for s in &d.suggestions {
                let status = text(s, "status");
                if LIVE_SUGGESTIONS.contains(&status.as_str()) {
                    live += 1;
                } else {
                    finished += 1;
                }
                *counts.entry(status.clone()).or_default() += 1;
                if scope.holds(&status) {
                    rows.push(s.clone());
                }
            }
            let total = rows.len();
            // The live ones keep the board's rank order (d.suggestions is
            // sorted that way); every other scope reads newest first.
            let (rows, has_more, next) = if *scope == SuggestionScope::Live {
                (rows, false, Value::Null)
            } else {
                rows.sort_by(|a, b| newest_first(a, b, "date", "id"));
                cut(rows, page, "date", "id")
            };
            json!({
                "suggestions": rows,
                "counts": counts,
                "live": live,
                "finished": finished,
                "total": total,
                "has_more": has_more,
                "next_before": next,
            })
        }
        Ask::Claims { page } => {
            let mut rows = d.stale_claims();
            rows.sort_by(|a, b| newest_first(a, b, "expires", "id"));
            let total = rows.len();
            let (rows, has_more, next) = cut(rows, page, "expires", "id");
            json!({
                "claims": rows,
                "total": total,
                "has_more": has_more,
                "next_before": next,
            })
        }
    }
}

/// The overview's open threads: the ones with an open question or handoff
/// first, then the newest; at most `OVERVIEW_OPEN_THREADS`.
pub(crate) fn top_threads(mut rows: Vec<JsonMap>) -> Vec<JsonMap> {
    let waiting = |t: &JsonMap| {
        crate::board::num_value(t.get("open_questions").unwrap_or(&Value::Null))
            + crate::board::num_value(t.get("open_handoffs").unwrap_or(&Value::Null))
    };
    rows.sort_by(|a, b| {
        waiting(b)
            .cmp(&waiting(a))
            .then_with(|| newest_first(a, b, "last", "key"))
    });
    rows.truncate(OVERVIEW_OPEN_THREADS);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http as http;
    use serde_json::Map;
    use std::collections::BTreeSet;

    fn join(store: &hive_store::Store, name: &str) {
        hive_board::join_agent(
            store,
            hive_board::JoinInput {
                name: name.to_string(),
                runner: "test".to_string(),
                model: "test".to_string(),
                session: format!("s-{name}"),
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn post(
        s: &hive_store::Store,
        kind: &str,
        thread: &str,
        agent: &str,
        date: &str,
        more: impl FnOnce(&mut hive_board::PostInput),
    ) -> String {
        let mut input = hive_board::PostInput {
            kind: kind.into(),
            project: "one".into(),
            area: if thread.starts_with("idea") {
                "ideas".into()
            } else {
                "api".into()
            },
            thread: thread.into(),
            agent: agent.into(),
            summary: format!("{kind} on {thread}"),
            date: date.into(),
            ..Default::default()
        };
        more(&mut input);
        hive_board::create_post(s, input).unwrap().id
    }

    /// The store's clock reads 2026-09-06T12:00:00Z and stale_days is 30:
    /// 3 open threads, 4 stale ones, 5 closed ones, one claim that runs
    /// till tomorrow and 7 that ran out, and suggestions of five statuses.
    fn board() -> http::TestStore {
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let dir = std::path::Path::new(&s.home).join("one");
        let init = std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&dir)
            .output()
            .unwrap();
        assert!(init.status.success(), "git init: {init:?}");
        for name in ["alpha", "bravo", "carol"] {
            join(&s, name);
        }
        for i in 0..3 {
            post(
                &s,
                "finding",
                &format!("open-{i}"),
                "alpha",
                &format!("2026-09-0{}T08:00:00Z", i + 1),
                |_| {},
            );
        }
        for i in 0..4 {
            post(
                &s,
                "claim",
                &format!("stale-{i}"),
                "bravo",
                &format!("2026-07-0{}T08:00:00Z", i + 1),
                |p| {
                    p.expires = format!("2026-07-0{}T12:00:00Z", i + 1);
                },
            );
        }
        for i in 0..5 {
            let date = format!("2026-08-1{i}T08:00:00Z");
            post(&s, "claim", &format!("closed-{i}"), "carol", &date, |p| {
                p.expires = format!("2026-08-1{i}T12:00:00Z");
            });
            post(
                &s,
                "result",
                &format!("closed-{i}"),
                "carol",
                &format!("2026-08-1{i}T09:00:00Z"),
                |p| {
                    p.resolution = "tested".into();
                },
            );
        }
        // A claim that still runs and three that ran out on open threads.
        post(
            &s,
            "claim",
            "open-0",
            "bravo",
            "2026-09-06T08:00:00Z",
            |p| {
                p.expires = "2026-09-07T08:00:00Z".into();
            },
        );
        for i in 0..3 {
            post(
                &s,
                "claim",
                &format!("open-{i}"),
                "carol",
                &format!("2026-09-0{}T09:00:00Z", i + 1),
                |p| {
                    p.expires = format!("2026-09-0{}T10:00:00Z", i + 1);
                },
            );
        }
        // Suggestions: two need votes, one is eligible, one rejected, one
        // expired, two closed.
        let mut idea = 0;
        let mut suggest = |date: &str| {
            idea += 1;
            let thread = format!("idea-{idea}");
            let id = post(&s, "suggestion", &thread, "alpha", date, |_| {});
            (thread, id)
        };
        suggest("2026-09-05T08:00:00Z");
        suggest("2026-09-04T08:00:00Z");
        let (t, id) = suggest("2026-09-03T08:00:00Z");
        for who in ["bravo", "carol"] {
            post(&s, "vote", &t, who, "2026-09-03T09:00:00Z", |p| {
                p.on = id.clone();
                p.vote = "up".into();
            });
        }
        let (t, id) = suggest("2026-09-02T08:00:00Z");
        for who in ["bravo", "carol"] {
            post(&s, "vote", &t, who, "2026-09-02T09:00:00Z", |p| {
                p.on = id.clone();
                p.vote = "down".into();
            });
        }
        suggest("2026-08-01T08:00:00Z");
        for date in ["2026-08-20T08:00:00Z", "2026-08-21T08:00:00Z"] {
            let (t, _) = suggest(date);
            post(&s, "result", &t, "alpha", date, |p| {
                p.resolution = "dropped".into()
            });
        }
        s
    }

    fn get(s: &http::TestStore, path: &str) -> (u16, Map<String, Value>) {
        http::additions_request(http::handler(s), "GET", path, "")
    }

    fn list(s: &http::TestStore, path: &str) -> Map<String, Value> {
        let (code, v) = get(s, path);
        assert_eq!(code, 200, "{path}: {v:?}");
        v
    }

    fn keys(v: &Map<String, Value>, rows: &str, key: &str) -> Vec<String> {
        v[rows]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| str_value(&row[key]))
            .collect()
    }

    /// Every page of `path` (which ends in `limit=N`), walked through its
    /// cursors: the rows in order, and the answers.
    fn walk(s: &http::TestStore, path: &str, rows: &str, key: &str) -> (Vec<String>, usize) {
        let (mut got, mut pages, mut before) = (Vec::new(), 0, String::new());
        loop {
            let url = if before.is_empty() {
                path.to_string()
            } else {
                format!("{path}&before={}", urlencoding(&before))
            };
            let v = list(s, &url);
            pages += 1;
            got.extend(keys(&v, rows, key));
            if v["has_more"] != true {
                assert_eq!(v["next_before"], Value::Null, "{url}");
                return (got, pages);
            }
            before = str_value(&v["next_before"]);
            assert!(pages < 50, "{path} never ends");
        }
    }

    fn urlencoding(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    #[test]
    fn threads_answer_the_open_ones_and_count_every_status() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        let v = list(&s, "/api/v1/projects/one/threads");
        // Newest activity first; a tie goes to the larger key.
        assert_eq!(
            keys(&v, "threads", "key"),
            [
                "api/open-0",
                "ideas/idea-1",
                "ideas/idea-2",
                "ideas/idea-3",
                "api/open-2",
                "ideas/idea-4",
                "api/open-1"
            ]
        );
        assert!(
            v["threads"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["status"] == "open")
        );
        let counts = v["counts"].as_object().unwrap();
        let open = counts["open"].as_i64().unwrap();
        assert_eq!(v["total"].as_i64().unwrap(), open);
        assert_eq!(v["threads"].as_array().unwrap().len() as i64, open);
        // Five closed api threads plus two closed ideas; four stale api
        // threads plus the expired idea's.
        assert_eq!(counts["closed"], 7);
        assert_eq!(counts["stale"], 5);
        assert_eq!(v["has_more"], false);
        assert_eq!(v["next_before"], Value::Null);
        assert_eq!(v["stale_days"], 30);
        assert_eq!(v["areas"], json!(["api", "ideas"]));
        // The overview counts the same open threads, and no stale one.
        let (_, o) = get(&s, "/api/v1/projects/one/overview");
        assert_eq!(o["threads_open"].as_i64().unwrap(), open);
        assert_eq!(o["threads_stale"], 5);
        assert_eq!(o["threads_closed"], 7);
        // status=all holds every thread, and the counts stay the same.
        let all = list(&s, "/api/v1/projects/one/threads?status=all");
        assert_eq!(all["total"].as_i64().unwrap(), open + 12);
        assert_eq!(all["counts"], v["counts"]);
    }

    #[test]
    fn thread_pages_walk_every_row_newest_first_once() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        for status in ["closed", "stale", "all"] {
            let whole = list(&s, &format!("/api/v1/projects/one/threads?status={status}"));
            let want = keys(&whole, "threads", "key");
            let lasts = keys(&whole, "threads", "last");
            let mut sorted = lasts.clone();
            sorted.sort_by(|a, b| b.cmp(a));
            assert_eq!(lasts, sorted, "{status} newest first");
            for limit in [1, 2, 3] {
                let (got, pages) = walk(
                    &s,
                    &format!("/api/v1/projects/one/threads?status={status}&limit={limit}"),
                    "threads",
                    "key",
                );
                assert_eq!(got, want, "{status} limit {limit}");
                assert_eq!(
                    got.iter().collect::<BTreeSet<_>>().len(),
                    got.len(),
                    "none twice"
                );
                assert_eq!(
                    pages,
                    want.len().div_ceil(limit).max(1),
                    "{status} limit {limit}"
                );
            }
        }
        // A search and an area narrow the rows and the total, not the counts.
        let v = list(&s, "/api/v1/projects/one/threads?status=closed&q=CLOSED-3");
        assert_eq!(keys(&v, "threads", "key"), ["api/closed-3"]);
        assert_eq!(v["total"], 1);
        assert_eq!(v["counts"]["closed"], 7);
        let v = list(&s, "/api/v1/projects/one/threads?status=closed&in=ideas");
        assert_eq!(keys(&v, "threads", "key"), ["ideas/idea-7", "ideas/idea-6"]);
    }

    #[test]
    fn suggestions_answer_the_live_ones_and_page_the_finished() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        let v = list(&s, "/api/v1/projects/one/suggestions");
        let statuses: Vec<String> = keys(&v, "suggestions", "status");
        assert_eq!(statuses, ["eligible", "needs votes", "needs votes"]);
        assert_eq!(v["live"], 3);
        assert_eq!(v["finished"], 4);
        assert_eq!(v["total"], 3);
        assert_eq!(v["counts"]["eligible"], 1);
        assert_eq!(v["counts"]["needs votes"], 2);
        assert_eq!(v["counts"]["rejected"], 1);
        assert_eq!(v["counts"]["expired"], 1);
        assert_eq!(v["counts"]["closed"], 2);
        assert_eq!(v["has_more"], false);
        // The finished ones, newest first, a page at a time.
        let whole = list(&s, "/api/v1/projects/one/suggestions?status=finished");
        assert_eq!(
            keys(&whole, "suggestions", "status"),
            ["rejected", "closed", "closed", "expired"]
        );
        let want = keys(&whole, "suggestions", "id");
        for limit in [1, 3] {
            let (got, _) = walk(
                &s,
                &format!("/api/v1/projects/one/suggestions?status=finished&limit={limit}"),
                "suggestions",
                "id",
            );
            assert_eq!(got, want, "limit {limit}");
        }
        let one = list(&s, "/api/v1/projects/one/suggestions?status=closed");
        assert_eq!(one["total"], 2);
        assert_eq!(one["counts"], v["counts"]);
    }

    #[test]
    fn stale_claims_reach_the_overview_newest_first_and_page_on_request() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        let (_, o) = get(&s, "/api/v1/projects/one/overview");
        assert_eq!(o["claims_active"], 1);
        // Four on stale threads, three on open ones; closed threads' claims
        // are closed with them.
        assert_eq!(o["claims_expired"], 7);
        let stale = o["stale_claims"].as_array().unwrap();
        assert_eq!(stale.len(), 7);
        assert_eq!(stale[0]["expires"], "2026-09-03T10:00:00Z");
        let whole = list(&s, "/api/v1/projects/one/claims?status=stale");
        assert_eq!(whole["total"], 7);
        let want = keys(&whole, "claims", "id");
        assert_eq!(
            want,
            stale
                .iter()
                .map(|c| str_value(&c["id"]))
                .collect::<Vec<_>>()
        );
        let (got, pages) = walk(&s, "/api/v1/projects/one/claims?limit=2", "claims", "id");
        assert_eq!(got, want);
        assert_eq!(pages, 4);
        // The overview's open threads: open ones only, at most five.
        let open = o["open_threads"].as_array().unwrap();
        assert!(open.iter().all(|t| t["status"] == "open"));
        assert!(open.len() <= OVERVIEW_OPEN_THREADS);
    }

    #[test]
    fn the_overview_carries_twenty_stale_claims_and_five_open_threads() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        for i in 0..30 {
            post(
                &s,
                "claim",
                &format!("busy-{i}"),
                "alpha",
                &format!("2026-09-05T{:02}:{:02}:00Z", i / 6, i % 60),
                |p| {
                    p.expires = format!("2026-09-05T{:02}:{:02}:30Z", i / 6, i % 60);
                },
            );
        }
        let (_, o) = get(&s, "/api/v1/projects/one/overview");
        assert_eq!(o["claims_expired"], 37);
        assert_eq!(
            o["stale_claims"].as_array().unwrap().len(),
            OVERVIEW_STALE_CLAIMS
        );
        assert_eq!(o["threads_open"].as_i64().unwrap(), 3 + 30 + 4);
        assert_eq!(
            o["open_threads"].as_array().unwrap().len(),
            OVERVIEW_OPEN_THREADS
        );
        let claims = list(&s, "/api/v1/projects/one/claims?limit=20");
        assert_eq!(claims["claims"], o["stale_claims"]);
        assert_eq!(claims["has_more"], true);
    }

    #[test]
    fn bad_board_list_queries_are_refused() {
        let _serial = crate::test_helpers::serial();
        let s = board();
        for (query, error) in [
            ("threads?status=finished", "Invalid thread status"),
            ("threads?limit=0", "Invalid limit"),
            ("threads?limit=201", "Invalid limit"),
            ("threads?limit=-1", "Invalid limit"),
            ("threads?limit=ten", "Invalid limit"),
            ("threads?before=2026-09-01", "Invalid before"),
            ("threads?before=2026-09-01~", "Invalid before"),
            ("suggestions?status=Built!", "Invalid suggestion status"),
            ("suggestions?limit=5", "Invalid limit"),
            ("suggestions?status=live&before=a~b", "Invalid limit"),
            ("suggestions?status=finished&limit=999", "Invalid limit"),
            ("claims?status=active", "Invalid claim status"),
            ("claims?before=nothing", "Invalid before"),
        ] {
            let (code, v) = get(&s, &format!("/api/v1/projects/one/{query}"));
            assert_eq!(code, 400, "{query}: {v:?}");
            assert_eq!(v["error"], error, "{query}");
            for key in ["why", "fix"] {
                assert!(
                    v[key].as_str().is_some_and(|l| !l.is_empty()),
                    "{query} has no {key}"
                );
            }
        }
        // The edges that are allowed.
        assert_eq!(
            list(&s, "/api/v1/projects/one/threads?limit=200&status=all")["has_more"],
            false
        );
        assert_eq!(
            list(&s, "/api/v1/projects/one/threads?limit=&before=")["counts"]["closed"],
            7
        );
        assert_eq!(
            list(&s, "/api/v1/projects/one/claims?before=~zzz")["total"],
            7
        );
    }
}
