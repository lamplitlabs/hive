//! `hive agreement`: how the decision model measured beside the decide
//! role's chat call (`decide.decision_model`, `decide.measured` events)
//! agrees with that call and with the decision that stands on the post.
//!
//! Read-only. Per project and in total: the asks measured; the asks both
//! calls answered; how often the decision model's answer equals the chat
//! call's; how often each equals the standing decision where a person or a
//! lead's own run made it (a decision the role itself wrote is the chat
//! call's answer again, so it is left out); the same agreement by the
//! decision model's probability (0.9 and above, 0.7 to 0.9, below 0.7),
//! which is what a threshold would be set from; and the median time of
//! each call. `--json` prints the same numbers.

use anyhow::{Result, anyhow};
use hive_cli::{Context, FlagSet};
use serde::Serialize;
use std::collections::BTreeMap;

/// The probability bands, highest first: the lower bound of each.
pub(crate) const BANDS: [(&str, f64); 3] = [(">=0.9", 0.9), ("0.7-0.9", 0.7), ("<0.7", 0.0)];

/// `agree` of `of`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Share {
    pub agree: u64,
    pub of: u64,
}

impl Share {
    fn add(&mut self, same: bool) {
        self.of += 1;
        if same {
            self.agree += 1;
        }
    }

    fn text(&self) -> String {
        if self.of == 0 {
            return "-".into();
        }
        format!(
            "{} of {} ({}%)",
            self.agree,
            self.of,
            (self.agree * 100 + self.of / 2) / self.of
        )
    }
}

/// The asks whose decision probability falls in one band.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Band {
    pub band: String,
    /// Asks both calls answered with the decision model's probability in
    /// the band.
    pub asks: u64,
    pub decision_vs_chat: Share,
    pub decision_vs_standing: Share,
    pub chat_vs_standing: Share,
}

/// The numbers of one project, or of all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Agreement {
    pub project: String,
    /// Asks put to both calls (`decide.measured` events, the last per ask).
    pub measured: u64,
    /// Asks the decision model answered too (the chat call answered all).
    pub both_answered: u64,
    /// Of those, the asks the chat call passed on: no yes, no or pick.
    pub chat_passed: u64,
    /// Decision calls that gave no answer, by what happened: failed,
    /// timeout, refused, wrong_kind, unsupported.
    pub decision_failed: BTreeMap<String, u64>,
    /// The decision model's answer against the chat call's, over the asks
    /// both answered and the chat call did not pass on.
    pub decision_vs_chat: Share,
    /// Each call against the standing decision a person or a lead's own run
    /// made, over the asks both answered that have one.
    pub decision_vs_standing: Share,
    pub chat_vs_standing: Share,
    pub bands: Vec<Band>,
    pub median_chat_ms: u64,
    pub median_decision_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Report {
    pub projects: Vec<Agreement>,
    pub total: Agreement,
}

/// One measured ask as the report reads it.
#[derive(Debug, Clone, Default)]
struct Measure {
    project: String,
    chat: String,
    outcome: String,
    decision: String,
    probability: f64,
    chat_ms: u64,
    decision_ms: u64,
    /// The decision a person or a lead's own run made on the post,
    /// lower-cased; empty when there is none.
    standing: String,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The standing decision as a word: a pick whose label reads yes or no is
/// recorded as `picked <label>` (`hive_board::decide_option`).
fn standing_word(answer: &str) -> String {
    let a = answer.trim();
    match a.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("picked ") => a[7..].trim().to_string(),
        _ => a.to_string(),
    }
}

fn median(mut v: Vec<u64>) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2
    }
}

