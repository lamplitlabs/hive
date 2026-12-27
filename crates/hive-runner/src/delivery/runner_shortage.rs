//! A check GitHub cancelled because no hosted runner took its job is no
//! failure of the code, and the wake for it says so.
//!
//! GitHub Actions cancels a job it could not place on a runner of the
//! kind it asks for (`runs-on: macos-latest` while macOS arm64 runners are
//! short) and writes why only as an annotation on the job's check run:
//! "The job was not acquired by Runner of type hosted even after multiple
//! attempts". The rollup the delivery reads shows that job as `CANCELLED`
//! like any other cancelled check, and until this module the origin was
//! told to fix the code and a fix job was queued for a defect nobody had
//! shown (pull request #543, run 49758062916, job 153285779631, the
//! `Analyze (swift)` CodeQL job, 16 December 2026).
//!
//! [`shortages`] reads the annotations of each cancelled check whose page
//! is an Actions job and names the ones cancelled for want of a runner.
//! The check still counts as failed everywhere (the merge gate, the
//! reviewer, the stack's inheritance): only the words of the wake and the
//! fix job change. A check whose annotations cannot be read is taken as
//! the code's, as before.

use serde_json::Value;

use crate::landing_pr::FailedCheck;

/// A failing check GitHub cancelled because no runner took its job: its
/// name, the job's page and GitHub's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shortage {
    pub(super) name: String,
    pub(super) url: String,
    pub(super) said: String,
}

/// The check run id of an Actions job's page
/// (`https://github.com/O/R/actions/runs/RUN/job/JOB`): the job id is the
/// check run's. None for any other page (a commit status, a check another
/// app wrote).
pub(crate) fn job_of(url: &str) -> Option<u64> {
    run_and_job(url).map(|(_, job)| job)
}

/// The workflow run id of an Actions job's page, the `RUN` of
/// `https://github.com/O/R/actions/runs/RUN/job/JOB`: what `gh run rerun`
/// takes. None for any other page.
pub(crate) fn run_of(url: &str) -> Option<u64> {
    run_and_job(url).map(|(run, _)| run)
}

fn run_and_job(url: &str) -> Option<(u64, u64)> {
    let (_, rest) = url.split_once("/actions/runs/")?;
    let mut segs = rest.split('/');
    let run = segs.next()?.parse::<u64>().ok()?;
    if segs.next()? != "job" {
        return None;
    }
    let job = segs.next()?;
    let job = job.split(['?', '#']).next().unwrap_or(job);
    Some((run, job.parse().ok()?))
}

/// The workflow runs that hold the jobs of `shortages`, each once, in the
/// order first named: the runs whose failed jobs `gh run rerun --failed`
/// runs again.
pub(super) fn runs_of(shortages: &[Shortage]) -> Vec<u64> {
    let mut runs = Vec::new();
    for run in shortages.iter().filter_map(|c| run_of(&c.url)) {
        if !runs.contains(&run) {
            runs.push(run);
        }
    }
    runs
}

/// GitHub's words, among a check run's annotations, saying that no runner
/// took the job: "The job was not acquired by Runner of type hosted even
/// after multiple attempts", "... not acquired by Hosted Runner ...", "No
/// hosted runner ...". None when the annotations say nothing of the sort.
pub(crate) fn shortage_said(annotations: &Value) -> Option<String> {
    annotations.as_array()?.iter().find_map(|a| {
        let message = a.get("message").and_then(Value::as_str)?.trim();
        let low = message.to_ascii_lowercase();
        let short = (low.contains("not acquired by") && low.contains("runner"))
            || low.contains("no hosted runner");
        short.then(|| message.to_string())
    })
}

