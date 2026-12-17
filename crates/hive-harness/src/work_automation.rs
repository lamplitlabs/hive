//! Work automations run a prompt in the session that scheduled it. They
//! never need a repository, a fleet job, or a shell left running.
use crate::conversation::WAKE_ACTION;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use hive_provider::Tool;
use hive_store::{Store, WorkAutomation};
use hive_tasks::schedules::{format_every, parse_every};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(crate) const TOOL: &str = "automation";

fn local_zone() -> Option<Tz> {
    iana_time_zone::get_timezone().ok()?.parse().ok()
}

pub(crate) fn tool() -> Tool {
    let clock = match local_zone() {
        Some(zone) => format!(
            "{} {zone}",
            Utc::now().with_timezone(&zone).format("%a %F %R")
        ),
        None => "unknown; ask for the owner's time zone for clock times".into(),
    };
    Tool {
        name: TOOL.into(),
        description: format!(
            "Schedule work in this Work session only when the owner asks. Local time now: {clock}. Use create with title, prompt and one timing: after, dated at, every interval, or every calendar pattern with at. Use list to check this session's schedules and cancel by id. Confirm the returned next time and zone, never guess an unclear time. The hub must be running; a missed run catches up once. Archiving cancels these automations."
        ),
        parameters: json!({"type":"object","required":["action"],"additionalProperties":false,"properties":{
            "action":{"type":"string","enum":["create","list","cancel"]},
            "id":{"type":"integer","description":"cancel: number from list"},
            "title":{"type":"string","description":"Short name for this automation"},
            "prompt":{"type":"string","description":"Self-contained instructions to carry out at run time, not a request to schedule again. No secrets."},
            "after":{"type":"string","description":"Once from now, e.g. 5m, 2h"},
            "at":{"type":"string","description":"Once: YYYY-MM-DD HH:MM. Calendar repeat: HH:MM (24-hour clock)."},
            "timezone":{"type":"string","description":"IANA time zone, e.g. Europe/Berlin. Defaults to the hub's local zone."},
            "every":{"type":"string","description":"Interval from now (e.g. 30m, 2h, 2w) OR daily, weekdays, weekly or monthly with at."},
            "days":{"type":"array","items":{"type":"string","enum":["Mon","Tue","Wed","Thu","Fri","Sat","Sun"]},"description":"weekly: one or more weekdays"},
            "day":{"type":"integer","minimum":1,"maximum":31,"description":"monthly: day of month; skips months without this date"}
        }}),
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Action {
    Create {
        title: String,
        prompt: String,
        timezone: Option<Tz>,
        after: Option<String>,
        at: Option<String>,
        every: Option<String>,
        days: Option<Vec<Weekday>>,
        day: Option<u32>,
    },
    List {},
    Cancel {
        id: i64,
    },
}

/// Persist local calendar rules, not a UTC offset that changes in summer.
/// Relative delays, like repeats, retain the requested duration so retrying
/// the same call finds the existing row instead of moving its due time.
#[derive(Serialize, Deserialize)]
struct Schedule {
    zone: Tz,
    timing: Timing,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Timing {
    Once(DateTime<Utc>),
    After(i64),
    Interval(i64),
    Weekly { days: Vec<Weekday>, at: NaiveTime },
    Monthly { day: u32, at: NaiveTime },
}

impl Action {
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::List {} => "List automations".into(),
            Self::Cancel { id } => format!("Cancel automation #{id}"),
            Self::Create { title, .. } => format!("Schedule: {}", title.trim()),
        }
    }

    fn schedule(&self, min: i64) -> Result<Schedule> {
        let Self::Create {
            title,
            prompt,
            timezone,
            after,
            at,
            every,
            days,
            day,
        } = self
        else {
            bail!("only create takes a schedule");
        };
        ensure!(
            !title.trim().is_empty()
                && title.chars().count() <= 120
                && !title.contains(['\n', '\r']),
            "give a short title (1–120 characters)"
        );
        // Leave room for the run instruction within Manager::wake's 4000 chars.
        ensure!(
            !prompt.trim().is_empty() && prompt.chars().count() <= 3600,
            "give the work to do in 1–3600 characters"
        );
        let zone = timezone
            .or_else(local_zone)
            .context("specify an IANA time zone")?;
        let no_days = days.is_none() && day.is_none();
        let timing = match (after, every.as_deref(), at) {
            (Some(delay), None, None) if no_days => Timing::After(parse_every(delay)?),
            (None, None, Some(date)) if no_days => {
                let local = NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M")
                    .context("once: specify YYYY-MM-DD HH:MM and a time zone")?;
                let instant = zone
                    .from_local_datetime(&local)
                    .single()
                    .context("that clock time is missing or ambiguous; ask which time to use")?;
                Timing::Once(instant.to_utc())
            }
            (None, Some(period), None) if no_days => {
                let minutes = parse_every(period)?;
                ensure!(
                    minutes >= min,
                    "the shortest repeat is {min} minutes (schedule.min_minutes)"
                );
                Timing::Interval(minutes)
            }
            (None, Some(repeat), Some(time)) => {
                let at = NaiveTime::parse_from_str(time, "%H:%M").context("repeat at HH:MM")?;
                let mut weekdays = [
                    Weekday::Mon,
                    Weekday::Tue,
                    Weekday::Wed,
                    Weekday::Thu,
                    Weekday::Fri,
                    Weekday::Sat,
                    Weekday::Sun,
                ]
                .to_vec();
                match repeat {
                    "daily" | "1d" if no_days => (),
                    "weekdays" if no_days => weekdays.truncate(5),
                    "weekly" if day.is_none() => {
                        weekdays = days
                            .clone()
                            .filter(|d| !d.is_empty())
                            .context("weekly needs one or more days")?;
                        weekdays.sort_by_key(|d| d.num_days_from_monday());
                        weekdays.dedup();
                    }
                    "monthly" if days.is_none() => {
                        let day = day
                            .filter(|d| (1..=31).contains(d))
                            .context("monthly needs a day from 1 to 31")?;
                        ensure!(min <= 28 * 1440, "the shortest repeat is {min} minutes");
                        return Ok(Schedule {
                            zone,
                            timing: Timing::Monthly { day, at },
                        });
                    }
                    _ => bail!(
                        "use daily, weekdays, weekly with days, or monthly with day for a clock time"
                    ),
                }
                let mut prev = weekdays.last().unwrap().num_days_from_monday() as i64 - 7;
                for weekday in &weekdays {
                    let n = i64::from(weekday.num_days_from_monday());
                    ensure!(
                        (n - prev) * 1440 >= min,
                        "the shortest repeat is {min} minutes"
                    );
                    prev = n;
                }
                Timing::Weekly { days: weekdays, at }
            }
            _ => bail!("choose one: after, a dated at, an interval, or a calendar repeat with at"),
        };
        Ok(Schedule { zone, timing })
    }

    pub(crate) fn run(&self, store: &Store, session: &str, now: DateTime<Utc>) -> Result<String> {
        match self {
            Self::List {} => {
                let rows = store.work_automations(session)?;
                if rows.is_empty() {
                    return Ok("No automations scheduled in this session.".into());
                }
                Ok(rows
                    .iter()
                    .map(describe)
                    .collect::<Result<Vec<_>>>()?
                    .join("\n"))
            }
            Self::Cancel { id } => {
                ensure!(
                    store.work_automation_cancel(session, *id)?,
                    "no such automation in this session"
                );
                Ok(format!("Cancelled automation #{id}."))
            }
            Self::Create { title, prompt, .. } => {
                let schedule = self.schedule(store.setting_int("schedule.min_minutes").max(1))?;
                let next_at = schedule.next(now, None)?.context("missing first run")?;
                ensure!(next_at > now.timestamp(), "choose a future time");
                let row = store.work_automation_create(
                    session,
                    title.trim(),
                    prompt.trim(),
                    &serde_json::to_string(&schedule)?,
                    next_at,
                )?;
                describe(&row)
            }
        }
    }
}

impl Schedule {
    /// A late tick runs once and skips missed slots, without drifting from
    /// the original interval or firing twice when the clock goes back.
    fn next(&self, now: DateTime<Utc>, due: Option<i64>) -> Result<Option<i64>> {
        let ts = now.timestamp();
        let at = match &self.timing {
            Timing::Once(_) | Timing::After(_) if due.is_some() => return Ok(None),
            Timing::Once(at) => return Ok(Some(at.timestamp())),
            Timing::After(minutes) | Timing::Interval(minutes) => {
                let seconds = minutes
                    .checked_mul(60)
                    .filter(|s| *s > 0)
                    .context("invalid interval")?;
                let elapsed = (ts - due.unwrap_or(ts)).rem_euclid(seconds);
                return Ok(Some(ts + seconds - elapsed));
            }
            Timing::Weekly { at, .. } | Timing::Monthly { at, .. } => *at,
        };
        let mut date = now.with_timezone(&self.zone).date_naive();
        // Skip nonexistent dates/times (31st, spring forward). The bound
        // leaves room for a skipped month followed by a clock change.
        for _ in 0..=124 {
            let matches = match &self.timing {
                Timing::Weekly { days, .. } => days.contains(&date.weekday()),
                Timing::Monthly { day, .. } => date.day() == *day,
                _ => unreachable!(),
            };
            if matches
                && let Some(t) = self.zone.from_local_datetime(&date.and_time(at)).earliest()
                && t > now
            {
                return Ok(Some(t.timestamp()));
            }
            date = date.succ_opt().context("date out of range")?;
        }
        bail!("no matching date for this automation")
    }
}

fn describe(row: &WorkAutomation) -> Result<String> {
    let schedule: Schedule = serde_json::from_str(&row.schedule)?;
    let at = DateTime::from_timestamp(row.next_at, 0)
        .context("invalid next run")?
        .with_timezone(&schedule.zone);
    let repeat = match schedule.timing {
        Timing::Once(_) | Timing::After(_) => "once".into(),
        Timing::Interval(m) => format!("every {}", format_every(m)),
        Timing::Weekly { days, .. } if days.len() == 7 => "daily".into(),
        Timing::Weekly { days, .. } => days
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        Timing::Monthly { day, .. } => format!("monthly on day {day}"),
    };
    Ok(format!(
        "#{} {}: {repeat}; next {} {}",
        row.id,
        row.title,
        at.format("%a %F %T %:z"),
        schedule.zone
    ))
}

/// Post to the existing durable wake stream in the same transaction that
/// advances the schedule. A failed write leaves the occurrence due.
pub fn fire_due(store: &Store, now: DateTime<Utc>) -> Result<()> {
    for due in store.work_automations_due(now.timestamp())? {
        if let Err(e) = fire(store, &due, now) {
            eprintln!("Work automation #{}: {e:#}", due.id);
        }
    }
    Ok(())
}

fn fire(store: &Store, due: &WorkAutomation, now: DateTime<Utc>) -> Result<()> {
    let schedule: Schedule = serde_json::from_str(&due.schedule)?;
    let next = schedule.next(now, Some(due.next_at))?;
    let tx = store.begin()?;
    if tx.work_automation_claim(due, next)? {
        let text = format!(
            "Run this scheduled work now, once. Report the result here. Do not schedule it again.\n{}",
            due.prompt
        );
        tx.event(
            &format!("automation #{}", due.id),
            WAKE_ACTION,
            &due.conversation_id,
            json!({"text":text,"work_automation":due.id}),
        )?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn utc(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn create(timing: Value) -> Action {
        let mut args = json!({"action":"create", "title":"Invoices", "prompt":"Write the invoice summary", "timezone":"Europe/Berlin"});
        args.as_object_mut()
            .unwrap()
            .extend(timing.as_object().unwrap().clone());
        serde_json::from_value(args).unwrap()
    }

    #[test]
    fn calendar_uses_named_zone_across_clock_changes_and_short_months() -> Result<()> {
        for (timing, now, next) in [
            (
                json!({"at":"2026-12-17 09:00"}),
                "2026-12-16T08:00:00Z",
                "2026-12-17T08:00:00Z",
            ),
            (
                json!({"every":"weekdays", "at":"09:00"}),
                "2026-03-27T08:00:00Z",
                "2026-03-30T07:00:00Z",
            ),
            (
                json!({"every":"daily", "at":"02:30"}),
                "2026-03-28T01:30:00Z",
                "2026-03-30T00:30:00Z",
            ),
            (
                json!({"every":"daily", "at":"02:30"}),
                "2026-10-25T00:30:00Z",
                "2026-10-26T01:30:00Z",
            ),
            (
                json!({"every":"weekly", "days":["Fri","Wed"], "at":"14:30"}),
                "2026-12-16T15:00:00Z",
                "2026-12-18T13:30:00Z",
            ),
            (
                json!({"every":"monthly", "day":31, "at":"10:15"}),
                "2026-01-31T10:00:00Z",
                "2026-03-31T08:15:00Z",
            ),
        ] {
            let rule = create(timing).schedule(30)?;
            assert_eq!(rule.next(utc(now), None)?, Some(utc(next).timestamp()));
        }
        Ok(())
    }

    #[test]
    fn invalid_or_ambiguous_timing_is_not_silently_changed() {
        for timing in [
            json!({}),
            json!({"after":"0m"}),
            json!({"after":"30m", "every":"1h"}),
            json!({"every":"5m"}),
            json!({"every":"weekly", "at":"09:00"}),
            json!({"every":"daily", "at":"25:00"}),
            json!({"every":"monthly", "day":0, "at":"07:00"}),
            json!({"at":"2026-03-29 02:30"}),
            json!({"at":"2026-10-25 02:30"}),
        ] {
            assert!(create(timing.clone()).schedule(30).is_err(), "{timing}");
        }
        assert!(
            serde_json::from_value::<Action>(json!({"action":"cancel","id":1,"session":"another"}))
                .is_err()
        );
    }

    #[test]
    fn a_late_tick_catches_up_once_and_keeps_the_interval_until_cancelled() -> Result<()> {
        let _serial = crate::test_helpers::serial();
        hive_testutil::neutralize_runner_environment();
        let home = tempfile::tempdir()?;
        let s = Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            ..Default::default()
        })?;
        let id = "chat-invoices";
        s.chat_create(&hive_store::Conversation {
            id: id.into(),
            title: "Invoices".into(),
            mode: "work".into(),
            status: "idle".into(),
            ..Default::default()
        })?;
        let start = utc("2026-12-16T08:00:00Z");
        assert!(
            create(json!({"at":"2026-12-16 08:00"}))
                .run(&s, id, start)
                .is_err()
        );
        let action = create(json!({"every":"2h"}));
        let confirmation = action.run(&s, id, start)?;
        assert!(
            confirmation.contains("11:00:00 +01:00 Europe/Berlin"),
            "{confirmation}"
        );
        assert_eq!(
            confirmation,
            action.run(&s, id, start + chrono::Duration::minutes(1))?
        );
        assert_eq!(confirmation, Action::List {}.run(&s, id, start)?);
        let late = utc("2026-12-16T15:50:00Z");
        fire_due(&s, late)?;
        fire_due(&s, late)?;
        let rows = s.work_automations(id)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].next_at, utc("2026-12-16T16:00:00Z").timestamp());
        Action::Cancel { id: rows[0].id }.run(&s, id, late)?;
        fire_due(&s, utc("2026-12-17T16:00:00Z"))?;
        let n: i64 = s.conn()?.query_row(
            "SELECT count(*) FROM events WHERE action = 'chat.wake' AND subject = ?",
            [id],
            |r| r.get(0),
        )?;
        assert_eq!(n, 1);
        Ok(())
    }
}
