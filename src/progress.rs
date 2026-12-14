// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0

//! The progress bar: one card per running job, under the tiles.
//!
//! On the floating surface, so a card shows over whatever application is
//! open; floating.rs places it. Under the tiles, so it covers none of them,
//! and it takes no touch: the kiosk and the application stay usable while a
//! long job runs. What it shows comes from jobstatus.rs; this module only
//! draws.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use crate::jobstatus::Update;

/// How long a finished or cancelled card stays before it folds away.
const SETTLED_TIME: Duration = Duration::from_secs(2);
/// Longer, for the reason banner.rs gives an error longer: the card may be the
/// only place the outcome is shown. A failure's is cut to `banner::FAILURE_MIN`
/// once an awaited job says it is over -- see `Panel::job_closed`.
const PROBLEM_TIME: Duration = Duration::from_secs(15);
/// Microseconds between sweeps of a bar with no percentage.
const PULSE_US: i64 = 120_000;
/// Enough for a status line; past it the label ellipsizes rather than
/// widening the tiles, whose width the card shares.
const TEXT_WIDTH_CHARS: i32 = 24;

/// The CSS classes for the four ways a job stops being `Running`.
const OUTCOME_CLASSES: [&str; 4] = [
    "kiosk-progress-done",
    "kiosk-progress-failed",
    "kiosk-progress-cancelled",
    "kiosk-progress-unknown",
];

struct Row {
    revealer: gtk::Revealer,
    card: gtk::Box,
    state: gtk::Label,
    bar: gtk::ProgressBar,
    detail: gtk::Label,
    /// Whether the bar is sweeping, so a new text does not restart the sweep.
    sweeping: Cell<bool>,
    /// Since when the card has shown Failed, if it does.
    failed_since: Cell<Option<Instant>>,
    /// Bumped per update, so a stale pulse or hide timer does nothing. Shared
    /// with the pulse, which must not keep the row alive -- see `pulse`.
    generation: Rc<Cell<u64>>,
}

impl Row {
    /// Makes every pulse and hide timer armed so far stale.
    fn next_generation(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        next
    }

    fn new(label: &str) -> Self {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
        card.add_css_class("kiosk-progress-card");

        let head = gtk::CenterBox::new();
        let title = gtk::Label::new(Some(label));
        title.add_css_class("kiosk-progress-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(TEXT_WIDTH_CHARS);
        head.set_start_widget(Some(&title));
        let state = gtk::Label::new(None);
        state.add_css_class("kiosk-progress-state");
        head.set_end_widget(Some(&state));
        card.append(&head);

        let bar = gtk::ProgressBar::new();
        bar.set_pulse_step(0.08);
        card.append(&bar);

        let detail = gtk::Label::new(None);
        detail.add_css_class("kiosk-progress-detail");
        detail.set_xalign(0.0);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        detail.set_max_width_chars(TEXT_WIDTH_CHARS);
        detail.set_hexpand(true);
        card.append(&detail);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_child(Some(&card));

        Self {
            revealer,
            card,
            state,
            bar,
            detail,
            sweeping: Cell::new(false),
            failed_since: Cell::new(None),
            generation: Rc::default(),
        }
    }

    /// Set the outcome's look and wording. Always sets a fraction: that is
    /// what stops a pulsing bar, which frozen mid-sweep reads as a percentage.
    fn conclude(&self, class: &str, state: &str, detail: &str, fraction: f64) {
        self.card.add_css_class(class);
        self.state.set_text(state);
        self.detail.set_text(detail);
        self.bar.set_fraction(fraction);
        self.sweeping.set(false);
    }

    /// Fold the card after `time`, unless it is updated first.
    fn hide_after(self: &Rc<Self>, time: Duration, generation: u64) {
        let row = self.clone();
        glib::timeout_add_local_once(time, move || {
            if row.generation.get() == generation {
                row.revealer.set_reveal_child(false);
            }
        });
    }
}

/// (label, its card), in the order the jobs first ran.
type Rows = Rc<RefCell<Vec<(String, Rc<Row>)>>>;

/// One output's progress cards. Cheap to clone; clones are the same panel.
#[derive(Clone)]
pub struct Panel {
    pub widget: gtk::Box,
    rows: Rows,
}

impl Panel {
    pub fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("kiosk-progress");
        Self {
            widget,
            rows: Rc::default(),
        }
    }

