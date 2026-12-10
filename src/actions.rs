// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// Running a button's action and reporting what happened -- to the banner and to
// the journal with the full argv. A kiosk that silently does nothing leaves the
// operator with no desktop, launcher or terminal to diagnose from.
//
// Plain (non-singleton) buttons never block on the child, and never kill it:
// an `exec` action runs the application itself, and `cosmic-settings network`
// exits when the operator closes the window, possibly an hour later. Spawn,
// report a non-zero exit, otherwise stay quiet. stdout/stderr are inherited so
// they land in the journal under the kiosk's own unit.
//
// A `single_instance` button is different: `launch_singleton` keeps the
// button locked until its window actually appears (or a grace period
// elapses), not merely until the process exits -- see its own doc comment.

use gtk::gio;
use gtk::gio::prelude::CancellableExt;
use gtk::glib;

use crate::config::{Action, AwaitJob, ProgressSource, SingleInstance};
use crate::jobstatus::{self, Update};
use crate::toplevels::{self, Activation};

/// How often to ask whether the job is still registered.
const POLL_SECONDS: u32 = 2;
/// Give up watching after this long and say so. The job is not cancelled -- we
/// simply stop claiming to know, which is better than a banner that never
/// resolves.
const POLL_GIVE_UP_SECONDS: u32 = 15 * 60;

/// How the caller is told what happened.
pub trait Reporter: 'static {
    fn info(&self, message: &str);
    fn error(&self, message: &str);
    /// How far a running job is. Default: nowhere to show it.
    fn progress(&self, _job: &str, _update: &Update) {}
    /// The job is over: any dialog of its own is dismissed, so a failure
    /// still on show need not stay its full time.
    fn job_closed(&self, _job: &str) {}
}

/// One button's "a run is already in flight" flag.
///
/// Without it every press spawns another process, and for a button whose child
/// IS a window that is one window per press -- three stacked cosmic-applet-power
/// windows was the report that prompted this. Cleared when the child exits, or
/// for an awaited GIVC action when the job is over (`release_after`), so a second
/// press cannot re-queue an install that is still running. For a
/// `single_instance` button this is different again: normally both of its
/// kinds clear on the same event, once the window it started actually appears
/// (or a grace period elapses) -- `argv_exits_quickly` only changes *when*
/// that wait starts, not what ends it. The one exception is an `exec` target
/// crashing before its window ever appears, which unlocks within about one
/// poll interval instead of waiting out the full grace period, since the
/// crash is itself proof nothing is coming; see `launch_singleton`.
///
/// For a `single_instance` button this also covers the compositor check
/// itself: that check is asynchronous too (a background thread, see
/// `toplevels::check_and_activate_async`), and without `busy` a rapid double
/// press could start two checks that both conclude "not open yet" and launch
/// twice.
#[derive(Clone, Default)]
pub struct Busy(std::rc::Rc<std::cell::Cell<bool>>);

impl Busy {
    pub fn new() -> Self {
        Self::default()
    }
    // pub(crate), not private: shared.rs's own tests need to observe the
    // identity `busy_for` promises without a compositor or GTK involved.
    pub(crate) fn set(&self, v: bool) {
        self.0.set(v);
    }
    pub(crate) fn get(&self) -> bool {
        self.0.get()
    }
}

/// Spawn `argv`, reporting a spawn failure through `reporter` and returning
/// `None`. Shared by every path that ends in actually starting something.
fn spawn_or_report<R: Reporter>(
    argv: &[String],
    label: &str,
    reporter: &R,
) -> Option<gio::Subprocess> {
    let refs: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    // NONE: inherit stdout and stderr, so the child's own diagnostics go to
    // the journal rather than into a buffer only we can see.
    match gio::Subprocess::newv(&refs, gio::SubprocessFlags::NONE) {
        Ok(p) => Some(p),
        Err(e) => {
            // Almost always "no such file": a store path that did not make it
            // into the VM, or a typo in the nix module.
            log::error!("button {label:?}: spawn failed: {e}; argv was {argv:?}");
            reporter.error(&format!("{label} could not start: {e}"));
            None
        }
    }
}

/// Spawn `argv` and track it through to completion: clears `busy` when the
/// child exits (after `await_job` finishes watching, if there is one), and on
/// spawn failure too, so a failed launch never leaves a button wedged.
///
/// Shared by the plain launch path and by a `single_instance` button once its
/// compositor check has concluded there is nothing to raise.
fn spawn_and_track<R: Reporter + Clone>(
    argv: Vec<String>,
    label: String,
    reporter: R,
    busy: Busy,
    await_job: Option<AwaitJob>,
) {
    log::info!("button {label:?}: exec {argv:?}");
    reporter.info(&format!("Starting {label}…"));

    let Some(proc) = spawn_or_report(&argv, &label, &reporter) else {
        busy.set(false);
        return;
    };
    busy.set(true);

    proc.wait_check_async(gio::Cancellable::NONE, move |result| match result {
        Ok(()) => {
            // Either it did its job and exited, or the operator closed the
            // window. Both are unremarkable, and a banner here would pop up
            // long after the press that caused it.
            log::info!("button {label:?}: child exited cleanly");
            // For a GIVC job this only means "queued". The work is still
            // running in the other VM, so stay busy until the job is gone.
            if let Some(job) = await_job {
                watch_job(job, label, reporter, busy);
            } else {
                busy.set(false);
            }
        }
        Err(e) => {
            log::error!("button {label:?}: {e}");
            // Keep the banner readable; the journal has the child's own output.
            let msg = e.to_string();
            let brief: String = msg.chars().take(160).collect();
            reporter.error(&format!("{label} failed: {brief}"));
            // A failed run must not leave the button wedged.
            busy.set(false);
        }
    });
}

