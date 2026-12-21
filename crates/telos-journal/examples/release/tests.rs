//! Each call drops the worker and reopens the files. Inject time to test the
//! exact deadline without sleeping. One test also kills a separate worker.
#![allow(clippy::unwrap_used)]

use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Release {
    dir: PathBuf,
    scan: String,
    review: String,
}

impl Release {
    fn start(id: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("telos-release-{}-{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        worker(&dir, &["start", id, "web@abc"], || 100, false).unwrap();
        let store = open(&dir.join("release.journal")).unwrap();
        let (run, _) = Run::recover(&program().unwrap(), store, &bindings()).unwrap();
        let pending = run.pending();
        assert_eq!(pending.len(), 3);
        let key =
            |name| pending.iter().find(|op| op.operation == name).unwrap().correlation.to_string();
        Self { dir, scan: key("Check"), review: key("Receive") }
    }

    fn tick(&self, time: u64, args: &[&str]) -> Result<Status> {
        worker(&self.dir, args, || time, false)
    }

    fn finished(&self, status: Status, outcome: Outcome) {
        assert_eq!(status, Status::Finished(outcome));
        let journal = self.dir.join("release.journal");
        let before = fs::read(&journal).unwrap();
        assert_eq!(self.tick(999, &["poll"]).unwrap(), status);
        assert_eq!(self.tick(999, &["verify"]).unwrap(), status);
        assert_eq!(fs::read(journal).unwrap(), before);
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn failure(tag: &str) -> Outcome {
    Outcome::Done(HostValue::err(HostValue::error(tag, vec![])))
}

#[test]
fn timeout_survives_restarts_and_wins_at_the_deadline() {
    let run = Release::start("timeout");
    assert!(matches!(run.tick(399, &[]).unwrap(), Status::Waiting(_)));
    let expired = run.tick(400, &["approve", &run.review]).unwrap();
    run.finished(expired, failure("Expired"));
    assert!(run.tick(401, &["pass", &run.scan]).is_err());
    assert!(!run.dir.join("registry").exists());
}

#[test]
fn a_missing_armed_timer_does_not_restart_the_clock() {
    let run = Release::start("lost-timer");
    fs::remove_file(run.dir.join("timer")).unwrap();
    assert!(run.tick(200, &["approve", &run.review]).is_err());
}

#[test]
fn only_the_matching_decision_can_advance_the_review() {
    let run = Release::start("review");
    let journal = run.dir.join("release.journal");
    let before = fs::read(&journal).unwrap();
    let mut stale: Correlation = run.review.parse().unwrap();
    stale.input = run.scan.parse::<Correlation>().unwrap().input;
    assert!(run.tick(105, &["approve", &stale.to_string()]).is_err());
    assert!(run.tick(106, &["approve", &run.scan]).is_err());
    assert_eq!(fs::read(journal).unwrap(), before);
    run.tick(399, &["approve", &run.review]).unwrap();
    assert!(run.tick(400, &["deny", &run.review]).is_err());
    // Approval already withdrew the timer. The scan may finish after its deadline.
    let done = run.tick(500, &["pass", &run.scan]).unwrap();
    run.finished(done, Outcome::Done(HostValue::ok(HostValue::string("receipt-review/0/0"))));
}

#[test]
fn rejected_and_cancelled_releases_withdraw_the_other_requests() {
    for (action, outcome) in [
        ("deny", failure("Denied")),
        ("fail", failure("UnsafeArtifact")),
        ("cancel", Outcome::Cancelled),
    ] {
        let run = Release::start(action);
        let (key, late) = if action == "fail" {
            (&run.scan, ["approve", run.review.as_str()])
        } else {
            (&run.review, ["pass", run.scan.as_str()])
        };
        let status = run.tick(110, &[action, key]).unwrap();
        run.finished(status, outcome);
        assert!(run.tick(111, &late).is_err());
        assert!(!run.dir.join("registry").exists());
    }
}

#[test]
fn crash_and_reconcile_after_publication() {
    // The child exits inside publish(), without committing the Telos answer.
    const CHILD: &str = "TELOS_RELEASE_CRASH_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let key = std::env::var("TELOS_RELEASE_APPROVAL").unwrap();
        worker(Path::new(&dir), &["approve", &key], || 200, true).unwrap();
        panic!("expected the publishing worker to terminate");
    }
    let run = Release::start("publish");
    run.tick(150, &["pass", &run.scan]).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::crash_and_reconcile_after_publication"])
        .env(CHILD, &run.dir)
        .env("TELOS_RELEASE_APPROVAL", &run.review)
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(75), "{child:?}");
    let registry = run.dir.join("registry");
    let before = fs::read(&registry).unwrap();
    let Status::Waiting(op) = run.tick(500, &["verify"]).unwrap() else { panic!() };
    assert_eq!(op.operation, "Publish");
    assert_eq!(op.delivery, Delivery::MaybeDelivered(1));
    // An unavailable provider must not cause a fresh dispatch.
    let offline = run.dir.join("offline");
    fs::rename(&registry, &offline).unwrap();
    assert!(run.tick(500, &[]).is_err());
    assert!(!registry.exists());
    fs::rename(offline, &registry).unwrap();
    let done = run.tick(500, &[]).unwrap();
    run.finished(done, Outcome::Done(HostValue::ok(HostValue::string("receipt-publish/0/0"))));
    assert_eq!(fs::read(&registry).unwrap(), before);
    assert_eq!(open(&registry).unwrap().records().unwrap().len(), 1);
}
