// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// State that every output's kiosk surface shares.
//
// `ui::build` runs once per output, so two screens get two independent widget
// trees -- and, before this, two independent menu states and two banners: the
// fan opened on one screen only, and "Starting..." showed only where it was
// pressed.
//
// Mirroring the outputs in the compositor instead was tried on hardware and
// rejected; it kills the laptop touchscreen. docs/display.md in
// tiiuae/ghaf-sfo-laptop has the measurements. So surfaces stay independent and
// only STATE is shared -- geometry stays per-output, as it should.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;

use crate::actions::{Busy, Reporter};
use crate::banner::Banner;
use crate::confirm::Confirm;
use crate::jobstatus::Update;
use crate::progress::Panel;
use crate::radial::Fan;
use crate::settime::{Model, SetTime};
use crate::shutdown::{MonitorHold, Restarting};

/// A `Reporter` that says the same thing on every output.
#[derive(Clone, Default)]
pub struct Broadcast {
    banners: Rc<RefCell<Vec<Banner>>>,
    panels: Rc<RefCell<Vec<Panel>>>,
    /// (job, its last update) for every job still running, so a screen plugged
    /// in mid-job shows the bar the others already have.
    running: Rc<RefCell<Vec<(String, Update)>>>,
}

impl Broadcast {
    fn push(&self, banner: Banner) {
        self.banners.borrow_mut().push(banner);
    }

    fn push_panel(&self, panel: Panel) {
        // Cloned first, for the reason `info` clones.
        let running = self.running.borrow().clone();
        for (job, update) in &running {
            panel.update(job, update);
        }
        self.panels.borrow_mut().push(panel);
    }
}

impl Reporter for Broadcast {
    fn info(&self, message: &str) {
        // Collected first: a banner's timer callback can re-enter, and holding
        // the borrow across `info` would panic.
        let banners: Vec<Banner> = self.banners.borrow().clone();
        for b in &banners {
            b.info(message);
        }
    }
    fn error(&self, message: &str) {
        let banners: Vec<Banner> = self.banners.borrow().clone();
        for b in &banners {
            b.error(message);
        }
    }
    fn progress(&self, job: &str, update: &Update) {
        {
            let mut running = self.running.borrow_mut();
            running.retain(|(j, _)| j != job);
            if update.is_running() {
                running.push((job.to_owned(), update.clone()));
            }
        }
        let panels: Vec<Panel> = self.panels.borrow().clone();
        for p in &panels {
            p.update(job, update);
        }
    }
    fn job_closed(&self, job: &str) {
        let banners: Vec<Banner> = self.banners.borrow().clone();
        for b in &banners {
            b.job_closed(job);
        }
        let panels: Vec<Panel> = self.panels.borrow().clone();
        for p in &panels {
            p.job_closed(job);
        }
    }
}

type SetTimeModels = Rc<RefCell<Vec<(String, Rc<Model>)>>>;

/// Everything the per-output surfaces hold in common.
#[derive(Clone, Default)]
pub struct Shared {
    reporter: Broadcast,
    /// (menu id, fan). Fans with the SAME id live on different outputs and are
    /// kept in lockstep; different ids are different menus and are independent.
    fans: Rc<RefCell<Vec<(String, Fan)>>>,
    /// (button id, busy). `ui::build`/`radial::build` run once per output, so
    /// without this a two-screen kiosk gives the SAME logical button one
    /// `Busy` per screen instead of one shared -- a press on screen B can then
    /// race a launch already in flight from screen A, since neither screen's
    /// flag knows about the other's. Keyed the same way `fans` is, for the
    /// same reason: same id everywhere it appears, different ids independent.
    busy: Rc<RefCell<Vec<(String, Busy)>>>,
    /// (button id, confirm). Keyed exactly as `fans` and `busy` are, for the
    /// same reason: the SAME button on two outputs builds two cards that must
    /// open, cancel and confirm as one, while two different buttons stay
    /// independent.
    confirms: Rc<RefCell<Vec<(String, Confirm)>>>,
    /// (button id, card). Keyed like `confirms`: the same Set Time button on
    /// two outputs opens and closes as one.
    settimes: Rc<RefCell<Vec<(String, SetTime)>>>,
    /// (button id, model). What those cards show and ask the host, held once
    /// so every screen shows one card and asks one question.
    settime_models: SetTimeModels,
    /// Every output's restart screen. No id: a pending restart is one state for
    /// the whole machine, so they all show or hide together.
    restarting: Rc<RefCell<Vec<Restarting>>>,
    /// Whether the restart screen is up, so a surface built or hotplugged after
    /// the marker appeared still shows it. The `restarting` list alone cannot
    /// answer this: the watch may see the marker before any surface exists.
    restart_pending: Rc<Cell<bool>>,
    /// The marker-file monitor that drives `restarting`. Parked here so it
    /// lives as long as the surfaces -- see shutdown.rs.
    restart_monitor: MonitorHold,
}

