// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0

//! How far a job in another VM is, as the job itself reports it.
//!
//! GIVC starts a job and returns nothing, so the VM that runs it serves one
//! status line per job on a socket (ghaf-sfo-laptop's
//! modules/services/action-status). This module asks for that line and turns
//! a series of answers into what the progress bar shows. It starts nothing.
//!
//! Three layers, top to bottom: `parse` is the wire format, `Watch` decides
//! what a series of answers means and has no I/O in it, `follow` does the
//! asking on the GTK loop. `when_closed` keeps asking after the last word, until
//! the job itself is over.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

use crate::actions::Reporter;
use crate::config::ProgressSource;

/// Often at first, so a short job still shows its steps; then rarely, since
/// every question is a connection and a unit start in the job's VM.
const POLL_EAGER: Duration = Duration::from_millis(250);
const POLL_SETTLED: Duration = Duration::from_secs(1);
const EAGER_FOR: Duration = Duration::from_secs(5);
const ASK_TIMEOUT_SECS: u32 = 2;
/// A status line is short; anything past this is not one.
const REPLY_CAP: usize = 512;
/// What the card has room for. The rest of a longer text is dropped.
const TEXT_CAP: usize = 160;

/// What the progress card shows. Everything it shows is one of these.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// `fraction` is 0.0..=1.0, or None while the job cannot say how far it is.
    Running {
        fraction: Option<f64>,
        detail: String,
    },
    Done {
        detail: String,
    },
    Failed {
        detail: String,
    },
    /// The operator backed out of a question the job asked, or left it
    /// unanswered. Neither a success nor a fault.
    Cancelled {
        detail: String,
    },
    /// The job was started but its outcome could not be learned. Not a
    /// failure: claiming one would be as wrong as claiming success.
    Unknown {
        detail: String,
    },
}

impl Update {
    pub fn starting() -> Self {
        Update::Running {
            fraction: None,
            detail: "Starting…".to_owned(),
        }
    }

    pub fn could_not_start() -> Self {
        Update::Failed {
            detail: "Could not start".to_owned(),
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Update::Running { .. })
    }
}

/// How long a started job may stay silent. GIVC queues it through admin-vm, so
/// this is generous -- but a job that never reports must not wait forever.
const START_GRACE: Duration = Duration::from_secs(20);
/// Consecutive unanswered questions before giving up on the socket.
const MAX_MISSES: u32 = 10;
/// As actions.rs: stop claiming to know. The job is not cancelled.
const GIVE_UP: Duration = Duration::from_secs(15 * 60);
/// How long the job's own last word is preferred over its starter's error.
const STARTER_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// New for every run of the job; tells this run's "done" from the last one's.
    pub run: String,
    pub phase: Phase,
    /// None while the job cannot say how far it is.
    pub percent: Option<u8>,
    pub text: String,
    /// The job is over: it has shown the operator all it had to, and whatever
    /// dialog that was is dismissed.
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The job has not run since the VM booted.
    Idle,
    Status(Status),
}

impl Reply {
    /// The run to ignore, from an answer read BEFORE the start. None while a
    /// run is in flight: a start joins it (the kiosk restarted mid-job), so it
    /// is the one to follow.
    pub fn previous_run(&self) -> Option<&str> {
        match self {
            Reply::Status(s) if s.phase != Phase::Running => Some(&s.run),
            _ => None,
        }
    }
}

/// `none`, or `<run> <running|done|failed|cancelled> <percent|-> <text>`; an
/// outcome is followed by `-closed` once the job is over.
pub fn parse(reply: &str) -> Result<Reply, String> {
    let line = reply.lines().next().unwrap_or("").trim();
    match line {
        "none" => return Ok(Reply::Idle),
        "unknown-job" => return Err("the status service does not serve this job".to_owned()),
        _ => {}
    }

    let unparseable = || format!("unparseable status {line:?}");
    let mut fields = line.splitn(4, ' ');
    let run = fields.next().filter(|r| !r.is_empty());
    let (Some(run), Some(phase), Some(percent)) = (run, fields.next(), fields.next()) else {
        return Err(unparseable());
    };
    let (phase, closed) = match phase.strip_suffix("-closed") {
        Some(outcome) => (outcome, true),
        None => (phase, false),
    };
    let phase = match phase {
        "running" if !closed => Phase::Running,
        "done" => Phase::Done,
        "failed" => Phase::Failed,
        "cancelled" => Phase::Cancelled,
        _ => return Err(unparseable()),
    };
    let percent = match percent {
        "-" => None,
        // u32 then clamped: 250 is a job overshooting, not a line to refuse.
        p => Some(p.parse::<u32>().map_err(|_| unparseable())?.min(100) as u8),
    };
    // Shown in a label: nothing that is not text, and no more than it has room for.
    let text: String = fields
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| fit_for_a_label(*c))
        .take(TEXT_CAP)
        .collect();
    Ok(Reply::Status(Status {
        run: run.to_owned(),
        phase,
        percent,
        text,
        closed,
    }))
}

