<!--
    SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
    SPDX-License-Identifier: Apache-2.0
-->

# ghaf-sfo-kiosk

The kiosk shell for [ghaf-sfo-laptop](https://github.com/tiiuae/ghaf-sfo-laptop): a full-screen
surface that owns the display from login, presents a handful of large buttons, and falls back into
view whenever the last application closes.

It is **config-driven**. This binary contains no knowledge of what the buttons do — it renders the
list in `/etc/sfo-kiosk/config.json`, which the SFO nix module generates. Adding a button is a
change there, not here.

## What is on screen

```
┌────────────────────────────────────────────────────┐
│ SFO                 12:45              ▂▄   87%    │  status bar
├────────────────────────────────────────────────────┤
│                                                    │
│          ┏━━━━━━━━━━┓      ┏━━━━━━━━━━┓            │  the grid: the work
│          ┃    ◉     ┃      ┃    ▶     ┃            │
│          ┃   Plan   ┃      ┃  Launch  ┃            │
│          ┗━━━━━━━━━━┛      ┗━━━━━━━━━━┛            │
│                                                    │
│  (⚙)                                          (⇄)  │  corner menus:
└────────────────────────────────────────────────────┘  everything else
```

Each trigger fans its members out along a quarter arc bounded by its own two screen edges. Which
buttons are in the grid and which are behind a trigger is a decision in the config, not here — see
[Menus](docs/config.md#menus). The arc arithmetic lives in `src/radial.rs` with no GTK in it, so
"every member stays on screen" and "no two icons touch" are unit tests rather than something you
check by looking at one laptop.

## Why it is a layer-shell surface, not a window

"Always on top", "apps come on top of it" and "the kiosk is the desktop" only reconcile one way: the
kiosk is a `wlr-layer-shell` surface on the **`BOTTOM`** layer.

```
OVERLAY    ─ what the kiosk says or asks  ← transparent wherever it shows nothing
TOP        ─ cosmic-panel / dock          ← hidden while the kiosk runs
──────────── normal windows                ← come on top
BOTTOM     ─ THE KIOSK                     ← "the desktop"
BACKGROUND ─ wallpaper                     ← never visible; the kiosk is opaque
```

Everything needed follows from that one choice, and each of these is read out of cosmic-comp 1.2.0's
source rather than assumed — see [`docs/layer-shell-notes.md`](docs/layer-shell-notes.md):

| Property                               | Why it holds                                                                                                     |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Cannot be closed with Super+Q / Alt+F4 | `close_focused()` returns `None` for a layer surface                                                             |
| Never appears in alt-tab               | only xdg/X11 toplevels are registered with the toplevel info state                                               |
| Does not steal focus when it maps      | `wants_focus` is `Top`/`Overlay` only                                                                            |
| Takes focus when clicked, and keeps it | layer surfaces are valid keyboard-focus targets                                                                  |
| Apps always draw above it              | `BOTTOM` is below the workspace layer                                                                            |
| No app VM can do the same              | layer-shell is refused to any client with a Wayland security context, and waypipe stamps one on every remote app |

That last row is worth dwelling on: it is what stops an application in another VM from creating its
own layer surface and covering the kiosk.

"Apps come on top" has one exception the operator needs: what the kiosk has to say or ask must be
seen whatever application is open. A banner, a progress card, an open corner menu, a confirmation
and the Set Time card go on a second surface per output, on `OVERLAY`. It is transparent wherever
it shows nothing, never has the keyboard, and takes touches only while a menu or a question is open
— see [`docs/layer-shell-notes.md`](docs/layer-shell-notes.md#the-floating-surface). The corner buttons
themselves stay on the desktop: an application over a corner hides its button. The restart screen
stays there too, so it covers the desktop and never the applications.

## Building

```bash
nix build .#ghaf-sfo-kiosk        # unit tests run in the check phase
nix flake check                   # + clippy (deny warnings) and rustfmt
```

## Updating dependencies

Dependabot opens the weekly cargo and GitHub Actions bumps, but it has no Nix flake ecosystem, so
`flake.lock` has no robot behind it. `update-deps` is the one command that moves both:

```bash
nix run .#update-deps              # Cargo.lock + flake.lock; requirements untouched
nix run .#update-deps -- --upgrade # + raise the requirements in Cargo.toml
```

It is on `$PATH` in `nix develop` as `update-deps`, and mirrors the tool of the same name in
[ghafpkgs](https://github.com/tiiuae/ghafpkgs).

The flake moves first because the pin is the platform: it decides which rustc and which gtk4 /
gtk4-layer-shell C libraries the crates get built against, so the `nix flake check` at the end
measures the combination you are about to commit.

Without `--upgrade` nothing in `Cargo.toml` or `flake.nix` changes — only the two lock files move,
within the constraints already written down. `--upgrade` additionally runs
`cargo upgrade --incompatible`, which crosses semver majors and can break the build; review the diff
and run `nix flake check --all-systems --keep-going -L` before committing either.

One thing to know about `--upgrade`: `cargo upgrade` obeys `rust-version` in `Cargo.toml`, so a
stale MSRV there silently holds every dependency back to whatever that release supported.
`cargo update` has no such rule (edition 2021 resolves with v2), which is why the plain mode can
lock a crate the upgrade mode then refuses to raise.

## Running it without a device

The compositor has a built-in kiosk mode — `cosmic-comp <program>` runs the program as its only
client — so the surface can be exercised on a normal workstation against the **real** compositor:

```bash
COSMIC_BACKEND=winit cosmic-comp \
  ./result/bin/ghaf-sfo-kiosk --config examples/sfo.json
```

A successful start logs:

```
[INFO  ghaf_sfo_kiosk] layer-shell available, protocol version 4
[INFO  ghaf_sfo_kiosk::outputs] output added (WINIT-0); creating its kiosk surfaces
```

See [`docs/testing.md`](docs/testing.md) for what this does and does not prove.

## The one guard worth knowing about

If the compositor will not offer `zwlr_layer_shell_v1`, the kiosk **refuses to start** and exits 3.

That is deliberate. Without the check, GTK silently falls back to an ordinary window: one with a
titlebar, in the alt-tab list, closable with Alt+F4. It looks like the kiosk half-working, and it is
the single most expensive thing to diagnose on a device. The usual cause is being launched through
waypipe instead of natively in the gui-VM.

## Configuration

[`docs/config.md`](docs/config.md) is the schema. [`examples/sfo.json`](examples/sfo.json) is the
real SFO button set, and is also a unit-test fixture — a test asserts it parses with every action
resolved, so the example cannot rot.
