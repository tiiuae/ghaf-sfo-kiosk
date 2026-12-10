// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// The only file that touches gtk4-layer-shell.
//
// Two surfaces per output, both covering all of it.
//
// The kiosk surface is on BOTTOM: above the wallpaper, below every application
// window, which is what makes it behave like a desktop rather than an overlay.
// Three consequences on cosmic-comp, all read out of its source: layer-shell is
// refused to clients with a Wayland security context (so no waypipe'd app-VM
// window can fight us), a BOTTOM surface takes focus on click but not on map
// (hence OnDemand), and Super+Q / Alt+F4 cannot close it.
//
// The floating surface is on OVERLAY, above everything, for what must show
// over an application. It is always on screen, and takes the application's
// touches only while `take_touches` says so. docs/layer-shell-notes.md has the
// source lines for both.

use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

/// Build the kiosk surface for one output: the desktop, under every
/// application window.
pub fn build(
    app: &gtk::Application,
    monitor: &gtk::gdk::Monitor,
    child: &impl IsA<gtk::Widget>,
) -> gtk::ApplicationWindow {
    // OnDemand, never Exclusive. We must not steal focus from a launched app;
    // we do want focus once the operator touches us.
    let window = whole_output(
        app,
        monitor,
        "ghaf-sfo-kiosk",
        Layer::Bottom,
        KeyboardMode::OnDemand,
        child,
    );
    window.add_css_class("kiosk-root");
    window
}

/// Build the floating surface for one output: above every application window,
/// for what the operator must see or answer whatever is open.
///
/// Present it once and never hide it: cosmic-comp 1.8.0 disconnects a client
/// that hides a layer surface. See docs/layer-shell-notes.md.
pub fn build_floating(
    app: &gtk::Application,
    monitor: &gtk::gdk::Monitor,
    child: &impl IsA<gtk::Widget>,
) -> gtk::ApplicationWindow {
    // None: nothing on it is typed into, and anything else would take the
    // keyboard on a click and keep it for as long as the surface is mapped.
    let window = whole_output(
        app,
        monitor,
        "ghaf-sfo-kiosk-floating",
        Layer::Overlay,
        KeyboardMode::None,
        child,
    );
    window.add_css_class("kiosk-floating");
    window
}

/// Whether `window`, from `build_floating` and presented, takes the touches on
/// its output or lets them through to what is under it.
///
/// It covers the whole output and is transparent wherever it shows nothing,
/// so by default every touch on the application would land on it instead.
///
/// False if it could not be done: only a presented window has a surface to
/// put the region on.
#[must_use]
pub fn take_touches(window: &gtk::ApplicationWindow, take: bool) -> bool {
    let Some(surface) = window.surface() else {
        log::warn!("the floating surface is not on screen; its touches are left as they are");
        return false;
    };
    let nowhere = gtk::cairo::Region::create();
    // None is the whole surface.
    surface.set_input_region(if take { None } else { Some(&nowhere) });
    // The region goes to the compositor with the next frame.
    window.queue_draw();
    true
}

/// A layer-shell window covering one whole output.
///
/// The call order matters: `init_layer_shell()` must happen before the window is
/// realized, and `set_monitor()` before it is presented, or the surface lands on
/// whichever output the compositor felt like.
fn whole_output(
    app: &gtk::Application,
    monitor: &gtk::gdk::Monitor,
    namespace: &str,
    layer: Layer,
    keyboard: KeyboardMode,
    child: &impl IsA<gtk::Widget>,
) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::new(app);

    window.init_layer_shell();
    window.set_namespace(Some(namespace));
    window.set_layer(layer);

    // All four edges, so the surface is sized to the whole output.
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        window.set_anchor(edge, true);
    }

    // -1 is ExclusiveZone::DontCare: ignore every other surface's exclusive zone
    // and take the full output rectangle. Anything >= 0 would let a panel push
    // the surface around.
    window.set_exclusive_zone(-1);

    window.set_keyboard_mode(keyboard);

    // Explicit, though it is also the gtk4-layer-shell 1.3 default: a compositor
    // `closed` event must not destroy the window. cosmic-comp sends one when an
    // output goes away, and we handle that ourselves in outputs.rs so that an
    // unplugged monitor cannot silently take the kiosk down with it.
    window.set_respect_close(false);

    window.set_monitor(Some(monitor));

    // Deliberately no set_default_size(): it is ignored when anchored to
    // opposite edges, and setting it invites the reader to think it matters.

    window.set_child(Some(child));
    window
}

/// Is the compositor offering us layer-shell at all?
///
/// This is the single most valuable check in the program. Without it, running
/// behind a Wayland security context, under X11, or with a bad library link
/// order produces an ordinary toplevel: a window with a titlebar, in the
/// alt-tab list, closable with Alt+F4. That failure *looks* like it half-works
/// and costs a day on the device. Refusing to start turns it into one journal
/// line and an exit code.
pub fn supported() -> bool {
    gtk4_layer_shell::is_supported()
}

pub fn protocol_version() -> u32 {
    gtk4_layer_shell::protocol_version()
}
