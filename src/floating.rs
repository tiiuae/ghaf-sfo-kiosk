// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0

//! What shows above the applications. The banner and the progress cards are
//! laid out here, and `Touches` decides when the floating surface takes the
//! touches on its output; ui.rs stacks the menus and the questions on top.
//! See docs/layer-shell-notes.md.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use crate::banner::Banner;
use crate::progress::Panel;

/// Whether the floating surface takes the touches on its output: only while
/// a menu or a question on it is open, so a tap beside a menu closes the menu
/// and presses nothing. Otherwise they pass through, a banner or a card too.
///
/// Cheap to clone; clones share one state.
#[derive(Clone, Default)]
pub struct Touches {
    // Weak throughout: every widget here holds this through its handler, and
    // the window holds the widgets.
    takers: Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>,
    window: Rc<RefCell<Option<glib::WeakRef<gtk::ApplicationWindow>>>>,
    /// What `window` was last told, so only a change reaches it.
    taken: Rc<Cell<Option<bool>>>,
}

impl Touches {
    /// Take them for as long as `widget`, a menu or a question, is visible.
    fn take_while_visible(&self, widget: &impl IsA<gtk::Widget>) {
        self.takers.borrow_mut().push(widget.as_ref().downgrade());
        let me = self.clone();
        widget.connect_visible_notify(move |_| me.apply());
    }

    /// Start deciding for `window`. It must be the one from
    /// `surface::build_floating`, already presented: the input region needs a
    /// surface.
    pub fn attach(&self, window: &gtk::ApplicationWindow) {
        self.window.replace(Some(window.downgrade()));
        self.taken.set(None);
        // A new surface takes every touch until told otherwise.
        let me = self.clone();
        window.connect_realize(move |_| {
            me.taken.set(None);
            me.apply();
        });
        self.apply();
    }

    fn apply(&self) {
        let window = self.window.borrow().as_ref().and_then(|w| w.upgrade());
        let Some(window) = window else { return };
        let take = self
            .takers
            .borrow()
            .iter()
            .filter_map(|w| w.upgrade())
            .any(|w| w.get_visible());
        if self.taken.get() == Some(take) {
            return;
        }
        if crate::surface::take_touches(&window, take) {
            self.taken.set(Some(take));
        }
    }
}

/// Add a menu or a question to the floating surface's content: above
/// everything added so far, and it takes the output's touches while visible.
pub fn add_interactive(layers: &gtk::Overlay, touches: &Touches, widget: &impl IsA<gtk::Widget>) {
    layers.add_overlay(widget);
    touches.take_while_visible(widget);
}

/// The floating surface's content: the banner under the status bar and the
/// progress cards under the tiles, placed by stand-ins the size of the
/// kiosk's `bar` and `grid`. Overlays added to it go above both.
pub fn layout(
    bar: &impl IsA<gtk::Widget>,
    grid: &impl IsA<gtk::Widget>,
    banner: &Banner,
    progress: &Panel,
) -> gtk::Overlay {
    use gtk::SizeGroupMode::{Both, Horizontal, Vertical};

    // The cards share the tiles' width, so they line up with them whatever
    // the column count. The spacers share a height, so the tiles' stand-in
    // stays where the tiles are as a card comes and goes.
    let above = spacer();
    let below = spacer();
    same_size(Vertical, &[above.upcast_ref(), below.upcast_ref()]);
    same_size(Horizontal, &[grid.as_ref(), progress.widget.upcast_ref()]);
    progress.widget.set_halign(gtk::Align::Center);
    progress.widget.set_valign(gtk::Align::Start);
    below.append(&progress.widget);

    let grid_stand_in = gtk::Box::new(gtk::Orientation::Vertical, 0);
    grid_stand_in.set_halign(gtk::Align::Center);
    same_size(Both, &[grid.as_ref(), grid_stand_in.upcast_ref()]);

    // The status bar's height, twice: once to start the column under it,
    // once to start the banner under it.
    let bar_in_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let bar_over_banner = gtk::Box::new(gtk::Orientation::Vertical, 0);
    same_size(
        Vertical,
        &[
            bar.as_ref(),
            bar_in_column.upcast_ref(),
            bar_over_banner.upcast_ref(),
        ],
    );

    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&bar_in_column);
    column.append(&above);
    column.append(&grid_stand_in);
    column.append(&below);

    // Over the column, not in it: a banner must not push the cards down.
    let under_the_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    under_the_bar.set_valign(gtk::Align::Start);
    under_the_bar.append(&bar_over_banner);
    under_the_bar.append(&banner.revealer);

    let layers = gtk::Overlay::new();
    layers.set_child(Some(&column));
    layers.add_overlay(&under_the_bar);
    layers.add_overlay(&never_empty());
    layers
}

/// One faint pixel. GTK draws no frame for a window with nothing in it, and
/// a frame is what wipes a card that folded away and what carries a change
/// of `Touches` to the compositor.
fn never_empty() -> gtk::Box {
    let pixel = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    pixel.add_css_class("kiosk-floating-pixel");
    pixel.set_size_request(1, 1);
    pixel.set_halign(gtk::Align::Start);
    pixel.set_valign(gtk::Align::Start);
    pixel.set_can_target(false);
    pixel
}

/// Takes a share of the height its column has left over. The kiosk centres
/// its tiles between two of these, and `layout` their stand-in likewise, so
/// both round an odd pixel the same way.
pub fn spacer() -> gtk::Box {
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    spacer
}

/// Works across windows. The group lives as long as its widgets do.
fn same_size(mode: gtk::SizeGroupMode, widgets: &[&gtk::Widget]) {
    let group = gtk::SizeGroup::new(mode);
    for widget in widgets {
        group.add_widget(*widget);
    }
}