/// Start a job that reports its own progress, and follow it to its last word.
///
/// The job is started with the same argv `spawn_and_track` would use; the
/// difference is who says how it ended. `busy` is cleared on every ending.
/// An awaited job stays busy past its last word, until it is over
/// (`release_after`): the bar is settled by then, but the job may still be
/// showing a dialog in its own VM, and a second press would stack another
/// run on it.
fn spawn_and_follow<R: Reporter + Clone>(
    argv: Vec<String>,
    label: String,
    reporter: R,
    busy: Busy,
    source: ProgressSource,
    await_job: Option<AwaitJob>,
) {
    busy.set(true);
    reporter.progress(&label, &Update::starting());

    // Asked BEFORE starting: the run current now is the previous one, and
    // knowing it is what keeps its "done" from being taken for this run's.
    let asked = source.clone();
    jobstatus::ask(&asked, move |before| {
        let baseline = match before {
            Ok(reply) => reply.previous_run().map(str::to_owned),
            Err(e) => {
                // The bar is the extra; the job must run without it.
                log::warn!("button {label:?}: no progress will be shown: {e}");
                spawn_and_track(
                    argv,
                    label.clone(),
                    reporter.clone(),
                    busy.clone(),
                    await_job,
                );
                // Still busy means it started; a failed spawn has said so itself.
                let outcome = if busy.get() {
                    Update::Unknown {
                        detail: "Started, but its progress cannot be read".to_owned(),
                    }
                } else {
                    Update::Failed {
                        detail: "Could not start".to_owned(),
                    }
                };
                reporter.progress(&label, &outcome);
                return;
            }
        };

        log::info!("button {label:?}: exec {argv:?}");
        reporter.info(&format!("Starting {label}…"));
        let Some(proc) = spawn_or_report(&argv, &label, &reporter) else {
            reporter.progress(
                &label,
                &Update::Failed {
                    detail: "Could not start".to_owned(),
                },
            );
            busy.set(false);
            return;
        };

        let follow = jobstatus::follow(
            source.clone(),
            baseline.clone(),
            label.clone(),
            reporter.clone(),
            {
                let (label, reporter) = (label.clone(), reporter.clone());
                move || match await_job {
                    Some(job) => release_after(job, source, baseline, label, reporter, busy),
                    None => busy.set(false),
                }
            },
        );

        // The ending is `follow`'s either way: a clean exit only means
        // queued, and after a failed one the job may still have said why.
        proc.wait_check_async(gio::Cancellable::NONE, move |result| match result {
            Ok(()) => log::info!("button {label:?}: child exited cleanly"),
            Err(e) => {
                log::error!("button {label:?}: {e}");
                follow.starter_failed(e.to_string().chars().take(160).collect());
            }
        });
    });
}

/// Run `action`, reporting progress and outcome through `reporter`. With
/// `progress`, the job's own reports drive a progress bar as well.
pub fn dispatch<R: Reporter + Clone>(
    action: &Action,
    label: &str,
    reporter: &R,
    busy: &Busy,
    progress: Option<&ProgressSource>,
) {
    let mut await_job: Option<AwaitJob> = None;
    let (argv, single_instance): (Vec<String>, Option<SingleInstance>) = match action {
        Action::Exec {
            argv,
            single_instance,
        } => (argv.clone(), single_instance.clone()),
        Action::Givc {
            argv,
            target,
            await_job: job,
            single_instance,
        } => {
            log::info!("button {label:?} targets {target}");
            await_job = job.clone();
            (argv.clone(), single_instance.clone())
        }
        // The fan handles a trigger's presses, so reaching here means it was
        // rendered in the grid -- which config::partition never does. Log rather
        // than panic; the operator keeps a working kiosk.
        Action::Menu => {
            log::warn!("button {label:?} is a menu trigger but was pressed as an ordinary button");
            return;
        }
        // ui.rs / radial.rs bind a Set Time button to its own card and never
        // call dispatch for it; reaching here is a wiring bug, not a config one.
        Action::SetTime { .. } => {
            log::warn!("button {label:?} is a Set Time button but was dispatched");
            return;
        }
        Action::Unsupported { reason } => {
            // Not an error to shout about — it is a configuration problem the
            // operator can do nothing about. Say precisely what is wrong so
            // whoever reads the photo of the screen knows where to look.
            log::warn!("button {label:?} pressed but not configured: {reason}");
            reporter.error(&format!("{label} is not configured: {reason}"));
            return;
        }
    };

    // A press while the last run -- or the last compositor check, below -- is
    // still going is a press the operator has already made.
    if busy.get() {
        log::info!("button {label:?} pressed while its previous run is still going; ignoring");
        // A single_instance button's busy window never overlaps with its
        // window actually being open and idle -- it's cleared the moment a
        // raise succeeds (see bring_to_front_or_launch), so "is already
        // open" would be wrong here: what's actually happening is the
        // compositor check or the launch itself, still in flight.
        let message = if single_instance.is_some() {
            format!("{label} is still starting…")
        } else if progress.is_some() || await_job.is_some() {
            // A job, not a window: nothing is "open".
            format!("{label} is still running…")
        } else {
            format!("{label} is already open")
        };
        reporter.info(&message);
        return;
    }

    if let Some(si) = single_instance {
        bring_to_front_or_launch(si, argv, label.to_owned(), reporter.clone(), busy.clone());
        return;
    }

    // config.rs only leaves a source on a GIVC job, so this cannot be reached
    // for a window or for something that runs nothing.
    if let Some(source) = progress {
        spawn_and_follow(
            argv,
            label.to_owned(),
            reporter.clone(),
            busy.clone(),
            source.clone(),
            await_job,
        );
        return;
    }

    spawn_and_track(
        argv,
        label.to_owned(),
        reporter.clone(),
        busy.clone(),
        await_job,
    );
}