/// What one answer means for the bar.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Nothing new to show.
    Wait,
    Show(Update),
    /// The last word; stop asking.
    Finish(Update),
}

/// Turns a series of answers into bar updates. No I/O and no clock of its own,
/// so every rule below is a unit test.
pub struct Watch {
    /// The run that was current BEFORE this one was started. Its status is the
    /// previous run's, however final it looks.
    previous_run: Option<String>,
    misses: u32,
    /// Whether this run has reported at all. Once it has, only its own last
    /// word ends the watch -- never its starter's.
    reported: bool,
    /// Shown last, so an unchanged answer does not redraw the bar.
    shown: Option<Update>,
    /// Set by `starter_failed`: when to stop waiting, and what to say then.
    starter_error: Option<(Duration, String)>,
}

impl Watch {
    pub fn new(previous_run: Option<String>) -> Self {
        Self {
            previous_run,
            misses: 0,
            reported: false,
            shown: None,
            starter_error: None,
        }
    }

    /// The starter says it failed. The job's own reason is the better one, so
    /// it gets `STARTER_GRACE` to arrive; and a job that is reporting is never
    /// ended by its starter -- `givc-cli` can give up on one still running.
    pub fn starter_failed(&mut self, reason: String, elapsed: Duration) {
        self.starter_error = Some((elapsed + STARTER_GRACE, reason));
    }

    /// `elapsed` is the time since the job was started.
    pub fn observe(&mut self, answer: Result<Reply, String>, elapsed: Duration) -> Step {
        let step = self.judge(answer, elapsed);
        let silent = !self.reported && !matches!(step, Step::Finish(_));
        match &self.starter_error {
            Some((deadline, reason)) if silent && elapsed >= *deadline => {
                Step::Finish(Update::Failed {
                    detail: reason.clone(),
                })
            }
            _ => step,
        }
    }

    /// What the answer alone means; `observe` adds the starter's verdict.
    fn judge(&mut self, answer: Result<Reply, String>, elapsed: Duration) -> Step {
        let reply = match answer {
            Ok(reply) => {
                self.misses = 0;
                reply
            }
            Err(_) => {
                self.misses += 1;
                if self.misses >= MAX_MISSES {
                    return Step::Finish(unknown("Lost contact with it — check the logs"));
                }
                return Step::Wait;
            }
        };

        let status = match reply {
            Reply::Status(s) if Some(s.run.as_str()) != self.previous_run.as_deref() => s,
            // Idle, or still the previous run: this one has not reported yet.
            _ => {
                if elapsed >= START_GRACE {
                    return Step::Finish(unknown("It did not report — check the logs"));
                }
                return Step::Wait;
            }
        };

        self.reported = true;
        match status.phase {
            Phase::Done => Step::Finish(Update::Done {
                detail: status.text,
            }),
            Phase::Failed => Step::Finish(Update::Failed {
                detail: status.text,
            }),
            Phase::Cancelled => Step::Finish(Update::Cancelled {
                detail: status.text,
            }),
            Phase::Running if elapsed >= GIVE_UP => {
                Step::Finish(unknown("Still running — check the logs"))
            }
            Phase::Running => {
                let update = Update::Running {
                    fraction: status.percent.map(|p| f64::from(p) / 100.0),
                    detail: status.text,
                };
                if self.shown.as_ref() == Some(&update) {
                    return Step::Wait;
                }
                self.shown = Some(update.clone());
                Step::Show(update)
            }
        }
    }
}