    fn find(&self, label: &str) -> Option<Rc<Row>> {
        let rows = self.rows.borrow();
        let (_, row) = rows.iter().find(|(l, _)| l == label)?;
        Some(row.clone())
    }

    /// The card of the button labelled `label`, made on first use and kept: a
    /// job runs again.
    fn row(&self, label: &str) -> Rc<Row> {
        if let Some(row) = self.find(label) {
            return row;
        }
        let row = Rc::new(Row::new(label));
        self.widget.append(&row.revealer);
        self.rows.borrow_mut().push((label.to_owned(), row.clone()));
        row
    }

    pub fn update(&self, label: &str, update: &Update) {
        let row = self.row(label);
        let mine = row.next_generation();

        for class in OUTCOME_CLASSES {
            row.card.remove_css_class(class);
        }
        row.revealer.set_reveal_child(true);

        let fold_after = match update {
            Update::Running { fraction, detail } => {
                row.detail.set_text(detail);
                match fraction {
                    Some(f) => {
                        row.sweeping.set(false);
                        row.bar.set_fraction(*f);
                        row.state.set_text(&format!("{:.0}%", f * 100.0));
                    }
                    None => {
                        // Emptied first: the row is reused, and a failure
                        // before any percentage must not show the last run's.
                        // Once only, or each new text would restart the sweep.
                        if !row.sweeping.replace(true) {
                            row.bar.set_fraction(0.0);
                        }
                        row.state.set_text("");
                        pulse(&row, mine);
                    }
                }
                None
            }
            Update::Done { detail } => {
                row.conclude("kiosk-progress-done", "Done", detail, 1.0);
                Some(SETTLED_TIME)
            }
            Update::Failed { detail } => {
                // Where the job stopped, which is part of what went wrong.
                let reached = row.bar.fraction();
                row.conclude("kiosk-progress-failed", "Failed", detail, reached);
                Some(PROBLEM_TIME)
            }
            Update::Cancelled { detail } => {
                // Emptied: nothing it reached is claimed as done.
                row.conclude("kiosk-progress-cancelled", "Cancelled", detail, 0.0);
                Some(SETTLED_TIME)
            }
            Update::Unknown { detail } => {
                row.conclude("kiosk-progress-unknown", "Unknown", detail, 0.0);
                Some(PROBLEM_TIME)
            }
        };

        let failed = matches!(update, Update::Failed { .. });
        row.failed_since.set(failed.then(Instant::now));
        if let Some(time) = fold_after {
            row.hide_after(time, mine);
        }
    }

    /// A failure still on show folds after `banner::FAILURE_MIN`, not
    /// `PROBLEM_TIME`: see `Reporter::job_closed`. Unknown stays: its card is
    /// the only word there was.
    pub fn job_closed(&self, label: &str) {
        let Some(row) = self.find(label) else { return };
        if let Some(since) = row.failed_since.get() {
            let mine = row.next_generation();
            row.hide_after(crate::banner::failure_time_left(since.elapsed()), mine);
        }
    }
}

/// Sweep the bar until the row's next update. A tick callback holding only
/// the generation: it dies with the bar, so a screen unplugged mid-job leaves
/// no timer behind.
fn pulse(row: &Row, generation: u64) {
    let current = row.generation.clone();
    let last = Cell::new(0i64);
    row.bar.add_tick_callback(move |bar, clock| {
        if current.get() != generation {
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        if now - last.get() >= PULSE_US {
            last.set(now);
            bar.pulse();
        }
        glib::ControlFlow::Continue
    });
}