/// A `single_instance` launcher's press: ask cosmic-comp directly whether its
/// window already exists, and either raise it or launch fresh -- never both.
///
/// GIVC cannot answer "is this app's window open": its `run-flatpak-app@N`
/// unit numbers are reused slots, not identities, so a launcher whose number
/// happens to have been recycled from a *different*, since-closed launcher
/// would otherwise be reported as already running. Asking the compositor
/// sidesteps that entirely -- it is the one thing that actually knows what is
/// on screen, keyed on `window_app_id` rather than a unit number.
///
/// Runs the check on a background thread (see
/// `toplevels::check_and_activate_async`) so a slow or unreachable
/// compositor cannot freeze the kiosk; `busy` covers the gap.
fn bring_to_front_or_launch<R: Reporter + Clone>(
    si: SingleInstance,
    argv: Vec<String>,
    label: String,
    reporter: R,
    busy: Busy,
) {
    busy.set(true);
    let app_id = si.window_app_id;
    let argv_exits_quickly = si.argv_exits_quickly;
    toplevels::check_and_activate_async(app_id.clone(), move |result| {
        if should_launch(&result) {
            if let Activation::Unavailable(reason) = &result {
                // Fails open: one compositor call failing must not
                // permanently refuse to launch this button. The cost is a
                // possible duplicate window, same trade-off the rest of
                // this module makes elsewhere.
                log::warn!(
                    "button {label:?}: could not check for an existing window ({reason}); \
                     launching anyway"
                );
            } else {
                log::info!("button {label:?}: no matching window; launching");
            }
            launch_singleton(argv, label, reporter, busy, app_id, argv_exits_quickly);
        } else {
            // `activate` has no reply -- cosmic-comp could decline, or the
            // window could close in the gap between this check and the
            // request landing -- so this only claims to have asked, not
            // that the window is confirmed on screen.
            log::info!("button {label:?}: asked the compositor to bring its window to the front");
            reporter.info(&format!("{label} is already open"));
            busy.set(false);
        }
    });
}

/// Whether `bring_to_front_or_launch` should launch after this `Activation`.
/// Pulled out on its own because it is the one piece of that function with a
/// meaningful branch to get wrong, and unlike the rest -- which needs a live
/// compositor -- this needs nothing but the enum.
fn should_launch(result: &Activation) -> bool {
    !matches!(result, Activation::Activated)
}

