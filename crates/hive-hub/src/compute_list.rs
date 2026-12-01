//! What `GET /api/v1/compute` lists of the compute requests (TASK-204).
//!
//! A store keeps every request it ever took (they are never deleted), and the daemon files one
//! for each automatic rental it tries: an owner's store held 11,126 of them on 2026-11-30, 11,100
//! failed, which made the answer 6 MB - fetched every 30 s by every page for the inbox's count
//! of pending ones. So the default answer carries the requests that still matter, and the past
//! ones come a page at a time when the owner opens them:
//!
//! - `GET compute` - pending and live requests (approved, provisioning, ready) and the failed ones
//!   a limit refused that nobody answered yet (they wait for the owner under "Waiting for you"),
//!   plus `past_total` and `past_failed`: how many settled ones the "Past requests" fold holds.
//! - `GET compute?past=1&limit=N&before=CURSOR` - the settled ones (denied, released, failed and
//!   not waiting), newest first (`at DESC, id DESC`), with `has_more` and `next_before`
//!   (`<at>~<id>` of the last row) for the next page.

use crate::additions::JsonMap;
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error};
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

/// The page size `past=1` uses without a `limit`, and the largest it takes.
pub(crate) const PAST_LIMIT: i64 = 50;
pub(crate) const PAST_LIMIT_MAX: i64 = 500;

/// The statuses of a request that is not over: waiting for an answer or holding a machine.
const OPEN_STATUSES: &str = "'pending','approved','provisioning','ready'";

/// The columns every request row carries. A request that failed or was released before the
/// daemon kept its note (2026-11-01) has an empty note; its reason is in the daemon's board
/// finding "compute CR-NNN failed: why", so the Machines page can still say why.
const COLUMNS: &str = "SELECT id,project,requested_by,size,hours,reason,status,decided_by,executor,\
    CASE WHEN note = '' AND status IN ('failed','released') THEN COALESCE((\
      SELECT substr(p.summary, length('compute ' || c.id || ' ' || c.status || ': ') + 1) FROM posts p \
      WHERE p.kind = 'finding' AND substr(p.summary, 1, length('compute ' || c.id || ' ' || c.status || ': ')) = 'compute ' || c.id || ' ' || c.status || ': ' \
      ORDER BY p.created_at DESC LIMIT 1), '') ELSE note END AS note,\
    at,updated_at FROM compute_requests c";

/// A failed request a limit refused that the owner has not answered (Rent it anyway / Do not
/// rent): the same test as `hive_tasks::open_limit_hits`, as SQL over `c`.
fn waiting_refused() -> String {
    format!(
        "(c.status = 'failed' \
         AND EXISTS (SELECT 1 FROM events e WHERE e.subject = c.id AND e.action = '{}') \
         AND NOT EXISTS (SELECT 1 FROM events e WHERE e.subject = c.id AND e.action IN ('{}', '{}')))",
        hive_tasks::NOT_RENTED_EVENT,
        hive_tasks::REFILED_EVENT,
        hive_tasks::KEPT_OFF_EVENT
    )
}

/// The requests the default answer carries.
pub(crate) fn current_filter() -> String {
    format!("(c.status IN ({OPEN_STATUSES}) OR {})", waiting_refused())
}

/// The settled requests: everything the default answer leaves out.
pub(crate) fn past_filter() -> String {
    format!(
        "(c.status NOT IN ({OPEN_STATUSES}) AND NOT {})",
        waiting_refused()
    )
}

/// What `past=1` was asked for.
#[derive(Debug, PartialEq)]
pub(crate) struct PastPage {
    pub limit: i64,
    pub before: Option<(String, String)>,
}