fn tally(project: &str, measures: &[&Measure]) -> Agreement {
    let mut a = Agreement {
        project: project.to_string(),
        measured: measures.len() as u64,
        bands: BANDS
            .iter()
            .map(|(name, _)| Band {
                band: (*name).to_string(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for m in measures {
        if m.outcome != "answered" {
            *a.decision_failed.entry(m.outcome.clone()).or_default() += 1;
            continue;
        }
        a.both_answered += 1;
        let passed = same(&m.chat, "pass");
        if passed {
            a.chat_passed += 1;
        }
        let i = BANDS
            .iter()
            .position(|(_, low)| m.probability >= *low)
            .unwrap_or(BANDS.len() - 1);
        let band = &mut a.bands[i];
        band.asks += 1;
        if !passed {
            let agree = same(&m.decision, &m.chat);
            a.decision_vs_chat.add(agree);
            band.decision_vs_chat.add(agree);
        }
        if !m.standing.is_empty() {
            let d = same(&m.decision, &m.standing);
            let c = same(&m.chat, &m.standing);
            a.decision_vs_standing.add(d);
            a.chat_vs_standing.add(c);
            band.decision_vs_standing.add(d);
            band.chat_vs_standing.add(c);
        }
    }
    a.median_chat_ms = median(measures.iter().map(|m| m.chat_ms).collect());
    a.median_decision_ms = median(measures.iter().map(|m| m.decision_ms).collect());
    a
}

/// The report over the `decide.measured` events of `project` (every
/// project when empty), the last event of each ask.
pub(crate) fn report(s: &hive_store::Store, project: &str) -> Result<Report> {
    let conn = s.conn()?;
    let rows = crate::util::query_rows(
        &conn,
        "SELECT e.subject, e.detail, COALESCE(d.answer, '') AS standing, \
           CASE WHEN d.post_id IS NULL THEN 0 \
                WHEN EXISTS (SELECT 1 FROM events r WHERE r.action = 'decide' AND r.subject = d.post_id \
                     AND json_valid(r.detail) AND json_extract(r.detail, '$.via') = 'decide-role') THEN 1 \
                ELSE 0 END AS by_role \
         FROM events e LEFT JOIN decisions d ON d.post_id = e.subject \
         WHERE e.action = ? AND e.seq = (SELECT MAX(seq) FROM events x WHERE x.action = e.action AND x.subject = e.subject) \
         ORDER BY e.seq",
        &[&crate::decide::MEASURED_ACTION],
    )?;
    let mut measures = Vec::new();
    for r in rows {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&r.str("detail")) else {
            continue;
        };
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let m = Measure {
            project: text("project"),
            chat: text("chat_answer"),
            outcome: text("decision_outcome"),
            decision: text("decision_answer"),
            probability: v["decision_probability"].as_f64().unwrap_or(0.0),
            chat_ms: v["chat_ms"].as_u64().unwrap_or(0),
            decision_ms: v["decision_ms"].as_u64().unwrap_or(0),
            standing: if r.int("by_role") == 1 {
                String::new()
            } else {
                standing_word(&r.str("standing"))
            },
        };
        if project.is_empty() || m.project == project {
            measures.push(m);
        }
    }
    let mut by_project: BTreeMap<String, Vec<&Measure>> = BTreeMap::new();
    for m in &measures {
        by_project.entry(m.project.clone()).or_default().push(m);
    }
    Ok(Report {
        projects: by_project.iter().map(|(p, ms)| tally(p, ms)).collect(),
        total: tally("total", &measures.iter().collect::<Vec<_>>()),
    })
}

fn print_agreement(c: &mut Context, a: &Agreement) -> std::io::Result<()> {
    let failed = a.decision_failed.values().sum::<u64>();
    let mut line = format!(
        "{}: {} asks measured, {} answered by both",
        a.project, a.measured, a.both_answered
    );
    if failed > 0 {
        let what = a
            .decision_failed
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        line.push_str(&format!(
            "; the decision call gave no answer on {failed} ({what})"
        ));
    }
    if a.chat_passed > 0 {
        line.push_str(&format!("; the chat call passed on {}", a.chat_passed));
    }
    c.println(line)?;
    c.println(format!(
        "  decision model = chat call   {}",
        a.decision_vs_chat.text()
    ))?;
    c.println(format!(
        "  decision model = standing    {}",
        a.decision_vs_standing.text()
    ))?;
    c.println(format!(
        "  chat call = standing         {}",
        a.chat_vs_standing.text()
    ))?;
    c.println(format!(
        "  {:<10} {:>5}  {:<18} {:<18} {:<18}",
        "probability", "asks", "decision = chat", "decision = standing", "chat = standing"
    ))?;
    for b in &a.bands {
        c.println(format!(
            "  {:<11} {:>5}  {:<18} {:<19} {:<18}",
            b.band,
            b.asks,
            b.decision_vs_chat.text(),
            b.decision_vs_standing.text(),
            b.chat_vs_standing.text()
        ))?;
    }
    c.println(format!(
        "  median time: chat call {} ms, decision call {} ms",
        a.median_chat_ms, a.median_decision_ms
    ))
}

pub(crate) fn cmd_agreement(c: &mut Context, _fs: &FlagSet, args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(anyhow!("agreement takes no arguments"));
    }
    let s = c
        .store
        .clone()
        .ok_or_else(|| anyhow!("agreement: store is needed"))?;
    let r = report(&s, c.project.trim())?;
    if c.json {
        hive_cli::write_json(&mut c.out, &r)?;
        return Ok(());
    }
    if r.total.measured == 0 {
        c.println(
            "No ask was measured: set decide.decision_model to a decision model (hive harness decide --models lists them) and the decide role puts each ask it answers to that model as well.",
        )?;
        return Ok(());
    }
    for a in &r.projects {
        print_agreement(c, a)?;
    }
    if r.projects.len() > 1 {
        print_agreement(c, &r.total)?;
    }
    c.println(
        "Standing: the decision a person or a lead's own run made on the post; the decide role's own decisions are left out.",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use serde_json::json;

    fn measured(s: &hive_store::Store, post: &str, detail: serde_json::Value) {
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "proj-lead",
            crate::decide::MEASURED_ACTION,
            post,
            detail,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn answered(
        s: &hive_store::Store,
        project: &str,
        post: &str,
        chat: &str,
        decision: &str,
        p: f64,
        chat_ms: u64,
        decision_ms: u64,
    ) {
        measured(
            s,
            post,
            json!({
                "project": project, "question": "yes_no", "chat_answer": chat,
                "chat_model": "small", "chat_provider": "copilot", "chat_ms": chat_ms,
                "decision_model": "sys-one", "decision_provider": "copilot", "decision_ms": decision_ms,
                "decision_outcome": "answered", "decision_answer": decision, "decision_probability": p,
                "agree": chat == decision,
            }),
        );
    }

    fn decided(
        s: &hive_store::Store,
        post: &str,
        project: &str,
        answer: &str,
        by: &str,
        role: bool,
    ) {
        let conn = s.conn().unwrap();
        conn.execute(
            "INSERT INTO decisions (post_id, project, answer, words, decided_at, decided_by) VALUES (?, ?, ?, 'w', ?, ?)",
            rusqlite::params![post, project, answer, TEST_NOW, by],
        )
        .unwrap();
        let detail = if role {
            json!({"answer": answer, "via": "decide-role"})
        } else {
            json!({"answer": answer})
        };
        crate::util::event_at(&conn, TEST_NOW, by, "decide", post, detail);
    }

    /// The counts, the agreement per probability band and the medians are
    /// the ones the events hold; the role's own decision is no standing
    /// one; `--json` carries the same numbers as the text.
    #[test]
    fn the_report_counts_what_the_events_hold() {
        let _serial = serial();
        let s = new_store();
        // proj: five asks.
        answered(&s, "proj", "p1", "yes", "yes", 0.95, 1000, 600);
        answered(&s, "proj", "p2", "no", "yes", 0.8, 1400, 700);
        answered(&s, "proj", "p3", "pass", "no", 0.6, 1200, 650);
        answered(
            &s,
            "proj",
            "p4",
            "A local fake",
            "a local fake",
            0.92,
            1300,
            640,
        );
        measured(
            &s,
            "p5",
            json!({"project": "proj", "chat_answer": "yes", "chat_ms": 1100,
                   "decision_ms": 30000, "decision_outcome": "timeout",
                   "decision_error": "no answer within 30s"}),
        );
        // An ask measured twice counts once, as its last event says.
        answered(&s, "other", "o1", "no", "no", 0.5, 900, 500);
        answered(&s, "other", "o1", "yes", "no", 0.75, 1000, 400);
        // Standing decisions: a person on p1 (yes), the lead's own run on
        // p2 (no), a pick by a person on p4, and the role's own on o1.
        decided(&s, "p1", "proj", "yes", "human", false);
        decided(&s, "p2", "proj", "no", "proj-lead", false);
        decided(&s, "p4", "proj", "A local fake", "human", false);
        decided(&s, "o1", "other", "yes", "other-lead", true);

        let r = report(&s, "").unwrap();
        assert_eq!(r.projects.len(), 2);
        let other = &r.projects[0];
        assert_eq!(other.project, "other");
        assert_eq!(other.measured, 1, "the last event per ask");
        assert_eq!(other.decision_vs_chat, Share { agree: 0, of: 1 });
        assert_eq!(
            other.decision_vs_standing,
            Share { agree: 0, of: 0 },
            "the role's own decision is not a standing one"
        );
        assert_eq!(other.bands[1].asks, 1, "0.75 is in 0.7-0.9");

        let p = &r.projects[1];
        assert_eq!(p.project, "proj");
        assert_eq!(p.measured, 5);
        assert_eq!(p.both_answered, 4);
        assert_eq!(p.chat_passed, 1);
        assert_eq!(
            p.decision_failed,
            BTreeMap::from([("timeout".to_string(), 1)])
        );
        // p1 yes=yes, p2 no!=yes, p4 pick = pick (case aside); p3 passed.
        assert_eq!(p.decision_vs_chat, Share { agree: 2, of: 3 });
        // Standing on p1 (yes), p2 (no), p4 (the pick).
        assert_eq!(p.decision_vs_standing, Share { agree: 2, of: 3 });
        assert_eq!(p.chat_vs_standing, Share { agree: 3, of: 3 });
        let bands: Vec<(&str, u64, Share, Share)> = p
            .bands
            .iter()
            .map(|b| {
                (
                    b.band.as_str(),
                    b.asks,
                    b.decision_vs_chat,
                    b.decision_vs_standing,
                )
            })
            .collect();
        assert_eq!(
            bands,
            vec![
                (
                    ">=0.9",
                    2,
                    Share { agree: 2, of: 2 },
                    Share { agree: 2, of: 2 }
                ),
                (
                    "0.7-0.9",
                    1,
                    Share { agree: 0, of: 1 },
                    Share { agree: 0, of: 1 }
                ),
                (
                    "<0.7",
                    1,
                    Share { agree: 0, of: 0 },
                    Share { agree: 0, of: 0 }
                ),
            ]
        );
        // Medians over every measured call: chat 1000,1100,1200,1300,1400;
        // decision 600,640,650,700,30000.
        assert_eq!(p.median_chat_ms, 1200);
        assert_eq!(p.median_decision_ms, 650);

        let t = &r.total;
        assert_eq!(t.measured, 6);
        assert_eq!(t.both_answered, 5);
        assert_eq!(t.decision_vs_chat, Share { agree: 2, of: 4 });
        // chat: 1000 (o1's last), 1000, 1100, 1200, 1300, 1400.
        assert_eq!(t.median_chat_ms, 1150);
        assert_eq!(
            t.median_decision_ms,
            (640 + 650) / 2,
            "400,600,640,650,700,30000"
        );

        // One project only.
        let only = report(&s, "other").unwrap();
        assert_eq!(only.projects.len(), 1);
        assert_eq!(only.total.measured, 1);

        // The command: the text and --json carry the same numbers.
        let text = crate::test_helpers_provider::invoke_ok(&s, "agreement", "", &[]);
        assert!(
            text.contains("proj: 5 asks measured, 4 answered by both"),
            "{text}"
        );
        assert!(text.contains("timeout 1"), "{text}");
        assert!(
            text.contains("decision model = chat call   2 of 3 (67%)"),
            "{text}"
        );
        assert!(
            text.contains("median time: chat call 1200 ms, decision call 650 ms"),
            "{text}"
        );
        assert!(text.contains("total: 6 asks measured"), "{text}");
        let (out, err, code) = invoke_json(&s);
        assert_eq!(code, 0, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v, serde_json::to_value(&r).unwrap());
        assert_eq!(v["total"]["median_decision_ms"], 645);
        assert_eq!(v["projects"][1]["bands"][0]["decision_vs_chat"]["agree"], 2);
    }

    #[test]
    fn no_measured_ask_says_how_to_switch_it_on() {
        let _serial = serial();
        let s = new_store();
        let text = crate::test_helpers_provider::invoke_ok(&s, "agreement", "", &[]);
        assert!(text.contains("decide.decision_model"), "{text}");
    }

    fn invoke_json(s: &hive_store::Store) -> (String, String, i32) {
        crate::commands::register();
        let cmd = hive_cli::lookup("agreement").expect("agreement registered");
        let out = hive_cli::Buffer::default();
        let err = hive_cli::Buffer::default();
        let mut c = hive_cli::Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            json: true,
            quiet: false,
            color: false,
            agent: String::new(),
            project: String::new(),
            session: String::new(),
            now: TEST_NOW.to_string(),
            args: vec![],
        };
        let fs = hive_cli::FlagSet::new("agreement");
        let code = match (cmd.run)(&mut c, &fs, &[]) {
            Ok(()) => 0,
            Err(_) => 1,
        };
        (out.string(), err.string(), code)
    }
}