/// The failing checks of `failed` that GitHub cancelled for want of a
/// runner, asked of the forge through `annotations` (a check run id to
/// its annotations). Only a `CANCELLED` check with an Actions job page is
/// asked; a failure to read one leaves that check the code's.
pub(super) fn shortages(
    failed: &[FailedCheck],
    annotations: &mut dyn FnMut(u64) -> Result<Value, String>,
) -> Vec<Shortage> {
    failed
        .iter()
        .filter(|c| c.conclusion == "CANCELLED")
        .filter_map(|c| {
            let job = job_of(&c.url)?;
            let said = shortage_said(&annotations(job).ok()?)?;
            Some(Shortage {
                name: c.name.clone(),
                url: c.url.clone(),
                said,
            })
        })
        .collect()
}

/// `Analyze (swift) (https://...)`, `a (u1) and b (u2)`.
pub(super) fn named(shortages: &[Shortage]) -> String {
    let each: Vec<String> = shortages
        .iter()
        .map(|c| {
            if c.url.is_empty() {
                c.name.clone()
            } else {
                format!("{} ({})", c.name, c.url)
            }
        })
        .collect();
    match each.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The capacity notice for a head whose every failing check GitHub
/// cancelled for want of a runner: which jobs, where, GitHub's words, and
/// that nothing shows the code broken - while the checks still count as
/// failed.
pub(super) fn notice(number: i64, url: &str, short: &str, shortages: &[Shortage]) -> String {
    let said = shortages
        .first()
        .map(|c| format!(" (GitHub: \"{}\")", c.said))
        .unwrap_or_default();
    let (it, was) = if shortages.len() == 1 {
        ("its job", "was")
    } else {
        ("their jobs", "were")
    };
    format!(
        "Checks did not run on pull request #{number} ({url}) at {short}: {} {was} cancelled because no GitHub-hosted runner took {it}{said}. \
         That is GitHub's runner capacity, not the code: no check shows this work broken, so there is nothing to fix and no fix job is queued. \
         A cancelled check still counts as failed: the pull request merges only once it runs again and passes.",
        named(shortages)
    )
}

/// The sentence a code-fix wake adds for the failing checks among its own
/// that GitHub cancelled for want of a runner.
pub(super) fn aside(shortages: &[Shortage]) -> String {
    if shortages.is_empty() {
        return String::new();
    }
    let was = if shortages.len() == 1 { "was" } else { "were" };
    format!(
        " Of these, {} {was} cancelled because no GitHub-hosted runner took the job: that is GitHub's capacity, not the code, and it still counts as failed.",
        named(shortages)
    )
}

/// GitHub's annotations on the cancelled `Analyze (swift)` job of pull
/// request #543 (run 49758062916, job 153285779631), as the API answered
/// them on 16 December 2026.
#[cfg(test)]
pub(crate) const PR543_ANNOTATIONS: &str = include_str!("testdata/pr543-annotations.json");
/// That job's page, as the rollup's `detailsUrl` names it.
#[cfg(test)]
pub(crate) const PR543_JOB: &str =
    "https://github.com/lamplitlabs/hive/actions/runs/49758062916/job/153285779631";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(name: &str, conclusion: &str, url: &str) -> FailedCheck {
        FailedCheck {
            name: name.into(),
            conclusion: conclusion.into(),
            url: url.into(),
        }
    }

    #[test]
    fn an_actions_job_page_names_its_check_run() {
        assert_eq!(job_of(PR543_JOB), Some(153285779631));
        assert_eq!(job_of(&format!("{PR543_JOB}?pr=543")), Some(153285779631));
        assert_eq!(run_of(PR543_JOB), Some(49758062916));
        assert_eq!(run_of("https://github.com/o/r/runs/153286165130"), None);
        let at = |url: &str| Shortage {
            name: "a".into(),
            url: url.into(),
            said: "x".into(),
        };
        assert_eq!(
            runs_of(&[
                at(PR543_JOB),
                at("https://github.com/o/r/actions/runs/49758062916/job/2"),
                at("https://github.com/o/r/actions/runs/5/job/6"),
            ]),
            [49758062916, 5]
        );
        assert_eq!(job_of("https://github.com/o/r/runs/153286165130"), None);
        assert_eq!(job_of("https://ci.example.com/build/7"), None);
        assert_eq!(job_of(""), None);
    }

    #[test]
    fn the_pr543_annotations_say_no_runner_took_the_job() {
        let annotations: Value = serde_json::from_str(PR543_ANNOTATIONS).expect("fixture");
        assert_eq!(
            shortage_said(&annotations).as_deref(),
            Some("The job was not acquired by Runner of type hosted even after multiple attempts")
        );
        for words in [
            "The job was not acquired by Hosted Runner",
            "No hosted runner is available for this job",
        ] {
            assert!(
                shortage_said(&json!([{"message": words}])).is_some(),
                "{words}"
            );
        }
        for words in [
            "Process completed with exit code 101.",
            "The operation was canceled.",
            "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.",
        ] {
            assert!(
                shortage_said(&json!([{"message": words}])).is_none(),
                "{words}"
            );
        }
        assert!(shortage_said(&json!({"message": "Not Found"})).is_none());
    }

    #[test]
    fn only_a_cancelled_actions_job_is_asked_and_a_failed_one_stays_the_codes() {
        let failed = [
            check("Analyze (swift)", "CANCELLED", PR543_JOB),
            check(
                "build",
                "FAILURE",
                "https://github.com/o/r/actions/runs/1/job/2",
            ),
            check(
                "lint",
                "CANCELLED",
                "https://github.com/o/r/actions/runs/1/job/3",
            ),
            check("ci/legacy", "ERROR", "https://ci.example.com/7"),
            check(
                "unread",
                "CANCELLED",
                "https://github.com/o/r/actions/runs/1/job/4",
            ),
        ];
        let mut asked = Vec::new();
        let got = shortages(&failed, &mut |job| {
            asked.push(job);
            match job {
                153285779631 => Ok(serde_json::from_str(PR543_ANNOTATIONS).expect("fixture")),
                3 => Ok(json!([{"message": "The operation was canceled."}])),
                _ => Err("gh api failed: HTTP 502".into()),
            }
        });
        assert_eq!(
            asked,
            [153285779631, 3, 4],
            "never a FAILURE, never a status"
        );
        assert_eq!(
            got,
            [Shortage {
                name: "Analyze (swift)".into(),
                url: PR543_JOB.into(),
                said:
                    "The job was not acquired by Runner of type hosted even after multiple attempts"
                        .into(),
            }]
        );
    }

    #[test]
    fn the_notice_names_the_job_with_its_link_and_no_fix() {
        let one = shortages(
            &[check("Analyze (swift)", "CANCELLED", PR543_JOB)],
            &mut |_| Ok(serde_json::from_str(PR543_ANNOTATIONS).expect("fixture")),
        );
        let text = notice(
            543,
            "https://github.com/lamplitlabs/hive/pull/543",
            "7dbfadee7634",
            &one,
        );
        assert!(
            text.starts_with("Checks did not run on pull request #543 (https://github.com/lamplitlabs/hive/pull/543) at 7dbfadee7634: Analyze (swift) (https://github.com/lamplitlabs/hive/actions/runs/49758062916/job/153285779631) was cancelled because no GitHub-hosted runner took its job"),
            "{text}"
        );
        assert!(text.contains("not the code"), "{text}");
        assert!(text.contains("no fix job is queued"), "{text}");
        assert!(text.contains("still counts as failed"), "{text}");
        assert!(!text.contains("A fix on"), "{text}");
        let two = [
            one[0].clone(),
            Shortage {
                name: "b".into(),
                url: "u".into(),
                said: "x".into(),
            },
        ];
        assert_eq!(
            named(&two),
            format!("Analyze (swift) ({PR543_JOB}) and b (u)")
        );
        assert!(
            notice(1, "u", "s", &two)
                .contains("were cancelled because no GitHub-hosted runner took their jobs")
        );
        assert_eq!(aside(&[]), "");
        assert!(aside(&one).contains("still counts as failed"));
    }
}