/// Reads `past`, `limit` and `before`: `Ok(None)` for the default answer, `Ok(Some(page))` for
/// a page of past requests, `Err(why)` for a value the route answers 400.
pub(crate) fn past_query(
    past: &str,
    limit: &str,
    before: &str,
) -> Result<Option<PastPage>, String> {
    match past.trim() {
        "" | "0" | "false" => {
            if !limit.is_empty() || !before.is_empty() {
                return Err(
                    "limit and before page the past requests: send them with past=1".into(),
                );
            }
            return Ok(None);
        }
        "1" | "true" => {}
        _ => return Err("past must be 1 or 0".into()),
    }
    let limit = if limit.is_empty() {
        PAST_LIMIT
    } else {
        match limit.parse::<i64>() {
            Ok(n) if (1..=PAST_LIMIT_MAX).contains(&n) => n,
            _ => {
                return Err(format!(
                    "limit must be a whole number from 1 to {PAST_LIMIT_MAX}"
                ));
            }
        }
    };
    let before = if before.is_empty() {
        None
    } else {
        match before.split_once('~') {
            Some((at, id)) if !at.trim().is_empty() && !id.trim().is_empty() => {
                Some((at.to_string(), id.to_string()))
            }
            _ => {
                return Err(
                    "before must be the next_before of the last page: <time>~<request id>".into(),
                );
            }
        }
    };
    Ok(Some(PastPage { limit, before }))
}

/// The cursor of a row: where the next page starts.
fn cursor(row: &JsonMap) -> String {
    let text = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    format!("{}~{}", text("at"), text("id"))
}

impl Handler {
    /// The requests the default `GET compute` lists (oldest first, as before) and the two
    /// counts of the past ones.
    pub(crate) fn compute_current(
        &self,
        r: &Request,
        project: &str,
    ) -> anyhow::Result<(Vec<JsonMap>, i64, i64)> {
        let (scope, args) = project_scope(project);
        let requests = self.addition_rows(
            r,
            &format!("{COLUMNS} WHERE {}{scope} ORDER BY at,id", current_filter()),
            args,
        )?;
        let (total, failed) = self.compute_counts(r, project)?;
        Ok((requests, total, failed))
    }

    /// One page of past requests, newest first, and the cursor of the next.
    pub(crate) fn compute_past(
        &self,
        r: &Request,
        project: &str,
        page: &PastPage,
    ) -> anyhow::Result<Value> {
        let (scope, mut args) = project_scope(project);
        let mut sql = format!("{COLUMNS} WHERE {}{scope}", past_filter());
        if let Some((at, id)) = &page.before {
            sql.push_str(" AND (c.at < ? OR (c.at = ? AND c.id < ?))");
            args.push(SqlValue::Text(at.clone()));
            args.push(SqlValue::Text(at.clone()));
            args.push(SqlValue::Text(id.clone()));
        }
        sql.push_str(" ORDER BY c.at DESC, c.id DESC LIMIT ?");
        args.push(SqlValue::Integer(page.limit + 1));
        let mut requests = self.addition_rows(r, &sql, args)?;
        let has_more = requests.len() as i64 > page.limit;
        requests.truncate(page.limit as usize);
        let next_before = match requests.last() {
            Some(row) if has_more => json!(cursor(row)),
            _ => Value::Null,
        };
        let (total, failed) = self.compute_counts(r, project)?;
        Ok(json!({
            "requests": requests,
            "has_more": has_more,
            "next_before": next_before,
            "limit": page.limit,
            "past_total": total,
            "past_failed": failed,
        }))
    }

