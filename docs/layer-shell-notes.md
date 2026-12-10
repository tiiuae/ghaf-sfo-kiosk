<!--
    SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
    SPDX-License-Identifier: CC-BY-SA-4.0
-->

# What cosmic-comp actually does with a BOTTOM-layer surface

Every claim the kiosk's design rests on, with the line of cosmic-comp 1.2.0 that establishes it.
Recorded because these are behaviours, not documented interfaces: they can change under a ghaf bump,
and when they do the symptom will be a kiosk that misbehaves in a way no error message explains.

Source read: the `src` of `cosmic-comp-1.2.0.drv` in the ghaf-pinned nixpkgs. (Its internal
`Cargo.toml` says `1.0.0`; that is stale upstream, not a different tree.)

| Question                                  | Answer                                                                                                     | Where                              |
| ----------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ---------------------------------- |
| Who may bind `zwlr_layer_shell_v1`?       | Only clients with **no** Wayland security context — or with `sandbox_engine == "com.system76.CosmicPanel"` | `src/state.rs:164-170`, `:704`     |
| Keyboard focus **on map**?                | **No.** `wants_focus = matches!(layer, Top \| Overlay) && …`                                               | `src/shell/mod.rs:2952-2958`       |
| Keyboard focus **on click**?              | **Yes**, if interactivity is not `None`                                                                    | `src/input/mod.rs:2151-2168`       |
| Does focus stick?                         | Yes — validity is just "is it in this output's layer map"                                                  | `src/shell/focus/mod.rs:646-648`   |
| Do pointer events arrive?                 | Yes; `BOTTOM` is the fallback hit target, after workspace windows                                          | `src/shell/focus/order.rs:338-345` |
| Is `Exclusive` keyboard mode useful here? | **No** — only `Top`/`Overlay` are considered                                                               | `src/shell/focus/mod.rs:747-763`   |
| Can Super+Q / Alt+F4 close it?            | **No** — `close_focused()` yields `None` for a layer surface                                               | `src/shell/mod.rs:1953-1989`       |
| Does it show in alt-tab?                  | **No** — the toplevel info state tracks only xdg/X11 toplevels                                             | `src/state.rs:286`                 |
| `exclusive_zone = -1` means?              | `DontCare`: ignore other surfaces' zones, take the whole output                                            | smithay `wlr_layer/types.rs:218`   |
| Output unplugged?                         | The compositor sends `closed` on that output's layer surfaces                                              | `src/shell/mod.rs:931-934`         |

## What follows for the code

- **`KeyboardInteractivity::OnDemand`.** `Exclusive` is a no-op at this layer, and `None` would make
  the buttons unreachable by keyboard entirely.
- **"Not closable" needs no shortcut stripping.** It is a property of the layer, already guaranteed.
  The shortcut lockdown in `ghaf-sfo-laptop` is about the _launcher_, not about protecting the kiosk.
