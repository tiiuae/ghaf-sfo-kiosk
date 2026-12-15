// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// One full kiosk per output -- a "primary only" kiosk would leave a second
// screen showing bare wallpaper, the state the kiosk exists to prevent. Each
// output gets the two surfaces of surface.rs.
//
// Reconciled against gdk's monitor list rather than the compositor's `closed`
// event: gtk4-layer-shell defaults `respect_close` to false, so GTK swallows it.

use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use crate::config::Kiosk;

/// One output and its surfaces.
struct Screen {
    monitor: gtk::gdk::Monitor,
    kiosk: gtk::ApplicationWindow,
    floating: gtk::ApplicationWindow,
}

/// Create surfaces for the current outputs and keep them in step with hotplug.
pub fn manage(app: &gtk::Application, kiosk: Rc<Kiosk>) {
    // One set of shared state for the whole run: every surface registers into
    // it, so all outputs show the same menu state and the same banners.
    let shared = crate::shared::Shared::new();

    // One marker-file watch for the process, driving every output's restart
    // screen. Started before any surface exists so a marker already present at
    // startup is picked up as each surface registers.
    crate::shutdown::watch(&shared);
    let Some(display) = gtk::gdk::Display::default() else {
        log::error!("no GDK display; cannot create a surface");
        return;
    };

    // Keyed by the monitor object itself: gdk::Monitor has no id that survives a
    // replug, but object identity is exactly what the ListModel hands us.
    let screens: Rc<RefCell<Vec<Screen>>> = Rc::new(RefCell::new(Vec::new()));

    let monitors = display.monitors();
    reconcile(app, &kiosk, &monitors, &screens, &shared);

    let app2 = app.clone();
    let screens2 = screens.clone();
    let kiosk2 = kiosk.clone();
    let shared2 = shared.clone();
    monitors.connect_items_changed(move |model, _pos, _removed, _added| {
        log::info!("output set changed; reconciling kiosk surfaces");
        reconcile(&app2, &kiosk2, model, &screens2, &shared2);
    });
}

fn reconcile(
    app: &gtk::Application,
    kiosk: &Rc<Kiosk>,
    model: &gtk::gio::ListModel,
    screens: &Rc<RefCell<Vec<Screen>>>,
    shared: &crate::shared::Shared,
) {
    let mut live: Vec<gtk::gdk::Monitor> = Vec::new();
    for i in 0..model.n_items() {
        if let Some(m) = model.item(i).and_downcast::<gtk::gdk::Monitor>() {
            live.push(m);
        }
    }

    let mut held = screens.borrow_mut();

    // Drop surfaces whose output is gone.
    held.retain(|screen| {
        let still_there = live.contains(&screen.monitor) && screen.monitor.is_valid();
        if !still_there {
            log::info!("output removed; destroying its kiosk surfaces");
            // cosmic-comp 1.8.0 disconnects us on this destroy. Open:
            // docs/layer-shell-notes.md.
            screen.kiosk.destroy();
            screen.floating.destroy();
        }
        still_there
    });

    // Registrations for the surfaces just destroyed must go before new ones are
    // made, or a replug leaves dead widgets in the shared lists.
    shared.prune();

    // Add surfaces for new outputs.
    for monitor in live {
        if held.iter().any(|screen| screen.monitor == monitor) {
            continue;
        }
        log::info!(
            "output added ({}); creating its kiosk surfaces",
            monitor.connector().unwrap_or_else(|| "unknown".into())
        );
        // The output's size, not the surface's -- the surface is not allocated
        // yet. It sets the corner menus' fan radius.
        let size = monitor.geometry();
        let content = crate::ui::build(
            kiosk,
            (f64::from(size.width()), f64::from(size.height())),
            shared,
        );
        let screen = Screen {
            kiosk: crate::surface::build_kiosk(app, &monitor, &content.kiosk),
            floating: crate::surface::build_floating(app, &monitor, &content.floating),
            monitor,
        };
        screen.kiosk.present();
        screen.floating.present();
        // After present: the input region needs a surface.
        content.touches.attach(&screen.floating);
        held.push(screen);
    }

    if held.is_empty() {
        log::warn!("no outputs; the kiosk has no surface");
    }
}