    /// How many past requests there are, and how many of them failed (a request a limit
    /// refused reads "Not rented", not "failed", on the page, so it is not counted as one).
    fn compute_counts(&self, r: &Request, project: &str) -> anyhow::Result<(i64, i64)> {
        let (scope, args) = project_scope(project);
        let counts = self.addition_rows(
            r,
            &format!(
                "SELECT COUNT(*) AS total, \
                 COALESCE(SUM(CASE WHEN c.status = 'failed' AND c.note NOT LIKE 'Not rented: %' THEN 1 ELSE 0 END), 0) AS failed \
                 FROM compute_requests c WHERE {}{scope}",
                past_filter()
            ),
            args,
        )?;
        let num = |k: &str| {
            counts
                .first()
                .and_then(|row| row.get(k))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        Ok((num("total"), num("failed")))
    }
}

fn project_scope(project: &str) -> (String, Vec<SqlValue>) {
    if project.is_empty() {
        (String::new(), vec![])
    } else {
        (
            " AND c.project = ?".into(),
            vec![SqlValue::Text(project.to_string())],
        )
    }
}

/// Answers a bad `past`/`limit`/`before` with 400 and the words that fix it.
pub(crate) fn bad_page(w: &mut ResponseWriter, why: String) {
    write_error(
        w,
        400,
        "Invalid page of past requests".into(),
        why,
        "Send past=1 with limit (1 to 500) and before as the last answer's next_before.".into(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http as http;
    use serde_json::Map;

    fn request(s: &hive_store::Store, id: &str, project: &str, status: &str, at: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO compute_requests(id,project,requested_by,size,hours,reason,status,decided_by,executor,at,updated_at) VALUES(?,?,'lead','small',1,'capacity',?,'','',?,?)",
                rusqlite::params![id, project, status, at, at],
            )
            .unwrap();
    }

    fn ids(answer: &Map<String, Value>) -> Vec<String> {
        answer["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn get(s: &hive_store::Store, path: &str) -> (u16, Map<String, Value>) {
        http::additions_request(http::handler(s), "GET", path, "")
    }

    /// A store like the owner's: a handful that matter among many settled ones.
    fn seeded() -> (http::TestStore, Vec<String>) {
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        http::additions_project(&s, "two");
        let mut past = Vec::new();
        for i in 0..23 {
            let id = format!("CR-{i:03}");
            // Three requests share each minute, so ties on `at` fall across page edges.
            let at = format!("2026-11-01T10:{:02}:00Z", i / 3);
            let status = ["failed", "released", "denied"][i % 3];
            request(&s, &id, if i % 2 == 0 { "one" } else { "two" }, status, &at);
            past.push(id);
        }
        request(&s, "CR-100", "one", "pending", "2026-11-02T10:00:00Z");
        request(&s, "CR-101", "two", "ready", "2026-11-02T11:00:00Z");
        request(&s, "CR-102", "one", "provisioning", "2026-11-02T12:00:00Z");
        // A limit refused it and nobody answered: it waits for the owner, not in the past.
        request(&s, "CR-103", "one", "failed", "2026-11-02T13:00:00Z");
        let hit = hive_tasks::LimitHit {
            setting: "compute.max_vms".into(),
            limit: 1,
            used: 1,
            asks: 1,
            raise_to: 2,
        };
        hive_tasks::not_rented(&s, "CR-103", &hit, "daemon").unwrap();
        // A refused one the owner answered (Do not rent) is past again.
        request(&s, "CR-104", "two", "failed", "2026-11-02T14:00:00Z");
        hive_tasks::not_rented(&s, "CR-104", &hit, "daemon").unwrap();
        let tx = s.begin().unwrap();
        tx.event(
            "human",
            hive_tasks::KEPT_OFF_EVENT,
            "CR-104",
            hive_store::Detail::json(json!({})).unwrap(),
        )
        .unwrap();
        tx.commit().unwrap();
        past.push("CR-104".into());
        // Newest first: by `at`, then by id on a tie.
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare("SELECT id FROM compute_requests ORDER BY at DESC, id DESC")
            .unwrap();
        let order: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .filter(|id: &String| past.contains(id))
            .collect();
        drop(stmt);
        drop(conn);
        (s, order)
    }

    #[test]
    fn compute_lists_what_matters_and_counts_the_past() {
        let _serial = crate::test_helpers::serial();
        let (s, past) = seeded();
        let (status, answer) = get(&s, "/api/v1/compute");
        assert_eq!(status, 200, "{answer:?}");
        assert_eq!(ids(&answer), vec!["CR-100", "CR-101", "CR-102", "CR-103"]);
        assert_eq!(answer["past_total"], json!(past.len()));
        // 8 failed among the 23 seeded; CR-104 reads "Not rented", not failed, on the page.
        assert_eq!(answer["past_failed"], json!(8));
        assert_eq!(answer["refused_today"], json!(["CR-103"]));
        assert!(answer["requests"][3]["limit_hit"].is_object());
        assert!(answer.get("has_more").is_none());

        let (status, mine) = get(&s, "/api/v1/compute?project=two");
        assert_eq!(status, 200);
        assert_eq!(ids(&mine), vec!["CR-101"]);
        assert_eq!(mine["past_total"], json!(12));
    }

    #[test]
    fn compute_past_pages_newest_first_through_every_row_once() {
        let _serial = crate::test_helpers::serial();
        let (s, past) = seeded();
        for limit in [1, 2, 3, 4, 5, 7, 24, 50] {
            let mut seen: Vec<String> = Vec::new();
            let mut path = format!("/api/v1/compute?past=1&limit={limit}");
            let mut pages = 0;
            loop {
                let (status, page) = get(&s, &path);
                assert_eq!(status, 200, "{path}: {page:?}");
                let got = ids(&page);
                assert!(got.len() as i64 <= limit, "{path}");
                assert_eq!(page["past_total"], json!(past.len()));
                assert!(
                    page.get("executors").is_none(),
                    "a page carries requests only"
                );
                seen.extend(got);
                pages += 1;
                if page["has_more"] != json!(true) {
                    assert_eq!(page["next_before"], Value::Null);
                    break;
                }
                let next = page["next_before"].as_str().unwrap();
                path = format!("/api/v1/compute?past=1&limit={limit}&before={next}");
            }
            assert_eq!(
                seen, past,
                "limit {limit}: every past row once, newest first"
            );
            assert_eq!(
                pages,
                past.len().div_ceil(limit as usize).max(1),
                "limit {limit}"
            );
        }
        // The default page size takes them all here.
        let (_, page) = get(&s, "/api/v1/compute?past=1");
        assert_eq!(ids(&page), past);
        assert_eq!(page["limit"], json!(PAST_LIMIT));
        assert_eq!(page["has_more"], json!(false));
        // A project's own.
        let (_, page) = get(&s, "/api/v1/compute?past=1&project=one&limit=100");
        assert!(ids(&page).iter().all(|id| {
            let n: usize = id[3..].parse().unwrap();
            n.is_multiple_of(2)
        }));
        assert_eq!(page["past_total"], json!(12));
    }

    #[test]
    fn compute_past_refuses_a_bad_page() {
        let _serial = crate::test_helpers::serial();
        let (s, _) = seeded();
        for query in [
            "past=1&limit=0",
            "past=1&limit=-1",
            "past=1&limit=501",
            "past=1&limit=2.5",
            "past=1&limit=many",
            "past=1&before=2026-11-01T10:00:00Z",
            "past=1&before=~CR-001",
            "past=1&before=2026-11-01T10:00:00Z~",
            "past=yes",
            "limit=5",
            "before=2026-11-01T10:00:00Z~CR-001",
        ] {
            let (status, answer) = get(&s, &format!("/api/v1/compute?{query}"));
            assert_eq!(status, 400, "{query}: {answer:?}");
            assert!(answer["error"].as_str().is_some(), "{query}");
        }
    }

    #[test]
    fn removed_machines_are_left_out_of_compute_and_runner() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        for (name, status) in [("vm-a", "active"), ("vm-b", "removed"), ("vm-c", "held")] {
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO executors (name, address, projects, status, created_at) VALUES (?, 'x@10.0.0.9', '*', ?, ?)",
                    rusqlite::params![name, status, s.now()],
                )
                .unwrap();
        }
        let names = |rows: &Value| -> Vec<String> {
            rows.as_array()
                .unwrap()
                .iter()
                .map(|e| e["name"].as_str().unwrap().to_string())
                .collect()
        };
        let (status, compute) = get(&s, "/api/v1/compute");
        assert_eq!(status, 200);
        assert_eq!(names(&compute["executors"]), vec!["vm-a", "vm-c"]);
        let (status, runner) = get(&s, "/api/v1/runner");
        assert_eq!(status, 200);
        let listed = names(&runner["executors"]);
        assert!(!listed.contains(&"vm-b".to_string()), "{listed:?}");
        assert!(listed.contains(&"vm-a".to_string()), "{listed:?}");
        assert_eq!(runner["hands"]["executors"], json!(listed.len()));
    }

    #[test]
    fn past_query_reads_the_parameters() {
        assert_eq!(past_query("", "", ""), Ok(None));
        assert_eq!(past_query("0", "", ""), Ok(None));
        assert_eq!(
            past_query("1", "", ""),
            Ok(Some(PastPage {
                limit: PAST_LIMIT,
                before: None
            }))
        );
        assert_eq!(
            past_query("1", "10", "2026-11-01T10:00:00Z~CR-001"),
            Ok(Some(PastPage {
                limit: 10,
                before: Some(("2026-11-01T10:00:00Z".into(), "CR-001".into()))
            }))
        );
        assert!(past_query("1", "501", "").is_err());
        assert!(past_query("", "5", "").is_err());
    }
}
