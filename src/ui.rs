// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// The widget tree. Binds and emits; never spawns a process or touches D-Bus.
//
// NEVER call .present() on anything but the two layer-shell windows of
// surface.rs: any other gtk::Window becomes an xdg_toplevel, listed in alt-tab
// and closable. Hence a banner of our own rather than a dialog, and no
// libadwaita.
//
// Corner menus are in radial.rs, styling in style.rs, the banner in banner.rs,
// what shows above the applications in floating.rs. What is left here is
// assembly: the status bar and the grid on the kiosk surface, and the stack
// on the floating one that puts a card above a fan above a scrim.

use gtk::prelude::*;

use crate::actions;
use crate::banner::Banner;
use crate::config::Kiosk;
use crate::confirm;
use crate::floating;
use crate::radial;
use crate::status;

/// A leading `/` selects a file; anything else is an icon theme name.
///
/// Shared with radial.rs so grid and menu resolve icons by the same rule.
/// Status bar text is 15px with 10px padding; this keeps the logo inside that
/// band rather than growing the bar.
const LOGO_PIXEL_SIZE: i32 = 24;

pub fn icon_image(icon: &str) -> gtk::Image {
    if icon.starts_with('/') {
        gtk::Image::from_file(icon)
    } else {
        gtk::Image::from_icon_name(icon)
    }
}

/// Cards built per output but added to the floating surface last; see `build`.
#[derive(Default)]
pub struct PendingCards {
    pub confirms: Vec<(String, confirm::Confirm)>,
    pub settimes: Vec<(String, crate::settime::SetTime)>,
}

/// What one output shows, as the content of its two surfaces.
pub struct Surfaces {
    /// The desktop: status bar, tiles, the corner menus' triggers.
    /// Application windows cover it.
    pub kiosk: gtk::Widget,
    /// What the operator must see or answer whatever is open: the banner,
    /// the progress cards, an open menu, a question. Above the application
    /// windows; see floating.rs.
    pub floating: gtk::Widget,
    /// When the floating surface takes the touches on its output.
    pub touches: floating::Touches,
}