/// A `single_instance` launcher's actual launch, once the compositor check
/// found nothing to raise. Keeps `busy` set until the window it just started
/// actually appears (or a grace period elapses) -- not merely until `argv`
/// exits, because what that means differs by action kind. Clearing `busy`
/// too early reopens the exact bug `single_instance` exists to close: a
/// second press in the gap sees no window either, via the same check, and
/// starts a second copy -- reachable in the few seconds right after every
/// single press, which is exactly when an operator is likely to press again
/// because nothing is on screen yet.
///
/// Exception: an `exec` target that crashes before its window ever appears
/// cancels the still-running poll instead of waiting out the grace period,
/// unlocking within about one poll interval rather than up to `LAUNCH_GRACE`
/// later -- the process's own exit is proof positive nothing is coming, so
/// there is nothing left for that poll to usefully wait for, or for the
/// compositor to keep being asked about. See `crash_reported` and
/// `poll_cancellable` below.
fn launch_singleton<R: Reporter + Clone>(
    argv: Vec<String>,
    label: String,
    reporter: R,
    busy: Busy,
    app_id: String,
    argv_exits_quickly: bool,
) {
    log::info!("button {label:?}: exec {argv:?}");
    reporter.info(&format!("Starting {label}…"));

    let Some(proc) = spawn_or_report(&argv, &label, &reporter) else {
        busy.set(false);
        return;
    };

    // Set once the window is confirmed on screen, so a process exit AFTER
    // that point (the operator closing the app, possibly hours later) is
    // never mistaken for a launch failure -- see the `exec` branch below.
    let window_appeared = std::rc::Rc::new(std::cell::Cell::new(false));

    // Holds wait_for_window_async's own Cancellable once watch_window has
    // actually called it. Lets the exec branch's own process-exit watcher,
    // below, cancel the still-running poll the moment a crash is positive
    // proof no window is coming, instead of waiting out the full
    // LAUNCH_GRACE for the poll to notice on its own.
    let poll_cancellable: std::rc::Rc<std::cell::RefCell<Option<gio::Cancellable>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    // Set once the exec branch's own process-exit watcher (below) has
    // already reported a crash-before-window-appeared error directly to the
    // operator and cancelled the poll. Read by watch_window's own "no
    // window appeared" branch so a now-redundant "taking a while" banner
    // does not land on top of a specific error the operator already saw.
    // Stays false for the entire argv_exits_quickly path -- that branch's
    // own failure case is handled completely by its own Err arm and never
    // touches this flag.
    let crash_reported = std::rc::Rc::new(std::cell::Cell::new(false));

    let watch_window = {
        let label = label.clone();
        let busy = busy.clone();
        let reporter = reporter.clone();
        let window_appeared = window_appeared.clone();
        let crash_reported = crash_reported.clone();
        let poll_cancellable = poll_cancellable.clone();
        move || {
            log::info!("button {label:?}: child queued; waiting for its window");
            let cancellable = toplevels::wait_for_window_async(app_id, move |appeared| {
                if appeared {
                    log::info!("button {label:?}: window appeared");
                    window_appeared.set(true);
                } else if crash_reported.get() {
                    // The exec branch's own process-exit watcher already
                    // reported a specific crash error the moment the
                    // process died, and cancelled this poll then -- this
                    // generic timeout banner would only replace that with
                    // something vaguer.
                    log::info!(
                        "button {label:?}: no window appeared, but its crash was already \
                         reported; not repeating"
                    );
                } else {
                    log::warn!(
                        "button {label:?}: no window appeared within the grace period; \
                         unlocking anyway"
                    );
                    // Otherwise "Starting {label}…" from above is the last
                    // thing the operator ever sees -- nothing supersedes it,
                    // so a slow or failed launch reads as one that is still
                    // in progress forever.
                    reporter.info(&format!("{label} is taking a while — check the logs"));
                }
                // Idempotent: the exec branch's own watcher, below, may
                // already have cleared this the moment it detected the
                // crash, well before this grace-period poll gives up on its
                // own.
                busy.set(false);
            });
            *poll_cancellable.borrow_mut() = Some(cancellable);
        }
    };

    if argv_exits_quickly {
        // givc-app: argv is givc-cli, a proxy that exits once the unit is
        // queued in flatpak-vm, well before its surface is forwarded and
        // mapped -- waiting for it first is instant, and it is also the one
        // chance to report a launch request that failed outright (e.g.
        // flatpak-vm unreachable) before polling for a window that was never
        // going to appear.
        proc.wait_check_async(gio::Cancellable::NONE, move |result| match result {
            Ok(()) => watch_window(),
            Err(e) => {
                log::error!("button {label:?}: {e}");
                let msg = e.to_string();
                let brief: String = msg.chars().take(160).collect();
                reporter.error(&format!("{label} failed: {brief}"));
                busy.set(false);
            }
        });
    } else {
        // exec: argv IS the application, and does not exit until the
        // operator closes it -- waiting for that first would mean busy never
        // clears while the window is merely minimized. Poll for the window
        // immediately instead. The process is still watched, but a failure
        // is only reported if the window never appeared: after that point a
        // nonzero exit is just the operator closing the app, not a launch
        // failure, and reporting it hours later would be a lie about what
        // just happened.
        proc.wait_check_async(gio::Cancellable::NONE, {
            let label = label.clone();
            let reporter = reporter.clone();
            let window_appeared = window_appeared.clone();
            let crash_reported = crash_reported.clone();
            let poll_cancellable = poll_cancellable.clone();
            move |result| {
                let Err(e) = result else {
                    return;
                };
                log::warn!("button {label:?}: launch process exited abnormally: {e}");
                if window_appeared.get() {
                    return;
                }
                let msg = e.to_string();
                let brief: String = msg.chars().take(160).collect();
                reporter.error(&format!("{label} failed to start: {brief}"));
                // The true outcome is already known -- cancel the
                // still-running poll rather than leaving it to hammer the
                // compositor for the rest of LAUNCH_GRACE only to arrive at
                // the same conclusion, more slowly and less precisely.
                // Deliberately NOT clearing `busy` here too: leaving that to
                // the poll's own (now fast, thanks to cancellation) delivery
                // keeps exactly one place on this path that clears it, so a
                // caller waiting on the flag and a background source waiting
                // to be cleaned up can never observe one without the other.
                crash_reported.set(true);
                if let Some(c) = poll_cancellable.borrow().as_ref() {
                    c.cancel();
                }
            }
        });
        watch_window();
    }
}

/// How watching a GIVC job ended.
enum JobEnd {
    /// It left the registry, or is listed there as ended.
    Gone,
    /// Still registered after `POLL_GIVE_UP_SECONDS`.
    StillRunning,
    /// The registry could not be asked.
    LostTrack,
}

/// Poll the GIVC registry until `job.app` is no longer running, or until that
/// can no longer be learned. `done` runs once, with how it ended and the
/// seconds waited. Once `wanted` is false the polling stops and `done` never
/// runs.
fn after_job_ends<W, F>(job: AwaitJob, wanted: W, done: F)
where
    W: Fn() -> bool + 'static,
    F: FnOnce(JobEnd, u32) + 'static,
{
    let mut waited = 0u32;
    let mut done = Some(done);
    glib::timeout_add_seconds_local(POLL_SECONDS, move || {
        if !wanted() {
            return glib::ControlFlow::Break;
        }
        waited += POLL_SECONDS;
        let end = match still_running(&job) {
            Some(true) if waited < POLL_GIVE_UP_SECONDS => return glib::ControlFlow::Continue,
            Some(true) => JobEnd::StillRunning,
            Some(false) => JobEnd::Gone,
            None => JobEnd::LostTrack,
        };
        if let Some(done) = done.take() {
            done(end, waited);
        }
        glib::ControlFlow::Break
    });
}