/// No control characters, nor the bidi and line-break ones `is_control`
/// does not cover.
fn fit_for_a_label(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

fn unknown(detail: &str) -> Update {
    Update::Unknown {
        detail: detail.to_owned(),
    }
}

/// Ask once. `done` runs on the GTK loop with the parsed answer, or with why
/// there is none.
pub fn ask<F>(source: &ProgressSource, done: F)
where
    F: FnOnce(Result<Reply, String>) + 'static,
{
    let client = gio::SocketClient::new();
    client.set_timeout(ASK_TIMEOUT_SECS);
    let request = format!("{}\n", source.job).into_bytes();
    client.connect_to_host_async(
        &source.host,
        source.port,
        gio::Cancellable::NONE,
        move |res| {
            let conn = match res {
                Ok(c) => c,
                Err(e) => return done(Err(format!("cannot reach the status service: {e}"))),
            };
            conn.output_stream().write_all_async(
                request,
                glib::Priority::DEFAULT,
                gio::Cancellable::NONE,
                move |res| {
                    if let Err((_, e)) = res {
                        return done(Err(format!("cannot ask the status service: {e}")));
                    }
                    let istream = conn.input_stream();
                    istream.read_all_async(
                        vec![0u8; REPLY_CAP],
                        glib::Priority::DEFAULT,
                        gio::Cancellable::NONE,
                        move |res| {
                            // Moved in so the connection outlives the read.
                            let _conn = conn;
                            done(match res {
                                Ok((buf, n, _)) => parse(&String::from_utf8_lossy(&buf[..n])),
                                Err((_, e)) => {
                                    Err(format!("no reply from the status service: {e}"))
                                }
                            });
                        },
                    );
                },
            );
        },
    );
}

/// A running `follow`, so whoever started the job can say the start failed.
pub struct FollowHandle {
    watch: Rc<RefCell<Watch>>,
    started: Instant,
}

impl FollowHandle {
    /// See `Watch::starter_failed`. The ending is still `follow`'s to show.
    pub fn starter_failed(&self, reason: String) {
        self.watch
            .borrow_mut()
            .starter_failed(reason, self.started.elapsed());
    }
}

struct Following<R> {
    source: ProgressSource,
    label: String,
    reporter: R,
    watch: Rc<RefCell<Watch>>,
    started: Instant,
    on_finish: Cell<Option<Box<dyn FnOnce()>>>,
}

/// Follow a job that has just been started to its last word, showing each
/// change through `reporter`. `previous_run` is the run that was current before
/// the start -- see `Watch`. Every ending is shown here, and `on_finish` runs
/// once after it.
pub fn follow<R, F>(
    source: ProgressSource,
    previous_run: Option<String>,
    label: String,
    reporter: R,
    on_finish: F,
) -> FollowHandle
where
    R: Reporter + Clone,
    F: FnOnce() + 'static,
{
    let watch = Rc::new(RefCell::new(Watch::new(previous_run)));
    let started = Instant::now();
    poll(Rc::new(Following {
        source,
        label,
        reporter,
        watch: watch.clone(),
        started,
        on_finish: Cell::new(Some(Box::new(on_finish))),
    }));
    FollowHandle { watch, started }
}

fn poll_interval(asking_since: Instant) -> Duration {
    if asking_since.elapsed() < EAGER_FOR {
        POLL_EAGER
    } else {
        POLL_SETTLED
    }
}

/// One question after a pause, then itself again: never two in flight, and
/// nothing scheduled after the last word.
fn poll<R: Reporter + Clone>(f: Rc<Following<R>>) {
    glib::timeout_add_local_once(poll_interval(f.started), move || {
        let source = f.source.clone();
        ask(&source, move |answer| {
            if let Err(e) = &answer {
                log::warn!("button {:?}: {e}", f.label);
            }
            let step = f.watch.borrow_mut().observe(answer, f.started.elapsed());
            match step {
                Step::Wait => {}
                Step::Show(update) => f.reporter.progress(&f.label, &update),
                Step::Finish(update) => {
                    log::info!("button {:?}: {update:?}", f.label);
                    if let Update::Failed { detail } = &update {
                        f.reporter
                            .error(&crate::banner::failure_message(&f.label, detail));
                    }
                    f.reporter.progress(&f.label, &update);
                    if let Some(finish) = f.on_finish.take() {
                        finish();
                    }
                    return;
                }
            }
            poll(f);
        });
    });
}

struct Closing {
    source: ProgressSource,
    /// The run before the one waited on: its "closed" is not this one's.
    previous_run: Option<String>,
    since: Instant,
    wanted: Box<dyn Fn() -> bool>,
    done: Box<dyn FnOnce()>,
}

/// Ask until a run other than `previous_run` says it is closed, then run `done`;
/// stop asking, and never run it, once `wanted` is false.
///
/// A socket that cannot be asked is simply asked again -- `wanted` is what
/// ends the wait for a job that never says.
pub fn when_closed<W, F>(source: ProgressSource, previous_run: Option<String>, wanted: W, done: F)
where
    W: Fn() -> bool + 'static,
    F: FnOnce() + 'static,
{
    ask_if_closed(Closing {
        source,
        previous_run,
        since: Instant::now(),
        wanted: Box::new(wanted),
        done: Box::new(done),
    });
}

fn ask_if_closed(c: Closing) {
    glib::timeout_add_local_once(poll_interval(c.since), move || {
        if !(c.wanted)() {
            return;
        }
        let source = c.source.clone();
        ask(&source, move |answer| {
            let closed = matches!(&answer, Ok(Reply::Status(s))
                if s.closed && Some(s.run.as_str()) != c.previous_run.as_deref());
            if !closed {
                ask_if_closed(c);
            } else if (c.wanted)() {
                (c.done)();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_secs(1);

    fn status(run: &str, phase: Phase, percent: Option<u8>, text: &str) -> Result<Reply, String> {
        Ok(Reply::Status(Status {
            run: run.to_owned(),
            phase,
            percent,
            text: text.to_owned(),
            closed: false,
        }))
    }

    #[test]
    fn an_outcome_can_say_the_job_is_closed_as_well() {
        let closed = |line: &str| match parse(line) {
            Ok(Reply::Status(s)) => Some((s.phase, s.closed)),
            _ => None,
        };
        assert_eq!(closed("a failed - No medium"), Some((Phase::Failed, false)));
        assert_eq!(
            closed("a failed-closed - No medium"),
            Some((Phase::Failed, true))
        );
        assert_eq!(
            closed("a done-closed 100 Copied"),
            Some((Phase::Done, true))
        );
        assert_eq!(
            closed("a cancelled-closed - x"),
            Some((Phase::Cancelled, true))
        );
        assert_eq!(
            closed("a running-closed - x"),
            None,
            "a run in flight is not over"
        );
    }

    #[test]
    fn parses_a_running_line() {
        assert_eq!(
            parse("8f3a running 60 Removing mission files (96 of 160)\n"),
            status(
                "8f3a",
                Phase::Running,
                Some(60),
                "Removing mission files (96 of 160)"
            )
        );
    }

    #[test]
    fn parses_a_line_with_no_percentage_and_no_text() {
        assert_eq!(
            parse("8f3a running -"),
            status("8f3a", Phase::Running, None, "")
        );
    }

    #[test]
    fn a_job_that_has_never_run_is_idle() {
        assert_eq!(parse("none\n"), Ok(Reply::Idle));
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        for bad in [
            "",
            "8f3a",
            "8f3a paused 10 x",
            "8f3a running lots x",
            "8f3a running-closed - x",
            "8f3a -closed - x",
            "8f3a closed - x",
            "8f3a done-closed-closed - x",
            "8f3a Done-closed - x",
            "unknown-job",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} must not parse");
        }
    }

    /// The reason `previous_run` exists: without it, the bar would turn green the
    /// instant Clear is pressed a second time.
    #[test]
    fn the_previous_runs_last_word_is_not_this_runs() {
        let mut watch = Watch::new(Some("old".to_owned()));
        assert_eq!(
            watch.observe(
                status("old", Phase::Done, Some(100), "Removed 3 items"),
                SOON
            ),
            Step::Wait
        );
        assert_eq!(
            watch.observe(
                status("new", Phase::Done, Some(100), "Removed 5 items"),
                SOON
            ),
            Step::Finish(Update::Done {
                detail: "Removed 5 items".to_owned()
            })
        );
    }

    #[test]
    fn a_first_ever_run_is_followed_from_idle() {
        let mut watch = Watch::new(None);
        assert_eq!(watch.observe(Ok(Reply::Idle), SOON), Step::Wait);
        assert_eq!(
            watch.observe(status("a", Phase::Running, Some(50), "half"), SOON),
            Step::Show(Update::Running {
                fraction: Some(0.5),
                detail: "half".to_owned()
            })
        );
    }

    #[test]
    fn an_unchanged_answer_does_not_redraw() {
        let mut watch = Watch::new(None);
        let same = || status("a", Phase::Running, None, "Checking");
        assert!(matches!(watch.observe(same(), SOON), Step::Show(_)));
        assert_eq!(watch.observe(same(), SOON), Step::Wait);
    }

    #[test]
    fn a_failure_carries_the_jobs_own_reason() {
        let mut watch = Watch::new(None);
        assert_eq!(
            watch.observe(
                status(
                    "a",
                    Phase::Failed,
                    Some(40),
                    "Some files could not be removed"
                ),
                SOON
            ),
            Step::Finish(Update::Failed {
                detail: "Some files could not be removed".to_owned()
            })
        );
    }

    #[test]
    fn a_cancelled_job_ends_as_cancelled_not_as_done_or_failed() {
        let mut watch = Watch::new(None);
        assert_eq!(
            watch.observe(parse("a cancelled - Nothing was installed"), SOON),
            Step::Finish(Update::Cancelled {
                detail: "Nothing was installed".to_owned()
            })
        );
    }

    #[test]
    fn a_job_that_never_reports_is_not_waited_on_forever() {
        let mut watch = Watch::new(Some("old".to_owned()));
        assert_eq!(watch.observe(Ok(Reply::Idle), SOON), Step::Wait);
        assert!(matches!(
            watch.observe(status("old", Phase::Done, Some(100), ""), START_GRACE),
            Step::Finish(Update::Unknown { .. })
        ));
    }

    #[test]
    fn a_dead_socket_ends_in_unknown_not_in_done() {
        let mut watch = Watch::new(None);
        for _ in 1..MAX_MISSES {
            assert_eq!(watch.observe(Err("refused".to_owned()), SOON), Step::Wait);
        }
        assert!(matches!(
            watch.observe(Err("refused".to_owned()), SOON),
            Step::Finish(Update::Unknown { .. })
        ));
    }

    #[test]
    fn one_answer_forgives_the_misses_before_it() {
        let mut watch = Watch::new(None);
        for _ in 1..MAX_MISSES {
            watch.observe(Err("refused".to_owned()), SOON);
        }
        watch.observe(Ok(Reply::Idle), SOON);
        assert_eq!(watch.observe(Err("refused".to_owned()), SOON), Step::Wait);
    }

    /// `givc-cli` can fail because the job did; the job's reason is the one
    /// an operator can act on.
    #[test]
    fn the_jobs_own_reason_beats_its_starters_error() {
        let mut watch = Watch::new(None);
        watch.starter_failed("exited with code 1".to_owned(), SOON);
        assert_eq!(
            watch.observe(
                status(
                    "a",
                    Phase::Failed,
                    Some(40),
                    "Some files could not be removed"
                ),
                SOON + STARTER_GRACE
            ),
            Step::Finish(Update::Failed {
                detail: "Some files could not be removed".to_owned()
            })
        );
    }

    #[test]
    fn a_start_that_failed_ends_the_wait_with_the_starters_error() {
        let mut watch = Watch::new(None);
        watch.starter_failed("exited with code 1".to_owned(), SOON);
        assert_eq!(watch.observe(Ok(Reply::Idle), SOON), Step::Wait);
        assert_eq!(
            watch.observe(Ok(Reply::Idle), SOON + STARTER_GRACE),
            Step::Finish(Update::Failed {
                detail: "exited with code 1".to_owned()
            })
        );
    }

    #[test]
    fn a_starters_error_does_not_end_a_job_that_is_reporting() {
        let mut watch = Watch::new(None);
        let running = || status("a", Phase::Running, Some(60), "still deleting");
        assert!(matches!(watch.observe(running(), SOON), Step::Show(_)));
        watch.starter_failed("deadline exceeded".to_owned(), SOON);
        assert_eq!(watch.observe(running(), SOON + STARTER_GRACE), Step::Wait);
    }

    /// The kiosk restarted mid-job: a start joins that run, so it is the one
    /// to follow, not one to ignore.
    #[test]
    fn a_run_already_in_flight_is_followed_not_ignored() {
        let Ok(before) = status("a", Phase::Running, Some(30), "deleting") else {
            unreachable!()
        };
        assert_eq!(before.previous_run(), None);
        let mut watch = Watch::new(before.previous_run().map(str::to_owned));
        assert!(matches!(
            watch.observe(status("a", Phase::Running, Some(40), "deleting"), SOON),
            Step::Show(_)
        ));

        let Ok(finished) = status("a", Phase::Done, Some(100), "") else {
            unreachable!()
        };
        assert_eq!(finished.previous_run(), Some("a"));
    }

    #[test]
    fn a_percentage_past_100_is_clamped_and_text_is_made_safe_to_show() {
        assert_eq!(
            parse("a running 250 two\tparts\r\nnext line"),
            status("a", Phase::Running, Some(100), "twoparts")
        );
        let Ok(Reply::Status(long)) = parse(&format!("a running 1 {}", "x".repeat(400))) else {
            panic!("a long line must still parse");
        };
        assert_eq!(long.text.len(), TEXT_CAP);
        assert_eq!(
            parse("a running 1 Copied \u{202E}gol\u{2066}s\u{2069}\u{200F}\u{2028}"),
            status("a", Phase::Running, Some(1), "Copied gols"),
            "text that reorders its neighbours must not reach a label"
        );
    }

    #[test]
    fn a_job_still_running_after_the_limit_is_let_go() {
        let mut watch = Watch::new(None);
        assert!(matches!(
            watch.observe(status("a", Phase::Running, Some(10), "slow"), GIVE_UP),
            Step::Finish(Update::Unknown { .. })
        ));
    }
}