/// Build what one output shows.
///
/// `monitor` is the output size in logical pixels; it sets the corner menus'
/// fan radius -- see `radial::Geometry`.
pub fn build(kiosk: &Kiosk, monitor: (f64, f64), shared: &crate::shared::Shared) -> Surfaces {
    // This output's own banner widget, registered so a message raised anywhere
    // is shown on every output. `reporter` -- NOT `banner` -- is what buttons
    // and menu items must report through; using the local banner directly is
    // exactly the bug this indirection exists to prevent.
    let touches = floating::Touches::default();
    let banner = Banner::new();
    shared.register_banner(banner.clone());
    let reporter = shared.reporter();
    let progress = crate::progress::Panel::new();
    shared.register_progress(progress.clone());

    // ── status bar ──────────────────────────────────────────────────────────
    let bar = gtk::CenterBox::new();
    bar.add_css_class("kiosk-statusbar");

    // A logo replaces the title text outright. Same path-or-icon-name rule as a
    // button's icon, so a store path from the nix side just works.
    if let Some(logo) = &kiosk.logo {
        let image = icon_image(logo);
        image.set_pixel_size(LOGO_PIXEL_SIZE);
        image.add_css_class("kiosk-logo");
        image.set_tooltip_text(Some(&kiosk.title));
        bar.set_start_widget(Some(&image));
    } else {
        let title = gtk::Label::new(Some(&kiosk.title));
        title.add_css_class("kiosk-title");
        bar.set_start_widget(Some(&title));
    }

    let clock = std::rc::Rc::new(status::Clock::new(&kiosk.status_bar.clock_format));
    bar.set_center_widget(Some(&clock.label));
    clock.clone().start();

    let right = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    if kiosk.status_bar.show_network {
        right.append(&status::network().container);
    }
    if kiosk.status_bar.show_battery {
        right.append(&status::battery().container);
    }
    bar.set_end_widget(Some(&right));

    // ── button grid ─────────────────────────────────────────────────────────
    let grid = gtk::FlowBox::new();
    grid.set_valign(gtk::Align::Center);
    grid.set_halign(gtk::Align::Center);
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_max_children_per_line(kiosk.layout.columns);
    grid.set_min_children_per_line(1);
    grid.set_row_spacing(36);
    grid.set_column_spacing(36);
    grid.set_homogeneous(true);
    grid.add_css_class("kiosk-grid");

    // Collected, not added here: every card must sit ABOVE every fan, and only
    // the assembly below knows when the last fan has been added.
    let mut pending = PendingCards::default();

    for spec in &kiosk.buttons {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
        content.set_valign(gtk::Align::Center);
        let button = gtk::Button::new();
        if spec.tile_image.is_some() {
            // style.rs paints the picture, which carries the name; the label
            // still names the button for a screen reader.
            button.update_property(&[gtk::accessible::Property::Label(&spec.label)]);
        } else {
            if let Some(icon) = &spec.icon {
                let image = icon_image(icon);
                image.set_pixel_size(88);
                // Named so style.rs can colour it and so a per-button icon_color has
                // a node to target. Mirrors kiosk-radial-item-icon.
                image.add_css_class("kiosk-button-icon");
                content.append(&image);
            }
            let label = gtk::Label::new(Some(&spec.label));
            label.add_css_class("kiosk-button-label");
            content.append(&label);
        }
        button.set_child(Some(&content));
        button.add_css_class("kiosk-button");
        button.add_css_class(&format!("kiosk-button-{}", spec.id));
        if let Some(d) = &spec.description {
            button.set_tooltip_text(Some(d));
        }

        // An unrunnable button still renders, dimmed. Hiding it would leave the
        // operator wondering where it went; disabling it would be
        // indistinguishable from a broken kiosk.
        if matches!(spec.action, crate::config::Action::Unsupported { .. }) {
            button.add_css_class("kiosk-button-unconfigured");
        }

        if let crate::config::Action::SetTime {
            host,
            port,
            reboot_threshold_sec,
            verdict_host,
            verdict_port,
        } = &spec.action
        {
            // The kiosk owns this one: the press opens a card, nothing dispatches.
            let card = crate::settime::build(
                &spec.id,
                host,
                *port,
                *reboot_threshold_sec,
                verdict_host,
                *verdict_port,
                shared,
            );
            pending.settimes.push((spec.id.clone(), card.clone()));
            button.connect_clicked(move |_| card.open());
        } else {
            let action = spec.action.clone();
            let name = spec.label.clone();
            let reporter = reporter.clone();
            // Per button id, not per output: shared.busy_for gives the SAME flag
            // to this button on every screen, so a press on one screen is visible
            // to the others. See Shared::busy_for.
            let busy = shared.busy_for(&spec.id);
            let progress = spec.progress.clone();
            let fire =
                move || actions::dispatch(&action, &name, &reporter, &busy, progress.as_ref());

            if let Some(spec_confirm) = &spec.confirm {
                // Opening the card is all the press does; `fire` is handed to the
                // card and runs only if the operator confirms.
                let card = confirm::build(spec_confirm, &spec.label, fire);
                pending.confirms.push((spec.id.clone(), card.clone()));
                button.connect_clicked(move |_| card.open());
            } else {
                button.connect_clicked(move |_| fire());
            }
        }

        grid.append(&button);
    }

    // ── assembly ────────────────────────────────────────────────────────────
    // floating::layout repeats this column with stand-ins, which is what puts
    // the cards under the tiles.
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&bar);
    column.append(&floating::spacer());
    column.append(&grid);
    column.append(&floating::spacer());

    // The kiosk surface.
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&column));

    // The floating surface. From here on its stacking is the order things are
    // added in: scrim -> fans -> confirms -> Set Time.
    let above = floating::layout(&bar, &grid, &banner, &progress);

    // Scrim FIRST, so every fan sits above the dimming. It dims the whole
    // output, application included: while a menu is open a tap anywhere else
    // closes the menu and presses nothing.
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("kiosk-scrim");
    scrim.set_can_target(false);
    above.add_overlay(&scrim);

    // ── the corner menus ────────────────────────────────────────────────────
    let scrim_widget = scrim.clone().upcast::<gtk::Widget>();
    let fans: Vec<radial::Fan> = kiosk
        .menus
        .iter()
        .enumerate()
        .map(|(i, menu)| {
            let fan = radial::build(
                menu,
                // The first menu sits bottom-left, the second bottom-right.
                i > 0,
                monitor,
                &reporter,
                &scrim_widget,
                shared,
                &mut pending,
            );
            overlay.add_overlay(&fan.trigger);
            above.add_overlay(&fan.arc);
            touches.take_while_visible(&fan.arc);
            // Link this menu to the SAME menu on every other output, so opening
            // the fan on the laptop opens it on the room's screen too.
            shared.register_fan(&menu.trigger.id, &fan);
            fan
        })
        .collect();

    let fans = std::rc::Rc::new(fans);

    // After every fan, so a card is above them and above their scrim. A menu
    // member can confirm too, and its card must not open behind the fan it
    // was pressed in.
    let confirms: Vec<confirm::Confirm> = pending
        .confirms
        .into_iter()
        .map(|(id, card)| {
            above.add_overlay(&card.widget);
            touches.take_while_visible(&card.widget);
            // Link this button's card to the SAME button's card on every other
            // output, so the question is asked and answered on both screens.
            shared.register_confirm(&id, &card);
            card
        })
        .collect();
    let confirms = std::rc::Rc::new(confirms);

    // Above the confirm cards, below the restart screen: the Set Time card is a
    // deliberate flow the operator opened, but a pending restart still trumps it.
    for (id, card) in pending.settimes {
        above.add_overlay(&card.widget);
        touches.take_while_visible(&card.widget);
        shared.register_settime(&id, &card);
    }

    // On top of the kiosk surface: a pending restart covers the desktop, not
    // the applications. What is open on the floating surface is closed when
    // it shows -- see Shared::show_restarting. Hidden until the marker file
    // appears -- see shutdown.rs. Same logo as the bar.
    let restarting = crate::shutdown::build(kiosk.logo.as_deref());
    overlay.add_overlay(&restarting.widget);
    shared.register_restarting(restarting);

    // Clicking the dimmed area closes whatever opened it.
    {
        let fans = fans.clone();
        let click = gtk::GestureClick::new();
        click.connect_pressed(move |_, _, _, _| {
            for fan in fans.iter() {
                fan.close();
            }
        });
        scrim.add_controller(click);
    }

    // Escape too. On the kiosk surface: the floating one never has the keyboard.
    {
        let fans = fans.clone();
        let confirms = confirms.clone();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                // Confirms first: they are the topmost thing, and Escape on an
                // open card must cancel it rather than close the fan beneath.
                if confirms.iter().any(confirm::Confirm::is_open) {
                    for card in confirms.iter() {
                        card.close();
                    }
                    return gtk::glib::Propagation::Stop;
                }
                if fans.iter().any(radial::Fan::is_open) {
                    for fan in fans.iter() {
                        fan.close();
                    }
                    return gtk::glib::Propagation::Stop;
                }
            }
            gtk::glib::Propagation::Proceed
        });
        overlay.add_controller(keys);
    }

    // No exit button, deliberately: nothing on screen an operator can press by
    // accident. Leaving the kiosk is Ctrl+Alt+Shift+L, a COSMIC keybinding
    // declared in tiiuae/ghaf-sfo-laptop that stops the unit -- so ExecStopPost
    // still restores the panel however the kiosk died.
    //
    // It cannot be a key handler here: on layer-shell BOTTOM this surface gets
    // no keyboard focus until clicked, and none while an application window has
    // it -- exactly when a technician wants out. docs/layer-shell-notes.md.

    Surfaces {
        kiosk: overlay.upcast(),
        floating: above.upcast(),
        touches,
    }
}