impl Shared {
    pub fn new() -> Self {
        Self::default()
    }

    /// What every button and menu item must report through, so a message lands
    /// on every screen and not just the one that was touched.
    pub fn reporter(&self) -> Broadcast {
        self.reporter.clone()
    }

    pub fn register_banner(&self, banner: Banner) {
        self.reporter.push(banner);
    }

    /// One output's progress cards; a job already running is shown at once.
    pub fn register_progress(&self, panel: Panel) {
        self.reporter.push_panel(panel);
    }

    /// The one `Busy` flag for this button id, shared across every output.
    /// The first output to ask for an id creates it; every later call for the
    /// SAME id, on any output, gets back that same flag -- not a copy. Never
    /// pruned: unlike a fan or a banner it holds no reference to a surface, and
    /// the set of ids is bounded by the config, not by how many outputs have
    /// ever existed.
    pub fn busy_for(&self, button_id: &str) -> Busy {
        let mut busy = self.busy.borrow_mut();
        if let Some((_, b)) = busy.iter().find(|(id, _)| id == button_id) {
            return b.clone();
        }
        let b = Busy::new();
        busy.push((button_id.to_owned(), b.clone()));
        b
    }

    /// The one Set Time model for this button id, shared across every output --
    /// created on first ask, like `busy_for`.
    pub fn settime_model(&self, button_id: &str) -> Rc<Model> {
        let mut models = self.settime_models.borrow_mut();
        if let Some((_, m)) = models.iter().find(|(id, _)| id == button_id) {
            return m.clone();
        }
        let m = Rc::new(Model::default());
        models.push((button_id.to_owned(), m.clone()));
        m
    }

    /// Drop registrations whose surface has been destroyed.
    ///
    /// Unplugging a screen destroys its window (outputs.rs); without this, every
    /// replug grows both lists and banners are "shown" on dead surfaces. No root
    /// is GTK's cheapest liveness test.
    pub fn prune(&self) {
        self.reporter
            .banners
            .borrow_mut()
            .retain(|b| b.revealer.root().is_some());
        self.reporter
            .panels
            .borrow_mut()
            .retain(|p| p.widget.root().is_some());
        self.fans
            .borrow_mut()
            .retain(|(_, f)| f.trigger.root().is_some());
        // Unlike `busy`, a confirm holds a widget -- so it is pruned, for the
        // reason busy is not.
        self.confirms
            .borrow_mut()
            .retain(|(_, c)| c.widget.root().is_some());
        self.settimes
            .borrow_mut()
            .retain(|(_, s)| s.widget.root().is_some());
        for (_, m) in self.settime_models.borrow().iter() {
            m.prune();
        }
        self.restarting
            .borrow_mut()
            .retain(|r| r.widget.root().is_some());
    }

    /// Register one output's fan and link it to its peers on other outputs.
    pub fn register_fan(&self, menu_id: &str, fan: &Fan) {
        self.fans
            .borrow_mut()
            .push((menu_id.to_owned(), fan.clone()));

        let fans = self.fans.clone();
        let id = menu_id.to_owned();
        let me = fan.clone();
        fan.connect_toggled(move |open| {
            // Cloned out of the RefCell first: setting a peer re-enters this
            // callback for that fan, which borrows the same list.
            let peers: Vec<(String, Fan)> = fans.borrow().clone();
            for (peer_id, peer) in &peers {
                if peer_id != &id || peer.same_as(&me) {
                    continue;
                }
                // Terminates: GTK emits `toggled` only on a real change.
                if peer.is_open() != open {
                    peer.set_open(open);
                }
            }
        });
    }