/// Keep `busy` until a job whose progress bar has already said how it ended is
/// over, and then let its failure fold, card and banner. No new banner: the
/// bar has spoken. The journal records the release.
///
/// The job says so itself through `closed_from`, within a second. The GIVC
/// registry is the fallback for a job killed before it could: its admin
/// service looks at a job only every five seconds. Whichever notices first
/// releases, and the other stops looking.
fn release_after<R: Reporter>(
    job: AwaitJob,
    source: ProgressSource,
    baseline: Option<String>,
    label: String,
    reporter: R,
    busy: Busy,
) {
    let held = std::rc::Rc::new(std::cell::Cell::new(true));
    let since = std::time::Instant::now();
    let release = std::rc::Rc::new({
        let held = held.clone();
        move |level: log::Level, how: &str, job_closed: bool| {
            if !held.replace(false) {
                return;
            }
            let waited = since.elapsed().as_secs_f32();
            log::log!(
                level,
                "button {label:?}: {how} ({waited:.1}s after its last word)"
            );
            if job_closed {
                reporter.job_closed(&label);
            }
            busy.set(false);
        }
    });

    let still_held = move || held.get();
    jobstatus::when_closed(source, baseline, still_held.clone(), {
        let release = release.clone();
        move || release(log::Level::Info, "closed", true)
    });
    after_job_ends(job, still_held, move |end, _| match end {
        // Not "read": a job that left without saying "closed" was killed, or
        // never ran, and its card may be the only word there is.
        JobEnd::Gone => release(log::Level::Info, "gone from the registry", false),
        JobEnd::StillRunning => release(log::Level::Warn, "still registered; unlocking", false),
        JobEnd::LostTrack => release(
            log::Level::Warn,
            "cannot query the GIVC registry; unlocking",
            false,
        ),
    });
}

/// Watch an awaited job to its end and say on the banner how it ended.
///
/// Completion only, deliberately. givc's JSON reply carries `VMStatus`, whose
/// entire vocabulary is Running / PoweredOff / Paused -- there is no failure
/// state, so success cannot be distinguished from failure here. The only thing
/// that knows is `get-status`, which prints a Rust `Debug` struct with no
/// `--as-json`; scraping that would give a banner that lies the day upstream
/// reformats it. Better to report honestly what we can observe and leave the
/// detail to the journal.
/// `busy` is cleared on EVERY ending, including the ones where we give up. A
/// button left busy is a button that never works again.
fn watch_job<R: Reporter>(job: AwaitJob, label: String, reporter: R, busy: Busy) {
    after_job_ends(
        job,
        || true,
        move |end, waited| {
            match end {
                JobEnd::Gone => {
                    log::info!("button {label:?}: job finished after {waited}s");
                    reporter.info(&format!("{label} finished"));
                }
                JobEnd::StillRunning => {
                    log::warn!(
                        "button {label:?}: still running after {waited}s; no longer watching"
                    );
                    reporter.info(&format!("{label} is still running — check the logs"));
                }
                // Could not ask. Here the banner is the only word, and saying
                // nothing would leave the operator watching one that never resolves.
                JobEnd::LostTrack => {
                    log::error!(
                        "button {label:?}: cannot query the GIVC registry; stopped watching"
                    );
                    reporter.error(&format!("{label}: lost track of the job — check the logs"));
                }
            }
            busy.set(false);
        },
    );
}

/// `Some(true)` still running, `Some(false)` ended, `None` could not tell.
fn still_running(job: &AwaitJob) -> Option<bool> {
    let out = std::process::Command::new(job.query_argv.first()?)
        .args(&job.query_argv[1..])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    listed_as_running(&out.stdout, &job.app)
}

/// Whether the registry's JSON lists `app` as not yet ended.
///
/// A job that exits non-zero is NOT dropped from the registry: its failed
/// unit stays listed as `PoweredOff` until it is next started. Only that
/// status is read as ended, so an entry with a status this does not know
/// still counts as running.
fn listed_as_running(registry: &[u8], app: &str) -> Option<bool> {
    let parsed: serde_json::Value = serde_json::from_slice(registry).ok()?;
    // Match on either field: `name` and `description` are documented upstream as
    // "VM name" and "App name, some details", and which one carries a GIVC
    // application's unit name is not something to guess at.
    let running = parsed.as_array()?.iter().any(|e| {
        let names_it = ["name", "description"]
            .iter()
            .filter_map(|k| e.get(*k)?.as_str())
            .any(|v| v.contains(app));
        names_it && e.get("status").and_then(|s| s.as_str()) != Some("PoweredOff")
    });
    Some(running)
}

#[cfg(test)]
mod tests {
    use super::{dispatch, should_launch, Activation, Busy, Reporter};
    use crate::config::{Action, AwaitJob, ProgressSource, SingleInstance};
    use crate::jobstatus::Update;
    use gtk::glib;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct FakeReporter(Rc<RefCell<Vec<String>>>);

    impl FakeReporter {
        fn messages(&self) -> Vec<String> {
            self.0.borrow().clone()
        }
    }

    impl Reporter for FakeReporter {
        fn info(&self, message: &str) {
            self.0.borrow_mut().push(format!("info: {message}"));
        }
        fn error(&self, message: &str) {
            self.0.borrow_mut().push(format!("error: {message}"));
        }
        fn progress(&self, _job: &str, update: &Update) {
            self.0.borrow_mut().push(format!("progress: {update:?}"));
        }
        fn job_closed(&self, job: &str) {
            self.0.borrow_mut().push(format!("read: {job}"));
        }
    }

    impl FakeReporter {
        fn progress_shown(&self) -> Vec<String> {
            let shown = self.messages().into_iter();
            shown.filter(|m| m.starts_with("progress: ")).collect()
        }
    }

