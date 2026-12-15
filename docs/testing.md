<!--
    SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
    SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Testing

Three tiers, in increasing cost and decreasing convenience. The point of the first two is to make
the third — which needs a laptop on a desk — as short as possible.

## 1. No display: `nix flake check`

```bash
nix flake check
```

Runs the build (unit tests execute in the check phase), `clippy --deny warnings`, and `rustfmt`.

The unit tests cover the parts where a mistake is silent rather than loud.

`src/config.rs` — the contract with `ghaf-sfo-laptop`:

- `examples/sfo.json` parses with **every** action resolved, and splits into exactly the two grid
  buttons and the Settings and Transfer members the product ships — the split, not a bare count,
  because a regression that swept every button into a menu would keep the total right;
- one malformed button does not stop the others parsing;
- the `givc-app` argv is built exactly as ghaf's own launchers build it, asserted element by element;
- a `version` from the future is refused rather than half-understood;
- an empty button list is fatal;
- unknown fields on a known action kind are tolerated;
- a `menu` naming nothing puts its button back in the grid rather than losing it, and menus do not
  nest.

`src/jobstatus.rs` and `src/actions.rs` — the progress bar, which must never claim what it was not
told:

- the status line parses, and anything else is refused rather than guessed at;
- the previous run's `done` is not taken for this run's — the bar would otherwise turn green the
  instant Clear is pressed a second time;
- a job that never reports, a socket that goes away and a job that outlives the limit all end in
  **Unknown**, never in Done;
- when `givc-cli` fails because the job did, the job's own reason is the one shown;
- a job is still started when its status socket cannot be reached;
- a job the operator backed out of ends as **Cancelled**, neither Done nor Failed;
- an awaited job stays busy past its last word until it has left the GIVC registry, and says
  nothing more on the banner when it does;
- it is released when the job itself reports `-closed`, without the registry, and its failure may
  then fold; the previous run's `-closed` releases nothing;
- the arithmetic of the five-second minimum for a failure, and telling a job's own failure text
  from another's (`src/banner.rs`); the timers themselves are only checked on a device;
- a job the registry lists as `PoweredOff` has ended;
- end to end against a local socket: a press shows exactly what the job reported, in order, and the
  button unlocks on every ending.

`src/radial.rs` — the arc arithmetic, which has no GTK in it for exactly this reason:

- every member's box stays inside the fan, for 0–6 members, on four output
  sizes. This is "bounded by the left vertical edge and the bottom edge" as an assertion rather than
  as an impression of one screenshot;
- no two icon circles come closer than the minimum gap — the property that decides whether the arc
  looks deliberate or crowded, and the reason the radius grows past the output's share when there are
  many members;
- both shipped SFO arcs clear the button grid on the laptop panel, which is the constraint that
  actually bounds the radius on the smallest output the product ships on;
- a bottom-right fan stays inside its box, opens up and to the left, and no two of its boxes overlap;
- a member takes no pointer input until it has arrived, and none while closing;
- an arrived member's box never overlaps the trigger, which is why "arrived" is a safe gate;
- the trigger on the kiosk surface sits within half a pixel of the point its members fan out from
  on the floating one, which nothing but this arithmetic keeps true.

## 2. A real compositor, no device

cosmic-comp has a built-in kiosk mode: given a program as its first argument it runs that program as
its only client, with `WAYLAND_DISPLAY` already set. So the surface can be exercised against the
**same compositor build the device runs**, on any workstation with a graphical session:

```bash
nix build .#ghaf-sfo-kiosk
COSMIC_BACKEND=winit cosmic-comp ./result/bin/ghaf-sfo-kiosk --config examples/sfo.json
```

**This genuinely proves:** that the compositor offers layer-shell to a plain local client; that the
surface maps at `BOTTOM` and anchors to the whole output; that GTK renders with no GSK or Vulkan
complaint; that the process is stable. Click around and you also cover focus-on-click, the button
grid, the banner, and that Super+Q does nothing.

The progress bar has its own bench run, since `givc-cli` and the status socket exist only on a
device. It swaps Clear's job and socket for harmless stand-ins and leaves the kiosk's side real:

```bash
nix develop --command examples/progress-demo/run.sh
```

Transfer → Clear → Yes: a card appears under the tiles, counts up and turns green. `DEMO_FAIL=1`
ends it red with the job's reason; `DEMO_SILENT=1` starts a job that never reports, which ends in
**Unknown** after 20 seconds.

