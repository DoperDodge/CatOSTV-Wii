# Wii Remote and Streaming Catalog Implementation Plan

*The plan as it was on the first day. Some things came out differently: calibration has
four targets instead of two, for example. The
[architecture note](../WII-REMOTE-ARCHITECTURE.md) says how it is built now.*

**Goal:** A Wii Remote (Plus) navigates, points and clicks in CatosTV and its apps
like it did on the Wii, with pairing, pointer settings, remapping, calibration and
tests under Settings → Bluetooth → Wii Remote; and the Store lists streaming
services with honest, evidence-backed compatibility status.

**Architecture:** A pure, std-only core module (`catostv_core::wiimote`) turns
timestamped remote input into outputs. A service thread in `catostv-inputd` reads
the kernel's `hid-wiimote` nodes, runs the core and performs its outputs through
the shell socket, a uinput keyboard, `zwlr_virtual_pointer_v1` and an optional
uinput gamepad. The shell configures it through `wiimote.conf`, a status file and a
control socket.

**Tech stack:** Rust 2024 (1.95), std only in `catostv-core`; egui in the shell;
kernel evdev/uinput; Wayland wire protocol; XCursor.

**Spec:** `PLAN.md`; design in `docs/WII-REMOTE-ARCHITECTURE.md`.

## Global constraints

* `catostv-core` keeps **zero external dependencies**.
* No new root service. Device access through group `input` and narrow udev rules.
* Existing remotes, controllers, keyboards, HDMI-CEC, phone remote and mouse mode
  behave exactly as before. The Wii U Pro Controller and Balance Board stay on their
  existing paths.
* Status is truthful: "IR signal detected" / "No IR signal detected". Never
  "sensor bar connected".
* No Bluetooth address and no pressed button in any log.
* Every new user-visible string is English source text plus a zh-CN translation.
* Both themes (Glassy, Flat) must work.
* No DRM circumvention, certification spoofing, provider scraping, bundled Widevine,
  or provider logos from unofficial sources.