    /// Register one output's confirmation card and link it to its peers.
    ///
    /// Without this the card appears only on the screen that was touched --
    /// exactly the bug this module exists to fix, and worse here than for a
    /// menu: the other screen would show an unguarded kiosk while a
    /// destructive question sat unanswered on this one.
    pub fn register_confirm(&self, button_id: &str, confirm: &Confirm) {
        self.confirms
            .borrow_mut()
            .push((button_id.to_owned(), confirm.clone()));

        let confirms = self.confirms.clone();
        let id = button_id.to_owned();
        let me = confirm.clone();
        confirm.connect_toggled(move |open| {
            // Cloned out of the RefCell first: setting a peer re-enters this
            // callback for that confirm, which borrows the same list.
            let peers: Vec<(String, Confirm)> = confirms.borrow().clone();
            for (peer_id, peer) in &peers {
                if peer_id != &id || peer.same_as(&me) {
                    continue;
                }
                // Terminates: GTK emits `toggled` only on a real change.
                if peer.is_open() != open {
                    peer.set_open(open);
                }
            }
        });
    }

    /// Register one output's Set Time card and link it to its peers, so the
    /// same button's card opens and closes on every screen at once -- the same
    /// shape and reason as `register_confirm`.
    pub fn register_settime(&self, button_id: &str, settime: &SetTime) {
        self.settimes
            .borrow_mut()
            .push((button_id.to_owned(), settime.clone()));

        let settimes = self.settimes.clone();
        let id = button_id.to_owned();
        let me = settime.clone();
        settime.connect_toggled(move |open| {
            let peers: Vec<(String, SetTime)> = settimes.borrow().clone();
            for (peer_id, peer) in &peers {
                if peer_id != &id || peer.same_as(&me) {
                    continue;
                }
                if peer.is_open() != open {
                    peer.set_open(open);
                }
            }
        });
    }

    /// Register one output's restart screen. Driven by the marker-file watch
    /// (shutdown.rs), which shows or hides them all at once. If the marker is
    /// already up, this one shows straight away.
    pub fn register_restarting(&self, restarting: Restarting) {
        if self.restart_pending.get() {
            restarting.show();
        }
        self.restarting.borrow_mut().push(restarting);
    }

    /// Raise the restart screen on every output. Cloned out of the cell first,
    /// matching `Broadcast::info`: a `show` must not run while the borrow is held.
    ///
    /// Menus and questions are closed first: they are on the floating surface,
    /// above the screen that is meant to cover them.
    pub fn show_restarting(&self) {
        self.restart_pending.set(true);
        let fans: Vec<Fan> = self.fans.borrow().iter().map(|(_, f)| f.clone()).collect();
        fans.iter().for_each(Fan::close);
        let confirms: Vec<Confirm> = self
            .confirms
            .borrow()
            .iter()
            .map(|(_, c)| c.clone())
            .collect();
        confirms.iter().for_each(Confirm::close);
        let settimes: Vec<SetTime> = self
            .settimes
            .borrow()
            .iter()
            .map(|(_, s)| s.clone())
            .collect();
        settimes.iter().for_each(SetTime::close);
        let all: Vec<Restarting> = self.restarting.borrow().clone();
        for r in &all {
            r.show();
        }
    }

    pub fn hide_restarting(&self) {
        self.restart_pending.set(false);
        let all: Vec<Restarting> = self.restarting.borrow().clone();
        for r in &all {
            r.hide();
        }
    }

    /// Park the marker-file monitor for the lifetime of the run.
    pub fn hold_restart_monitor(&self, monitor: gtk::gio::FileMonitor) {
        self.restart_monitor.set(monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::Shared;

    #[test]
    fn the_same_button_id_shares_one_busy_flag() {
        let shared = Shared::new();
        let a = shared.busy_for("plan");
        let b = shared.busy_for("plan");
        a.set(true);
        assert!(b.get(), "same id on two calls must be the same flag");
    }

    #[test]
    fn different_button_ids_get_independent_flags() {
        let shared = Shared::new();
        let plan = shared.busy_for("plan");
        let launch = shared.busy_for("launch");
        plan.set(true);
        assert!(
            !launch.get(),
            "different ids must not share a flag -- this is the exact dual-screen \
             race busy_for was added to close"
        );
    }
}