The nested compositor runs the kiosk as its only client, so this cannot show anything over an
application: that is [checked on the device](#over-an-open-application).

The corner menu is worth walking by steps rather than by impression, because two of these fail in
ways that look like nothing at all:

1. Two tiles in one row and a trigger in each bottom corner: Settings left, Transfer right. Walk
   steps 2–4 of this list on both.
2. Click the trigger — the members fan out staggered, the rest of the surface dims, and the trigger
   takes its `:checked` styling. It keeps its own icon; it does not become an ✕.
3. Escape closes it. Re-open, click the dimmed area — closes. Re-open, click the trigger — closes.
   Double-click the trigger fast, twenty times: the fan ends closed every time and no member fires.
4. With the fan **closed**, a click where a member would be must hit whatever is underneath. An
   opacity-0 `Fixed` child is still clickable, so this is the regression to watch for.
5. Press Network: the fan closes first and `cosmic-settings` comes up above the kiosk, never behind
   an open fan.
6. Resize the winit window small. The fan must stay inside the surface — the radius is derived from
   the output size, and the line it logged on startup says what it chose.
7. There is **no exit affordance** anywhere: not on the arc, not in the corner.

The restart screen, driven by its marker file:

8. `touch "$XDG_RUNTIME_DIR/sfo-kiosk-restarting"` — an opaque screen covers the whole kiosk
   surface, with a spinner and "Restarting", and any open fan, question or Set Time card closes.
   Nothing under it takes a click.
   `rm` the file — it goes away again. `touch` it before launching the kiosk — it comes up
   already showing.

**It does not prove** anything about the parts that only exist inside a Ghaf image — see below.

## 3. Only on the device

- Windows from **another VM** stacking above the kiosk, and their per-VM security-context border.
  There is no bench equivalent: it needs waypipe and a real security context.
- **GIVC** end to end, with real certificates against a real admin-VM.
- **UPower** and **NetworkManager**. Neither exists on a workstation the way it does in gui-VM, where
  NetworkManager is net-VM's, republished onto gui-VM's system bus over a GIVC socket proxy.
- The **COSMIC panel** disappearing and coming back. Cycle it at least five times: a leak in
  cosmic-panel's internal space list would show up as "comes back once, then never", which reads as
  flakiness and gets misdiagnosed.
- **Crash and power-loss recovery.** `systemctl --user kill -s KILL sfo-kiosk` must leave a usable
  desktop, and so must yanking the power mid-session. gui-VM's home persists, so a failure here
  survives a reboot — this is the one bug that strands a field user.
- Multi-output hotplug, and touch input if the hardware has a touchscreen. The corner menu has no
  hover fallback anywhere, deliberately — but a member's hit target is its whole 132×104 box rather
  than the 72px circle it draws, and only a device says whether that is enough.
- **The exit chord.** `Ctrl+Alt+Shift+L` is a COSMIC keybinding written by the kiosk's own runtime
  lockdown, so it cannot be exercised here at all — a bench cosmic-comp has no such config. On the
  device, check it three ways: from the kiosk; **while an application window has focus**, which is
  the case an in-app handler could never serve; and again after exiting, where it must do nothing,
  because the binding is reverted with the rest of the lockdown.
- **The restart screen through a real reboot.** A clock correction over the threshold in
  ⚙ Settings → Set Time has `sfo-set-time` (in tiiuae/ghaf-sfo-laptop) write the marker, so the
  screen should appear the moment the confirm dialog is dismissed and stay up until the display
  powers off — no window where the kiosk sits there looking idle after the operator acted.

### Over an open application

A kiosk the compositor disconnects is restarted within seconds and looks like a blink. So as the
kiosk's own user in gui-vm, note `systemctl --user show sfo-kiosk -p NRestarts` first and again at
the end. It must not have moved, and that user's journal must have no
`Lost connection to Wayland compositor`.

Then, with an application open over the tiles and over part of a corner menu's arc, but not over
the corner button:

1. Open the menu. Every member is in front of the application, and the whole screen is dimmed.
2. Tap the application beside the menu. The menu closes and the application does not react.
3. Open it again and press a member the application covered. Its action runs.
4. Press a member that asks first (Clear). The question is in front of the application; a tap
   beside it cancels and the application does not react.
5. Run a job. The card and the banner are in front of the application, which still takes touches,
   on the card too. Afterwards nothing is left on it. Repeat with a second job.
6. Close a menu with nothing else showing, then tap the application: it reacts.
7. With a keyboard: open a menu with a click of the touchpad, not a touch, and press Escape. The
   menu closes. Click the application and type: it takes the keys, also while a banner or a card
   is up. The exit chord works while a menu is open.
