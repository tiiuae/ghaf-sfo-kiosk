// SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
// SPDX-License-Identifier: Apache-2.0
//
// Styling, inline rather than a GResource: one less build step, one less thing
// that can be stale on the device.
//
// Sizes the arithmetic in radial.rs depends on -- circle diameters, box extents
// -- are set with set_size_request, not here. Duplicating them would drift
// silently. The border-radius below is the one exception and must stay at half
// ICON_DIAMETER.

pub const CSS: &str = "
/* Both surfaces: what is on the floating one inherits from its own window. */
window.kiosk-root, window.kiosk-floating { color: #e8ecf1; }
window.kiosk-root { background-color: #10141a; }
/* Transparent wherever it shows nothing: the applications are underneath. */
window.kiosk-floating { background: none; }
/* Faint, but not clear: GTK drops a fully transparent colour. See floating.rs. */
.kiosk-floating-pixel { background-color: rgba(0, 0, 0, 0.01); }
.kiosk-statusbar {
    padding: 10px 20px;
    background-color: #161b23;
    border-bottom: 1px solid #232a35;
    font-size: 15px;
}
.kiosk-title { font-weight: bold; letter-spacing: 2px; }
/* Logo replaces the title; the margin keeps it off the bar's left padding. */
.kiosk-logo { margin-right: 4px; }
.kiosk-clock { font-size: 17px; font-weight: bold; }

/*
 * EVERY rule below that colours a `button` node must also clear
 * `background-image` and `box-shadow`.
 *
 * GTK4's default theme styles a plain button with
 * `background-image: linear-gradient(to top, #f6f5f4 2px, #fbfafa)` -- a light
 * gradient, not a colour. `background-color` paints BEHIND it, so setting the
 * colour alone leaves the button looking exactly as the theme drew it and the
 * kiosk renders light-on-dark. The theme repeats the gradient on :hover,
 * :active and :checked, so each of those needs clearing too.
 */

/* ── the grid ────────────────────────────────────────────────────────────── */
.kiosk-grid { padding: 40px; }
.kiosk-button {
    min-width: 280px;
    min-height: 220px;
    padding: 24px;
    border-radius: 18px;
    background-color: #1d2530;
    background-image: none;
    box-shadow: none;
    border: 1px solid #2b3542;
}
.kiosk-button:hover {
    background-color: #26313f;
    background-image: none;
    border-color: #46596f;
}
.kiosk-button:active {
    background-color: #303d4d;
    background-image: none;
    border-color: #6b8299;
}
.kiosk-button:focus { border-color: #6ea8ff; }
/*
 * `color` here is as load-bearing as `background-image` above, and for the
 * mirror-image reason.
 *
 * Set it on the icon and the label too, not just the button: the theme styles
 * those nodes as well, and inheriting from the button is only reliable where it
 * does not.
 */
.kiosk-button { color: #f2f6fa; }
.kiosk-button-label { font-size: 22px; font-weight: bold; color: #f2f6fa; }
.kiosk-button-icon { color: #f2f6fa; }
.kiosk-button-unconfigured { opacity: 0.45; }

/* ── the radial menu ─────────────────────────────────────────────────────── */
/*
 * The scrim fades by opacity, so the transition is CSS rather than another
 * tick callback. Invisible is not untouchable: can_target(false) while closed.
 */
.kiosk-scrim {
    background-color: rgba(6, 9, 13, 0.66);
    opacity: 0;
    transition: opacity 180ms ease-out;
}
.kiosk-scrim.kiosk-scrim-open { opacity: 1; }

.kiosk-radial { background-color: transparent; }

.kiosk-radial-trigger {
    padding: 0;
    border-radius: 36px;
    background-color: #1d2530;
    background-image: none;
    box-shadow: none;
    border: 1px solid #2b3542;
    color: #aab6c4;
}
.kiosk-radial-trigger:hover {
    background-color: #26313f;
    background-image: none;
    border-color: #46596f;
    color: #e8ecf1;
}
/* Open state. The cog never becomes an X: an X here reads as 'close the menu'. */
.kiosk-radial-trigger:checked {
    background-color: #33445a;
    background-image: none;
    border-color: #6ea8ff;
    color: #ffffff;
}

/* The button is the whole ITEM_W x ITEM_H box; only the circle is drawn. */
.kiosk-radial-item {
    padding: 0;
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
}
.kiosk-radial-item:hover, .kiosk-radial-item:active, .kiosk-radial-item:focus {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
}
.kiosk-radial-item-icon {
    border-radius: 32px;
    background-color: #1d2530;
    border: 1px solid #2b3542;
    color: #d4dbe4;
}
.kiosk-radial-item:hover .kiosk-radial-item-icon {
    background-color: #26313f;
    border-color: #46596f;
    color: #ffffff;
}
.kiosk-radial-item:active .kiosk-radial-item-icon { background-color: #303d4d; }
.kiosk-radial-item:focus .kiosk-radial-item-icon { border-color: #6ea8ff; }
.kiosk-radial-item-label {
    font-size: 15px;
    font-weight: bold;
    color: #c2ccd8;
}

/* ── the banner ──────────────────────────────────────────────────────────── */
.kiosk-banner { padding: 0; }
.kiosk-banner label { padding: 12px 20px; font-size: 15px; }
.kiosk-banner-info label { background-color: #1b3048; }
.kiosk-banner-error label { background-color: #4a1f26; color: #ffd9dd; }

/* ── the progress cards ──────────────────────────────────────────────────── */
/*
 * floating.rs gives this box the grid's width, so the side padding is what lines a
 * card up with the tiles: .kiosk-grid's 40px plus a flowboxchild's own 3px.
 */
.kiosk-progress { padding: 0 43px; }
.kiosk-progress-card {
    padding: 18px 24px 20px 24px;
    margin-bottom: 12px;
    border-radius: 18px;
    background-color: #1d2530;
    border: 1px solid #2b3542;
}
.kiosk-progress-title { font-size: 20px; font-weight: bold; color: #f2f6fa; }
.kiosk-progress-state { font-size: 20px; font-weight: bold; color: #6ea8ff; }
.kiosk-progress-detail { font-size: 16px; color: #c2ccd8; }
.kiosk-progress-card progressbar trough {
    min-height: 16px;
    border-radius: 8px;
    border: none;
    background-color: #10141a;
    background-image: none;
}
/* min-width: GTK measures a pulsing bar's block negative without it. */
.kiosk-progress-card progressbar progress {
    min-width: 16px;
    min-height: 16px;
    border-radius: 8px;
    border: none;
    background-color: #6ea8ff;
    background-image: none;
}
.kiosk-progress-done progressbar progress { background-color: #3fb27f; }
.kiosk-progress-done .kiosk-progress-state { color: #3fb27f; }
.kiosk-progress-failed progressbar progress { background-color: #c8414f; }
/* The error banner's text colour, as .kiosk-confirm-yes uses it. */
.kiosk-progress-failed .kiosk-progress-state,
.kiosk-progress-failed .kiosk-progress-detail { color: #ffd9dd; }
.kiosk-progress-cancelled .kiosk-progress-state { color: #c2ccd8; }
.kiosk-progress-unknown .kiosk-progress-state { color: #e0b252; }

/* ── the confirmation ────────────────────────────────────────────────────── */
/*
 * Reuses .kiosk-scrim, as a SECOND instance of it rather than a shared one:
 * two owners of one sheet would need a reference count, and a fan closing
 * under an open card would undim the wrong thing. See confirm.rs.
 */
.kiosk-confirm-card {
    background-color: #1d2530;
    border: 1px solid #2b3542;
    border-radius: 18px;
    padding: 32px 40px;
    margin-bottom: 64px;
}
.kiosk-confirm-heading { font-size: 26px; font-weight: bold; color: #f2f6fa; }
.kiosk-confirm-body { font-size: 18px; color: #c2ccd8; margin-top: 12px; }
.kiosk-confirm-actions { margin-top: 28px; }
/* Touch targets, not mouse ones: both are comfortably past the 44px minimum. */
.kiosk-confirm-actions button {
    min-width: 200px;
    min-height: 72px;
    font-size: 20px;
    font-weight: bold;
    border-radius: 12px;
    background-image: none;
    box-shadow: none;
}
.kiosk-confirm-cancel {
    background-color: #33445a;
    border: 1px solid #6ea8ff;
    color: #ffffff;
}
.kiosk-confirm-cancel:hover { background-color: #3d5169; background-image: none; }
/* The destructive one, in the error banner's palette so that the-one-that-
 * cannot-be-undone reads the same everywhere in the kiosk. */
.kiosk-confirm-yes {
    background-color: #4a1f26;
    border: 1px solid #7a3340;
    color: #ffd9dd;
}
.kiosk-confirm-yes:hover { background-color: #5c2830; background-image: none; }
/* The arming window made visible, so it reads as a button waking up rather
 * than a kiosk that has hung -- see ARM_MS in confirm.rs. */
.kiosk-confirm-yes:disabled { opacity: 0.45; background-image: none; }

/* ── the Set Time card ───────────────────────────────────────────────────── */
/* Reuses .kiosk-scrim, a second instance of it, exactly as .kiosk-confirm does. */
.kiosk-settime-card {
    background-color: #1d2530;
    border: 1px solid #2b3542;
    border-radius: 18px;
    padding: 32px 40px;
    margin-bottom: 48px;
}
.kiosk-settime-heading {
    font-size: 26px;
    font-weight: bold;
    color: #f2f6fa;
    margin-bottom: 24px;
}
/* Date is a restyled month grid; the time stays −  [ value ]  +  steppers. */
.kiosk-settime-controls { margin-bottom: 4px; }
.kiosk-settime-calendar {
    background-color: #161b23;
    border: 1px solid #2b3542;
    border-radius: 14px;
    padding: 12px 14px;
    color: #f2f6fa;
    font-size: 15px;
}
.kiosk-settime-calendar > header { margin-bottom: 8px; }
.kiosk-settime-calendar > header label {
    font-size: 16px;
    font-weight: bold;
    color: #f2f6fa;
}
.kiosk-settime-calendar > header button {
    background: none;
    background-image: none;
    box-shadow: none;
    border: none;
    color: #c2ccd8;
    min-width: 34px;
    min-height: 34px;
    border-radius: 8px;
}
.kiosk-settime-calendar > header button:hover {
    background-color: #222c39;
    color: #f2f6fa;
}
.kiosk-settime-calendar grid label {
    min-width: 34px;
    min-height: 34px;
    border-radius: 9px;
    color: #f2f6fa;
}
.kiosk-settime-calendar grid label.day-name {
    font-size: 12px;
    font-weight: bold;
    color: #8a97a6;
}
.kiosk-settime-calendar grid label.other { color: #4a5563; }
.kiosk-settime-calendar grid label:hover { background-color: #222c39; }
.kiosk-settime-calendar grid label:selected {
    background-color: #33445a;
    color: #ffffff;
    font-weight: bold;
    box-shadow: inset 0 0 0 1px #6ea8ff;
}
.kiosk-settime-step {
    min-width: 56px;
    min-height: 56px;
    padding: 0;
    font-size: 26px;
    font-weight: bold;
    color: #f2f6fa;
    background-color: #161b23;
    background-image: none;
    box-shadow: none;
    border: 1px solid #2b3542;
    border-radius: 12px;
}
.kiosk-settime-step:hover {
    background-color: #222c39;
    background-image: none;
    border-color: #46596f;
}
.kiosk-settime-value {
    min-width: 84px;
    padding: 0 10px;
    font-size: 30px;
    font-weight: bold;
    letter-spacing: 1px;
    color: #f2f6fa;
    background-color: #161b23;
    border: 1px solid #2b3542;
    border-radius: 12px;
}
.kiosk-settime-caption { font-size: 13px; color: #8a97a6; }
.kiosk-settime-summary {
    font-size: 17px;
    color: #c2ccd8;
    margin-top: 20px;
    min-height: 24px;
}
.kiosk-settime-actions { margin-top: 28px; }
.kiosk-settime-actions button {
    min-width: 200px;
    min-height: 72px;
    font-size: 20px;
    font-weight: bold;
    border-radius: 12px;
    background-image: none;
    box-shadow: none;
}
.kiosk-settime-cancel {
    background-color: #33445a;
    border: 1px solid #6ea8ff;
    color: #ffffff;
}
.kiosk-settime-cancel:hover { background-color: #3d5169; background-image: none; }
.kiosk-settime-set {
    background-color: #1f5136;
    border: 1px solid #2f7a50;
    color: #d9ffe8;
}
.kiosk-settime-set:hover { background-color: #276244; background-image: none; }
/* The restart variant, in the error/destructive palette the confirm card uses. */
.kiosk-settime-set-restart {
    background-color: #4a1f26;
    border: 1px solid #7a3340;
    color: #ffd9dd;
}
.kiosk-settime-set-restart:hover { background-color: #5c2830; background-image: none; }
.kiosk-settime-set:disabled { opacity: 0.45; background-image: none; }

/* ── the restart screen ──────────────────────────────────────────────────── */
/* Opaque, not a scrim: nothing of the kiosk should show through or invite a
 * tap while the machine is on its way down. Same background as the root. */
.kiosk-restarting { background-color: #10141a; }
.kiosk-restarting-logo { margin-bottom: 8px; }
.kiosk-restarting-spinner {
    min-width: 40px;
    min-height: 40px;
    color: #6ea8ff;
}
.kiosk-restarting-heading {
    font-size: 30px;
    font-weight: bold;
    letter-spacing: 2px;
    color: #f2f6fa;
    margin-top: 12px;
}
.kiosk-restarting-body { font-size: 18px; color: #c2ccd8; }
";

/// Grid tiles painted from an image, as a stylesheet; empty when there are none.
///
/// The URI is percent-encoded by GIO, so a path cannot break out of the string.
pub fn tile_image_css(kiosk: &crate::config::Kiosk) -> String {
    use gtk::gio::prelude::FileExt;

    let mut out = String::new();
    for b in &kiosk.buttons {
        let Some(path) = &b.tile_image else { continue };
        let uri = gtk::gio::File::for_path(path).uri();
        let tile = format!(".kiosk-button.kiosk-button-{}", b.id);
        // Every state: :hover and :active reset background-image above. No
        // padding, at the padded tile's size (280+2*24 x 220+2*24), so it covers.
        out.push_str(&format!(
            "{tile}, {tile}:hover, {tile}:active {{ background-image: url(\"{uri}\"); \
             background-size: cover; background-position: center; }}\n\
             {tile} {{ padding: 0; min-width: 328px; min-height: 268px; }}\n\
             {tile}:active {{ box-shadow: inset 0 0 0 4px #6ea8ff; }}\n"
        ));
    }
    out
}

/// Per-button icon colours, rendered as a stylesheet.
///
/// GTK4 CSS cannot read values from the program, so a colour that arrives in
/// config has to become CSS text. These target the `kiosk-button-<id>` and
/// `kiosk-radial-item-<id>` classes that ui.rs and radial.rs already attach, so
/// nothing new has to be plumbed through the widget tree.
///
/// Values are validated as `#rrggbb` in config.rs before they reach this, which
/// is what makes the interpolation safe.
pub fn per_button_css(kiosk: &crate::config::Kiosk) -> String {
    fn rule(out: &mut String, scope: &str, id: &str, colour: &str) {
        out.push_str(&format!(
            ".{scope}-{id} .{scope}-icon {{ color: {colour}; }}\n"
        ));
    }

    let mut out = String::new();
    for b in &kiosk.buttons {
        if let Some(c) = &b.icon_color {
            rule(&mut out, "kiosk-button", &b.id, c);
        }
    }
    for menu in &kiosk.menus {
        for item in &menu.items {
            if let Some(c) = &item.icon_color {
                rule(&mut out, "kiosk-radial-item", &item.id, c);
            }
        }
    }
    out
}
