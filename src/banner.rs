// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// The kiosk's one-line word to the operator. Progress cards: progress.rs.
//
// A revealer of our own, not a dialog: NEVER call .present() on anything but
// the layer-shell windows of surface.rs, or it becomes an xdg_toplevel listed
// in alt-tab. Same reason there is no libadwaita. It lives on the floating
// surface, so it shows over whatever application is open.
//
// Its own module so the grid and the radial menu can both report through it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use crate::actions::Reporter;

/// How long an information banner stays.
const INFO_TIME: Duration = Duration::from_secs(4);
/// Longer, because the operator may need to read it twice and there may be
/// nowhere else for them to look.
const ERROR_TIME: Duration = Duration::from_secs(15);
/// The least a failure is shown, however soon the operator acknowledges it
/// elsewhere. The progress card keeps the same time.
const FAILURE_MIN: Duration = Duration::from_secs(5);

/// What the banner says when a job reports that it failed.
pub fn failure_message(job: &str, detail: &str) -> String {
    format!("{job} failed: {detail}")
}

/// Whether `text` is `failure_message` for `job`.
fn is_failure_of(text: &str, job: &str) -> bool {
    text.strip_prefix(job)
        .is_some_and(|rest| rest.starts_with(" failed: "))
}

/// How much longer a failure shown `shown_for` ago must stay once its job is
/// over.
pub fn failure_time_left(shown_for: Duration) -> Duration {
    FAILURE_MIN.saturating_sub(shown_for)
}

#[derive(Clone)]
pub struct Banner {
    pub revealer: gtk::Revealer,
    label: gtk::Label,
    /// Bumped per message, so an older message's timer never hides a newer one.
    generation: Rc<Cell<u64>>,
    /// When the message now in the label was shown.
    shown_at: Rc<Cell<Instant>>,
}

impl Banner {
    pub fn new() -> Self {
        let label = gtk::Label::new(None);
        label.set_wrap(true);
        // Else one long word sets the banner's minimum width.
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_xalign(0.0);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_child(Some(&label));
        revealer.set_reveal_child(false);
        revealer.add_css_class("kiosk-banner");

        Self {
            revealer,
            label,
            generation: Rc::default(),
            shown_at: Rc::new(Cell::new(Instant::now())),
        }
    }

    fn show(&self, text: &str, css: &str, time: Duration) {
        self.revealer.remove_css_class("kiosk-banner-error");
        self.revealer.remove_css_class("kiosk-banner-info");
        self.revealer.add_css_class(css);
        self.label.set_text(text);
        self.revealer.set_reveal_child(true);

        self.generation.set(self.generation.get().wrapping_add(1));
        self.shown_at.set(Instant::now());
        self.hide_after(time);
    }

    /// Fold the message now showing after `time`, unless another replaces it.
    fn hide_after(&self, time: Duration) {
        let (revealer, generation) = (self.revealer.clone(), self.generation.clone());
        let mine = generation.get();
        glib::timeout_add_local_once(time, move || {
            if generation.get() == mine {
                revealer.set_reveal_child(false);
            }
        });
    }
}

impl Reporter for Banner {
    fn info(&self, message: &str) {
        self.show(message, "kiosk-banner-info", INFO_TIME);
    }
    fn error(&self, message: &str) {
        self.show(message, "kiosk-banner-error", ERROR_TIME);
    }
    /// The job is over, so its failure need not sit out `ERROR_TIME`: the
    /// operator has dismissed its dialog, or it had none and `FAILURE_MIN` is
    /// what they get to read it.
    fn job_closed(&self, job: &str) {
        if is_failure_of(&self.label.text(), job) {
            self.hide_after(failure_time_left(self.shown_at.get().elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_message_is_recognised_as_its_jobs_own() {
        let text = failure_message("Import Plans", "No mission medium found");
        assert!(is_failure_of(&text, "Import Plans"));
        assert!(
            !is_failure_of(&text, "Import"),
            "another job's name is a prefix"
        );
        assert!(!is_failure_of("Import Plans finished", "Import Plans"));
        assert!(!is_failure_of("", "Import Plans"));
    }

    #[test]
    fn a_failure_stays_its_minimum_and_no_longer() {
        assert_eq!(failure_time_left(Duration::ZERO), FAILURE_MIN);
        assert_eq!(
            failure_time_left(Duration::from_secs(2)),
            FAILURE_MIN - Duration::from_secs(2)
        );
        assert_eq!(failure_time_left(FAILURE_MIN), Duration::ZERO);
        assert_eq!(failure_time_left(Duration::from_secs(60)), Duration::ZERO);
    }
}