    /// A status socket that answers its Nth question with `replies[N]`, and
    /// the last one from then on. Returns the source to ask it through.
    fn status_service(replies: &'static [&'static str]) -> ProgressSource {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            for (asked, conn) in listener.incoming().enumerate() {
                let Ok(mut conn) = conn else { return };
                let mut job = String::new();
                let _ = std::io::BufReader::new(&conn).read_line(&mut job);
                let reply = replies[asked.min(replies.len() - 1)];
                let _ = writeln!(conn, "{reply}");
            }
        });
        ProgressSource {
            host: "127.0.0.1".to_owned(),
            port,
            job: "clear".to_owned(),
        }
    }

    fn job(argv: &[&str]) -> Action {
        Action::Givc {
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            target: "test-vm".to_owned(),
            await_job: None,
            single_instance: None,
        }
    }

    /// Pump the loop until the button unlocks, which every ending must do.
    fn run_until_idle(busy: &Busy, seconds: u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while busy.get() && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!busy.get(), "the button must unlock when the job ends");
    }

    /// After an awaited job is released, whichever of its two watches did not
    /// release it stops at its next look. Pumped out here: left armed, it
    /// would fire on the next test's thread.
    fn let_the_other_watch_stop(busy: &Busy) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while Rc::strong_count(&busy.0) > 1 && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(Rc::strong_count(&busy.0), 1, "a watch is still armed");
    }

    /// A start that failed says nothing of its own, so the line is still the
    /// previous run's, "closed" and all. That must not release this one.
    #[test]
    fn the_previous_runs_closed_does_not_release_this_run() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let gone = std::env::temp_dir().join(format!("kiosk-stale-{}", std::process::id()));
        let _ = std::fs::remove_file(&gone);
        let registry = format!(
            r#"if [ -e '{}' ]; then echo '[]'; else echo '[{{"name":"sfo-import"}}]'; fi"#,
            gone.display()
        );
        let action = Action::Givc {
            argv: vec!["false".to_owned()],
            target: "test-vm".to_owned(),
            await_job: Some(AwaitJob {
                query_argv: vec!["sh".to_owned(), "-c".to_owned(), registry],
                app: "sfo-import".to_owned(),
            }),
            single_instance: None,
        };
        let source = status_service(&["old done-closed 100 Copied 3 mission plans"]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&action, "Import Plans", &reporter, &busy, Some(&source));

        let wait = std::time::Instant::now() + std::time::Duration::from_secs(6);
        while std::time::Instant::now() < wait {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let held = busy.get();
        let said_while_held = reporter.messages();
        std::fs::write(&gone, "").unwrap();
        run_until_idle(&busy, 10);
        let_the_other_watch_stop(&busy);
        let _ = std::fs::remove_file(&gone);

        assert!(held, "still registered: got {said_while_held:?}");
        assert!(
            !said_while_held.iter().any(|m| m.starts_with("read: ")),
            "got {said_while_held:?}"
        );
    }

    #[test]
    fn a_followed_job_shows_what_the_job_itself_reports() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // The first answer is read before the start, so it is the PREVIOUS
        // run; its "done" must not end this one.
        let source = status_service(&[
            "old done 100 Removed 3 items",
            "old done 100 Removed 3 items",
            "new running - Checking mission files…",
            "new running 50 Removing mission files (5 of 10)",
            "new done 100 Removed 10 items",
        ]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&job(&["true"]), "Clear", &reporter, &busy, Some(&source));
        assert!(busy.get(), "a followed job is busy from the press");
        run_until_idle(&busy, 10);

        assert_eq!(
            reporter.progress_shown(),
            [
                r#"progress: Running { fraction: None, detail: "Starting…" }"#,
                r#"progress: Running { fraction: None, detail: "Checking mission files…" }"#,
                r#"progress: Running { fraction: Some(0.5), detail: "Removing mission files (5 of 10)" }"#,
                r#"progress: Done { detail: "Removed 10 items" }"#,
            ]
        );
    }

    /// As GIVC prints them on the device: a job that exited non-zero stays
    /// listed, as PoweredOff.
    #[test]
    fn a_job_listed_as_powered_off_has_ended() {
        let entry = |status: &str| {
            format!(
                r#"[{{"name":"sfo-update-apps@0.service","description":"Application service for sfo-update-apps","status":"{status}","vm_name":"flatpak-vm"}}]"#
            )
        };
        let running = |json: &str| super::listed_as_running(json.as_bytes(), "sfo-update-apps");
        assert_eq!(running(&entry("Running")), Some(true));
        assert_eq!(running(&entry("PoweredOff")), Some(false));
        assert_eq!(
            running(&entry("Paused")),
            Some(true),
            "not ended, so not released"
        );
        assert_eq!(
            running(r#"[{"name":"sfo-update-apps@0.service"}]"#),
            Some(true)
        );
        assert_eq!(running("[]"), Some(false));
        assert_eq!(
            running(r#"[{"name":"other@0.service","status":"Running"}]"#),
            Some(false)
        );
        assert_eq!(running("not json"), None);
    }

    /// The job's last word settles the bar, but an awaited job may still be
    /// showing a dialog in its VM: a second press then must not start another.
    #[test]
    fn an_awaited_job_stays_busy_until_it_leaves_the_registry() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let dir = std::env::temp_dir().join(format!("kiosk-await-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (asked, gone, started) = (dir.join("asked"), dir.join("gone"), dir.join("started"));
        // A registry that records being asked, and lists the job until told not to.
        let registry = format!(
            r#": >> '{}'; if [ -e '{}' ]; then echo '[]'; else echo '[{{"name":"sfo-export"}}]'; fi"#,
            asked.display(),
            gone.display()
        );
        // One line per start, so a second run would show.
        let start = format!("echo started >> '{}'", started.display());
        let action = Action::Givc {
            argv: vec!["sh".to_owned(), "-c".to_owned(), start],
            target: "test-vm".to_owned(),
            await_job: Some(AwaitJob {
                query_argv: vec!["sh".to_owned(), "-c".to_owned(), registry],
                app: "sfo-export".to_owned(),
            }),
            single_instance: None,
        };
        let source = status_service(&["none", "new done 100 Copied 3 mission plans"]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&action, "Export Plans", &reporter, &busy, Some(&source));

        // Until the bar has its last word AND the registry has been asked since.
        let pump_until = |ready: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while !ready() && std::time::Instant::now() < deadline {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            ready()
        };
        let settled = || reporter.progress_shown().iter().any(|m| m.contains("Done"));
        let held = pump_until(&|| settled() && asked.exists()) && busy.get();

        dispatch(&action, "Export Plans", &reporter, &busy, Some(&source));
        std::fs::write(&gone, "").unwrap();
        let released = pump_until(&|| !busy.get());
        let_the_other_watch_stop(&busy);
        let starts = std::fs::read_to_string(&started).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(held, "still registered after its last word, so still busy");
        assert!(released, "gone from the registry, so the button unlocks");
        assert_eq!(
            starts.lines().count(),
            1,
            "the second press must not start a run"
        );
        let said: Vec<String> = reporter.messages().into_iter().collect();
        let banners: Vec<&String> = said
            .iter()
            .filter(|m| !m.starts_with("progress: "))
            .collect();
        assert_eq!(
            banners,
            [
                "info: Starting Export Plans…",
                "info: Export Plans is still running…"
            ],
            "the bar said how it ended, so the banner adds nothing"
        );
    }

    /// GIVC notices a job has ended seconds late. The job's own "closed" must
    /// be enough: here the registry never stops listing it.
    #[test]
    fn an_awaited_job_is_released_as_soon_as_it_says_it_is_closed() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let action = Action::Givc {
            argv: vec!["true".to_owned()],
            target: "test-vm".to_owned(),
            await_job: Some(AwaitJob {
                query_argv: vec![
                    "echo".to_owned(),
                    r#"[{"name":"sfo-import","status":"Running"}]"#.to_owned(),
                ],
                app: "sfo-import".to_owned(),
            }),
            single_instance: None,
        };
        let source = status_service(&[
            "none",
            "new failed - No mission medium found",
            "new failed-closed - No mission medium found",
        ]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&action, "Import Plans", &reporter, &busy, Some(&source));
        run_until_idle(&busy, 10);
        let_the_other_watch_stop(&busy);

        let said = reporter.messages();
        assert_eq!(
            said.last().map(String::as_str),
            Some("read: Import Plans"),
            "its failure may fold: the job said it is over; got: {said:?}"
        );
    }

    #[test]
    fn a_job_that_reports_failure_says_why_on_the_bar_and_the_banner() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let source = status_service(&["none", "a failed 40 Some files could not be removed"]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&job(&["true"]), "Clear", &reporter, &busy, Some(&source));
        run_until_idle(&busy, 10);

        let said = reporter.messages();
        assert!(
            said.contains(&"error: Clear failed: Some files could not be removed".to_owned())
                && said.contains(
                    &r#"progress: Failed { detail: "Some files could not be removed" }"#.to_owned()
                ),
            "got: {said:?}"
        );
    }

    /// The bar is the extra: with no status service the job must still run.
    #[test]
    fn a_job_still_runs_when_its_progress_cannot_be_read() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // A port nothing listens on: bound, read, and released.
        let port = {
            let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            unused.local_addr().unwrap().port()
        };
        let source = ProgressSource {
            host: "127.0.0.1".to_owned(),
            port,
            job: "clear".to_owned(),
        };
        let marker = std::env::temp_dir().join(format!("kiosk-ran-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);

        let reporter = FakeReporter::default();
        let busy = Busy::new();
        let touch = ["touch", marker.to_str().unwrap()];
        dispatch(&job(&touch), "Clear", &reporter, &busy, Some(&source));
        run_until_idle(&busy, 10);

        assert!(marker.exists(), "the job must have been started");
        let _ = std::fs::remove_file(&marker);
        assert!(
            reporter
                .progress_shown()
                .iter()
                .any(|m| m.starts_with("progress: Unknown")),
            "got: {:?}",
            reporter.messages()
        );
    }

    #[test]
    fn a_job_that_cannot_be_spawned_ends_failed_at_once() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let source = status_service(&["none"]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        let missing = job(&["/nonexistent/givc-cli"]);
        dispatch(&missing, "Clear", &reporter, &busy, Some(&source));
        run_until_idle(&busy, 10);

        assert_eq!(
            reporter.progress_shown().pop().as_deref(),
            Some(r#"progress: Failed { detail: "Could not start" }"#)
        );
    }

    #[test]
    fn a_second_press_of_a_running_job_says_running_not_open() {
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        busy.set(true);
        let source = ProgressSource {
            host: "127.0.0.1".to_owned(),
            port: 1,
            job: "clear".to_owned(),
        };
        dispatch(&job(&["true"]), "Clear", &reporter, &busy, Some(&source));
        assert_eq!(reporter.messages(), ["info: Clear is still running…"]);
    }

    #[test]
    fn a_starter_that_fails_with_no_report_ends_failed() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let source = status_service(&["none"]);
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        dispatch(&job(&["false"]), "Clear", &reporter, &busy, Some(&source));
        run_until_idle(&busy, 10);

        let last = reporter.progress_shown().pop().unwrap_or_default();
        assert!(last.starts_with("progress: Failed"), "got: {last}");
        assert!(
            reporter
                .messages()
                .iter()
                .any(|m| m.starts_with("error: Clear failed")),
            "the banner must say so too; got: {:?}",
            reporter.messages()
        );
    }

    #[test]
    fn a_window_already_on_screen_is_not_launched_again() {
        assert!(!should_launch(&Activation::Activated));
    }

    #[test]
    fn no_matching_window_is_launched() {
        assert!(should_launch(&Activation::NotFound));
    }

    #[test]
    fn an_unreachable_compositor_fails_open_into_launching() {
        assert!(should_launch(&Activation::Unavailable(
            "no Wayland connection".to_owned()
        )));
    }

    #[test]
    fn a_busy_button_is_ignored_without_spawning() {
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        busy.set(true);
        let action = Action::Exec {
            argv: vec!["true".to_owned()],
            single_instance: None,
        };
        dispatch(&action, "Test", &reporter, &busy, None);
        assert_eq!(
            reporter.messages(),
            vec!["info: Test is already open".to_owned()],
            "the busy gate must fire before argv is ever touched"
        );
    }

    #[test]
    fn a_singleton_press_sets_busy_before_the_compositor_answers() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // busy.set(true) happens synchronously in bring_to_front_or_launch,
        // before the async compositor check even starts -- pinned here
        // without waiting for that check to actually resolve.
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        let action = Action::Givc {
            argv: vec!["/nonexistent/givc-cli".to_owned()],
            target: "test".to_owned(),
            await_job: None,
            single_instance: Some(SingleInstance {
                window_app_id: "nothing.matches".to_owned(),
                argv_exits_quickly: true,
            }),
        };
        dispatch(&action, "Test", &reporter, &busy, None);
        assert!(busy.get());
        assert!(
            reporter.messages().is_empty(),
            "the single_instance path must not report anything before the async compositor \
             check resolves -- unlike spawn_and_track, which always posts \"Starting…\" \
             synchronously regardless of whether the argv exists"
        );

        // Drain the pending check before returning. compute_then_deliver's
        // glib::timeout_add_local always posts to the process's one shared
        // default MainContext (there's no way to give it an isolated one),
        // so an abandoned call here would sit armed on that context
        // forever, ready to fire into this test's already-dropped state the
        // next time ANY test -- possibly much later -- happens to pump it.
        //
        // iteration(false), not iteration(true): the latter blocks until a
        // source is ready, so the deadline below would only ever be checked
        // between iterations, never during one -- harmless today, but one
        // refactor away from turning a test failure into a CI hang if a
        // future change ever leaves the default context with nothing
        // pending. Non-blocking plus a short sleep keeps the deadline
        // authoritative regardless.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while busy.get() && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            !busy.get(),
            "the abandoned compositor check must settle on its own within the deadline"
        );
    }

    #[test]
    fn a_spawn_failure_reports_and_clears_busy() {
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        let action = Action::Exec {
            argv: vec!["/definitely/does/not/exist/xyz123".to_owned()],
            single_instance: None,
        };
        dispatch(&action, "Test", &reporter, &busy, None);
        assert!(!busy.get());
        assert!(reporter.messages().iter().any(|m| m.starts_with("error:")));
    }

    #[test]
    fn a_busy_singleton_says_it_is_still_starting() {
        let reporter = FakeReporter::default();
        let busy = Busy::new();
        busy.set(true);
        let action = Action::Givc {
            argv: vec!["/nonexistent/givc-cli".to_owned()],
            target: "test".to_owned(),
            await_job: None,
            single_instance: Some(SingleInstance {
                window_app_id: "nothing.matches".to_owned(),
                argv_exits_quickly: true,
            }),
        };
        dispatch(&action, "Test", &reporter, &busy, None);
        assert_eq!(
            reporter.messages(),
            vec!["info: Test is still starting…".to_owned()],
            "a single_instance button's busy window never overlaps with its window being \
             open and idle, so \"is already open\" would be wrong here"
        );
    }

    #[test]
    fn a_crashed_exec_singleton_unlocks_fast_without_a_stale_banner() {
        let _guard = crate::GLOBAL_MAIN_CONTEXT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let reporter = FakeReporter::default();
        let busy = Busy::new();
        let action = Action::Exec {
            argv: vec!["false".to_owned()],
            single_instance: Some(SingleInstance {
                window_app_id: "test.nonexistent.window".to_owned(),
                argv_exits_quickly: false,
            }),
        };
        dispatch(&action, "Test", &reporter, &busy, None);

        // Bounded by wall clock, not by the abandoned wait_for_window_async
        // poll's own eventual result -- 5s is generous headroom over the
        // ~1 poll tick (LAUNCH_POLL_INTERVAL, 500ms) this should actually
        // take once cancelled; the old, buggy behaviour would still be
        // locked at this point, since only the 45s grace period cleared it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while busy.get() && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(!busy.get(), "must unlock well before the 45s grace period");
        assert!(
            reporter
                .messages()
                .iter()
                .any(|m| m.contains("failed to start")),
            "got: {:?}",
            reporter.messages()
        );
        assert!(
            !reporter
                .messages()
                .iter()
                .any(|m| m.contains("taking a while")),
            "the specific crash error must not be clobbered by the generic timeout banner; \
             got: {:?}",
            reporter.messages()
        );
    }
}