- **`respect_close(false)` plus our own reconciliation.** The compositor does send `closed` on output
  removal; gtk4-layer-shell 1.3 swallows it by default. `outputs.rs` reconciles against
  `Display::monitors()` so an unplugged screen cannot leave a live window with a dead surface.
  On cosmic-comp 1.8.0 that reconciliation itself ends the kiosk, which is open: see
  [Never hide it](#never-hide-it).
- **No keyboard focus until the first click.** If the device ever has to be keyboard-drivable from
  boot with no pointer input at all, that is not achievable on `BOTTOM` in this compositor version —
  and the fix (moving to `Top`) would put application windows _behind_ the kiosk, which defeats the
  whole design. Raise it rather than working around it.

  **This is why leaving the kiosk is a compositor keybinding, not an in-app shortcut.** A GTK
  handler for `Ctrl+Alt+Shift+L` would be dead until the operator had touched the kiosk, and dead
  again the moment an application window took focus — which is exactly when a technician wants out.
  The chord is declared in `tiiuae/ghaf-sfo-laptop` as a COSMIC `Spawn` binding that stops the
  systemd unit. See `docs/config.md`.

## Verified empirically, too

Against this exact compositor binary, nested (`COSMIC_BACKEND=winit`):

```
[INFO  ghaf_sfo_kiosk] layer-shell available, protocol version 4
[INFO  ghaf_sfo_kiosk::outputs] output added (WINIT-0); creating its kiosk surfaces
```

No GTK, GSK or Vulkan errors, and the compositor stayed up. So the filter above admits a plain local
client, which is the one thing the whole design depends on.

## The floating surface

An open application covers the kiosk, and with it anything the kiosk draws. What the kiosk has to
say or ask must be seen regardless, so each output has a second surface, on `OVERLAY`
(`build_floating` in `src/surface.rs`). It covers the whole output and is transparent where it
shows nothing. On it, bottom to top:

| What                        | Where it sits                                                       |
| --------------------------- | ------------------------------------------------------------------- |
| Banner, progress cards      | Where they would on the kiosk: `src/floating.rs` repeats its column |
| Scrim                       | The whole output, application included                              |
| A corner menu's members     | Fanned out from the trigger, which stays on the kiosk surface       |
| Confirmation, Set Time card | Bottom centre and centre, each over its own scrim                   |

The restart screen is not on it: it covers the desktop, not the applications, so a marker file
that outlives its restart cannot lock the machine. Raising it closes whatever is open here.

The surface is always on screen and never has the keyboard. What changes is who gets a touch
(`Touches` in `src/floating.rs`):

| When                                 | Touches on the output |
| ------------------------------------ | --------------------- |
| Nothing on it, or a banner or a card | pass through          |
| A menu or a question is open         | all of them, here     |

### Never hide it

**cosmic-comp 1.8.0 disconnects a client that hides a layer surface.** Seen on the Dell,
2026-12-09: the first version hid this surface whenever it was empty, and the kiosk exited with
`Lost connection to Wayland compositor` 4.29 s after a tile press, twice running — the banner's
four seconds and its fold — and again each time a corner menu closed. systemd restarted it, so it
looked like the desktop blinking.

The mechanism, from source. GTK hides a window by destroying its role object and then committing
the `wl_surface` it keeps, with no buffer:

```
-> zwlr_layer_surface_v1.destroy()
-> wl_surface.attach(nil, 0, 0)
-> wl_surface.commit()
```

| Step                                                                           | Where (smithay `e3d461a`, the one cosmic-comp 1.8.0 pins) |
| ------------------------------------------------------------------------------ | --------------------------------------------------------- |
| The destroy resets the surface's layer state to defaults: size 0, no anchors   | `src/wayland/shell/wlr_layer/handlers.rs:334-365`         |
| The check added on the first `get_layer_surface` stays on the `wl_surface`     | `handlers.rs:122-127`                                     |
| The commit runs it: "width 0 requested without setting left and right anchors" | `src/wayland/shell/wlr_layer/mod.rs:477-496`              |
| That error is posted on the destroyed object, and the client is killed anyway  | `wayland-backend` `rs/server_impl/handle.rs:472-476`      |

The last row is specific to compositors built without smithay's `use_system_lib`, as cosmic-comp
is: libwayland ignores an error posted on a dead object. The error event names that dead object,
so it cannot be written either (`rs/server_impl/client.rs:197`, `:274-308`), and the client sees
only a closed socket. sway is not smithay and has no such check, which is why a test there did
not catch it.

**An output going away ends the kiosk the same way**, and did before this surface existed:
destroying a window goes through the same hide (`outputs.rs`, on removal). Seen on a lid close,
2026-10-28, with the same last line. Not fixed here. A tooltip closing is the same sequence on an
`xdg_popup`, where smithay only logs `surface missing from known popups`.

Nothing else may hide or re-map either surface: gtk4-layer-shell's `set_monitor` and
`set_namespace` after `present()` do exactly that.

### What the 1.8.0 source says, and what follows

Source read for this part: cosmic-comp **1.8.0**, the version on the laptop in 2026-12.

| Question                                 | Answer                                                                                                       | Where                            |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------ | -------------------------------- |
| Is `OVERLAY` above a full-screen window? | **Yes**, it is rendered and hit-tested before everything but the zoom UI                                     | `src/shell/focus/order.rs:93`    |
| Above the lock screen?                   | **No**, a session lock returns before any layer is considered                                                | `src/shell/focus/order.rs:88-91` |
| Keyboard focus **on map**?               | **Yes for `OVERLAY`**, unless interactivity is `None`                                                        | `src/shell/mod.rs:3049-3055`     |
| Which surface gets a touch?              | The topmost whose input region is under it                                                                   | `src/input/mod.rs:2946-2964`     |
| And the keyboard, on a tap?              | The window under the tap if the tap is outside the region; nobody new if inside it and the surface is `None` | `src/input/mod.rs:2792-2810`     |
| Does giving up `Exclusive` give it back? | **No**: a layer surface keeps the keyboard for as long as it is mapped                                       | `src/shell/focus/mod.rs:680-682` |

- **Always on screen, with one faint pixel on it.** GTK draws no frame for a window with nothing in
  it. Without a frame an empty surface keeps the last frame of the card that folded away, a line
  across the application, and a changed input region is never sent: after a menu closed, the
  application would stay dead to touch. The pixel (`never_empty` in `src/floating.rs`) is something
  to draw. It must stay above GDK's "clear" threshold, an alpha of about 0.004.
- **An empty input region unless a menu or a question is open.** The surface covers the output, so
  with the default region every touch on the application would land on it instead.
- **The whole surface while one is open.** A tap beside an open menu must close the menu, not press
  what is under it.
- **Keyboard `None`, always.** Anything else takes the keyboard on a click on a menu and keeps it
  for as long as the surface is mapped, which is now always. Nothing on the surface is typed into.
- **Escape is handled on the kiosk surface.** A corner trigger is there, so the click that opens a
  menu is what gives the kiosk the keyboard, as it always has, and it stays there until the
  operator clicks the application. A click, not a touch: cosmic-comp moves the keyboard on a
  pointer button (`src/input/mod.rs:849-868`) and on no touch path (`:1427-1481`). A menu opened
  by touch while an application has the keyboard is closed by touch.

Known limits:

- **For the length of a menu's fold**, about a third of a second, the surface still takes touches
  and its members are already dead: a tap then does nothing.
- **A member cannot be reached with Tab or the arrow keys**: the keyboard is on the other surface.
- **A screen plugged in while a menu or a question is open** does not get a copy of it.
- **A full-screen application is probably no longer scanned out directly**: there is always a
  surface above it to blend (`src/backend/kms/surface/mod.rs:1053-1056`). Not measured.

Measured, in a headless sway with a stand-in application and a scripted pointer:

- the trace has no `destroy` of a layer surface and no `attach(nil)`, and one keyboard mode per
  surface, sent once;
- with a card showing, a click on the application and one on the card itself reach the application,
  for a first card and for a second after the first has gone;
- after a card, the screen is pixel-identical to before it;
- a menu member that the application covered is pressed and runs its action;
- with a menu, a confirmation or the Set Time card open, a click on the application does not reach
  it; once closed, it does;
- a second click on the trigger closes its menu.

**Not measured on cosmic-comp**: the tables are its source, not an observation. Not measured
anywhere: touch rather than a pointer, and where the keyboard goes — the test compositor had no
keyboard. [`testing.md`](testing.md) has the device steps.