* CI must stay green: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`,
  `cargo build --release --workspace --bins`.

## Review focus

Inputs the plan implies but does not spell out, each pinned by a test in the task
named:

1. The remote is held upside down or sideways while pointing: the hand must still
   move the way the remote moves (Task 2).
2. The remote lies still on the table facing the bar: the pointer must not twitch,
   or the screensaver never starts (Task 2).
3. A button is held while the app in front changes, or while the remote drops off:
   nothing stays pressed (Task 3).
4. `wiimote.conf` is damaged, hand-edited or from a newer version: defaults apply
   per value, user profiles that parse survive, nothing crashes (Task 1).
5. Two remotes are used at once: one pointer, no fighting, both can press buttons
   (Task 3).

## File map

| File | Responsibility |
| --- | --- |
| `crates/catostv-core/src/wiimote/mod.rs` | Module docs, re-exports |
| `…/wiimote/device.rs` | Node names, model, HID identity, battery bars |
| `…/wiimote/button.rs` | `Button`, `ButtonSet`, key-code normalization, sticks |
| `…/wiimote/action.rs` | `Action`, `PadButton`: encode, parse, labels, groups |
| `…/wiimote/bindings.rs` | `Trigger`, `Binding`, `Matcher` (press, hold, chord) |
| `…/wiimote/profile.rs` | Built-in and user profiles, conflicts, way-home rule |
| `…/wiimote/config.rs` | `wiimote.conf`: versioned text format, bounds, migration |
| `…/wiimote/pointer.rs` | IR tracking, roll, calibration, smoothing, jitter, motion |
| `…/wiimote/engine.rs` | Routing per app in front, held state, safety releases |
| `…/wiimote/seat.rs` | Several remotes: one hand, shared keys |
| `…/wiimote/status.rs` | Status file, control messages |
| `crates/catostv-core/src/wayland.rs` | Shared std-only Wayland wire client (from `toplevel.rs`) |
| `crates/catostv-core/src/wlpointer.rs` | `zwlr_virtual_pointer_v1` client and output layout |
| `crates/catostv-core/src/uinput.rs` | + virtual gamepad |
| `crates/catostv-core/src/bin/inputd/wiimote.rs` | Device threads, grab, rumble, LEDs, battery, outputs |
| `crates/catostv-core/src/bluetooth.rs` | + Wii pairing |
| `crates/catostv-core/src/providers.rs` | Streaming catalog |
| `crates/catostv-core/src/shell/wii.rs`, `settings.rs`, `shell.rs` | Settings page, flows |
| `src/ui/wii.rs`, `src/hand.rs`, `src/pointer.rs` | Drawing, the hand |
| `assets/wii-hand/`, `target-root/usr/share/icons/CatosTV-Wii/` | Hand source, cursor theme |
| `target-root/…` | udev rules, `android-pads`, `post-install`, licence record |
| `docs/`, `README.md`, `MANUAL.md`, `ANDROID.md`, `locales/` | Documentation, text |

## Tasks

### Task 1: Buttons, actions, bindings, profiles, config (pure)

**Produces**

```rust
device::Node::{Core, Accel, Ir, MotionPlus, Nunchuk, Classic}; Node::of(name: &str) -> Option<Node>
device::is_remote_name(name: &str) -> bool; device::battery_bars(capacity: u8) -> u8
button::Button; Button::from_key(node: Node, code: u16) -> Option<Button>; button::ButtonSet
action::Action::{encode() -> String, parse(&str) -> Option<Action>, label() -> String}
bindings::{Trigger, Binding, Edge}; Matcher::{on_button, tick, next_deadline, release_all}
profile::{Profile, Conflict}; profile::builtins() -> Vec<Profile>
config::{Config, PointerSettings}; Config::{parse, to_text, load, save, for_app}
```

**Tests** — normalization of every key per node; press/release/repeat/hold/chord
timing; a chord releases its members' single actions; config round trip, bounds,
damaged file, unknown version, v0 migration; conflicts and confirmed duplicates;
every built-in profile reaches Home.

### Task 2: Pointer (pure)

**Produces** `pointer::Tracker::{camera_axis, camera_frame, accel, gyro, nudge,
recenter, tick}` → `Option<Pose { x, y, roll, source }>`; `pointer::{targets,
calibrate}` for the two-target calibration.

**Tests** — a simulated remote and sensor bar (3-D projection with the camera model
Dolphin documents): yaw/pitch/roll sweep, upside down, one dot, reflections, loss and
return without a jump, bar above/below, inversion, still remote emits nothing,
calibration maps the corners.

### Task 3: Engine (pure)

**Produces** `engine::Engine` (one remote): `button`, `axis`, `camera_frame`,
`accel`, `gyro`, `screen`, `configure`, `capture`, `tick(now)` → `Vec<Out>`,
`next_deadline()`. `seat::Seat` (all remotes): one hand, shared keys.
`status::{Status, Control}`: what the service and the shell tell each other.

**Tests** — routing for shell, app, Android; Back is `KEY_BACK` over Android; held
keys released on front change, profile change, disconnect; way-home rule; capture mode
acts on nothing.

### Task 4: Device service

Virtual pointer client, virtual gamepad, `inputd/wiimote.rs`, exclusions in
`evdev.rs`, `inputd/bluetooth.rs`, `android-pads`; udev rules; pointer arbitration
between remotes. **Tests** — fixture devices (FIFOs), wire bytes against a fake
compositor, rule text; then live in headless labwc.

### Task 5: Settings, pairing, remapping, calibration, test page

`shell/wii.rs` reducer with tests in the style of `key_mapper_flow`; `ui/wii.rs`;
strings in English and zh-CN.

### Task 6: The hand

Vector source, licence record, XCursor theme, shell-drawn hand with roll, theme
switching, `post-install` migration.

### Task 7: Provider catalog

`providers.rs`, Store category, `catostv-diag providers`, sources checked on the day.

### Task 8: Documentation, packaging, verification

README, MANUAL, ANDROID, test report, release notes; full CI commands; headless
end-to-end run with screenshots.
