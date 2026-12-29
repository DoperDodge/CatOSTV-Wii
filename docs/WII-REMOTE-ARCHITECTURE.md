# Wii Remote and streaming support: architecture note

This is the Phase 0 note `PLAN.md` asks for (§5.1, §13): what the fork looks
like today, who owns which part of the input path, where the plan and the code
disagree, and what was decided. Base commit: `8d187c3` (CatosTV 1.0.3.21) plus
`PLAN.md`.

## 1. Who owns what today

| Concern | Owner | Notes |
| --- | --- | --- |
| Bluetooth discovery, pairing, connection | `catostv-core/src/bluetooth.rs` (drives `bluetoothctl`), pairing agent `target-root/usr/local/lib/catostv/bt-pair` | Runs on the shell's background jobs. |
| Reading remotes, keyboards, controllers | `catostv-inputd` (`bin/catostv-inputd.rs`, `evdev.rs`) | Passive evdev reader, session user, group `input`. No root. |
| Normalizing controllers | `gamepad.rs` (`PadMapper` → `PadOut`) | Fixed set of navigation actions. |
| Navigation into the shell | `ipc.rs`: one datagram per action on `$XDG_RUNTIME_DIR/catostv-shell.sock` | `nav-up`, `home`, `quick`, … |
| Keys into apps | `uinput.rs` virtual keyboards; `translate()` turns Back into `KEY_BACK` for Android | |
| Pointer for mouse apps | "Mouse mode": `cursor.rs` + the `Mouse` part of `catostv-inputd` | Relative uinput mouse. The shell decides per app and writes `catostv-pointer`. |
| What is in front | The shell's app watcher thread → `$XDG_RUNTIME_DIR/catostv-front` (`shell`, `app`, `android`) | The shell's own UI loop is **paused** while an app is in front. |
| Global Home / Quick Settings / volume | labwc key bindings (`rc.xml`) and `ShellCommand` | Home first raises CatosTV's desktop, then sends `home`. |
| Compositor and seat | labwc (Arch 0.20.x, wlroots 0.20) | Supports `zwlr_virtual_pointer_v1`. |
| System cursor | XCursor theme named in labwc's `environment` (`XCURSOR_THEME=Adwaita`) and `catostv-session` | The shell only shows or hides it (`src/pointer.rs`). |
| Android input | Waydroid's Wayland bridge for keys and pointer; `android-pads` creates evdev nodes for real controllers | Android draws its own pointer into the Wayland cursor. |
| Settings | `settings.rs` (rows) + `shell.rs` (reducer) + `src/ui/shell.rs` (drawing); `~/.config/catostv/ui.conf` | Rows may only show what the system reported. |
| Text | `src/i18n.rs`: the English source string is the key; `locales/*` holds zh-CN | |
| Packaging | `target-root/` is copied into the ISO and updates; per-release steps live in `usr/local/lib/catostv/post-install` | |

## 2. Upstream facts this design relies on

Checked against the sources on 2026-12-29:

* Arch's kernel has `CONFIG_HID_WIIMOTE=m`, `CONFIG_UHID=m` and
  `CONFIG_INPUT_UINPUT=m`. Its `hid-wiimote` driver already exposes buttons, IR
  dots, accelerometer, MotionPlus, Nunchuk, Classic Controller, rumble, battery
  and LEDs. No raw Bluetooth code and no libxwiimote are needed.
* BlueZ 5.80 moved the Wii PIN logic into its always-built `autopair` plugin
  (Arch ships 5.88). Pairing works with the red **SYNC** button. Holding 1+2 does
  not create a bond, and BlueZ refuses unbonded HID connections by default, so
  CatosTV only documents SYNC.
* The IR camera reports four dots, 0–1023 × 0–767; a missing dot reads 1023.
  Raw X grows to the right in the camera image, raw Y grows upward.
* The accelerometer's axes are +X left, +Y back, +Z up.
* The battery byte is not a percentage: a fresh set of batteries reads roughly a
  third to three quarters of the scale. Dolphin's fit to the Wii's own four bars is
  used, and CatosTV shows bars.
* wlroots releases held buttons when a virtual pointer's client goes away.
* labwc reloads the cursor theme on `--reconfigure` (0.8.0 and later).

## 3. Where the plan and the fork disagree

1. **There is no "existing CatosTV hand".** The session uses the stock Adwaita
   arrow. The Wii hand therefore ships as an XCursor theme (used by labwc and
   every app that follows the system cursor), and the shell draws the same hand
   itself when a Wii Remote moves it, so that it can tilt with the remote.
2. **A Wii Remote already half works today**, as a generic controller: its core
   node has a gamepad button. A, B and Home did something, everything else was lost.
   The new service must own those nodes and the generic reader must skip them. The
   Wii U Pro Controller and the Balance Board stay on their existing paths.
3. **Bluetooth remotes are listed under Navigation & controllers**, not under
   Bluetooth. The plan asks for a section under Bluetooth, so Bluetooth gets a
   *Wii Remote* entry with its own page.
4. **Settings has no room for a 13th category**; the page is a sub-page of
   Bluetooth built from the existing rows.
5. **Default Home tiles are deliberately not browsers** (a test enforces it). The
   provider catalog is separate data shown in the Store.
6. `android-pads` rejected every device below `/devices/virtual/`. BlueZ now
   creates Bluetooth controllers through uhid, which lives there too, so Bluetooth
   controllers never reached Android. Only uinput devices
   (`/devices/virtual/input/`) need to be rejected.
7. **Android draws its own mouse pointer.** Waydroid hands that picture to the
   compositor as the Wayland cursor. There is never a second cursor, but inside
   Android apps the pointer is Android's, not the hand.
8. The development machine for this work has no Bluetooth radio, no `/dev/uinput`,
   no Wii Remote, no TV and no streaming accounts. Everything that needs them is
   marked untested in `docs/TEST-REPORT.md`.

## 4. Design

```text
 hid-wiimote (kernel)          catostv-inputd                             destinations
 ┌───────────────────┐   ┌─────────────────────────────┐
 │ buttons, IR, accel│──▶│ inputd/wiimote.rs (devices) │   shell  ── ShellCommand (nav-*, home, …)
 │ MotionPlus,       │   │  one reader thread per node │   apps   ── uinput keyboard
 │ Nunchuk, Classic  │   │            │                │──▶        zwlr_virtual_pointer_v1
 │ rumble, LEDs, bat.│◀──│            ▼                │   Android── same keyboard/pointer, TV keys
 └───────────────────┘   │ catostv_core::wiimote       │   games  ── uinput gamepad (optional)
                         │  Engine (pure, no I/O)      │
                         └──────────▲──────┬───────────┘
              control datagrams     │      │ status file
              (rumble, capture, …)  │      ▼
                         ┌─────────────────────────────┐
                         │ catostv-shell: Settings →   │
                         │ Bluetooth → Wii Remote      │
                         └─────────────────────────────┘
```

* **One owner per event.** The service grabs the remote's nodes (`EVIOCGRAB`), and
  `evdev::Watcher`, the Bluetooth key relay and `android-pads` skip them. Its own
  virtual devices are named `CatosTV …` and are never read back.
* **All decisions are in a pure core module** (`catostv_core::wiimote`): it takes
  timestamped input and returns a list of outputs. It is tested with a simulated
  remote and sensor bar. The device layer only moves bytes.
* **Pointer**: IR dots → one tracking point (two dots, or one dot plus the last known
  bar shape) → roll-corrected aim → calibrated screen position → smoothing that
  follows quicker the further the hand is behind → a small radius the aim can wander
  in without moving the hand → absolute motion on the chosen display. In a simulated
  hand's movements the smoothing lagged 10–20 ms where a One-Euro filter of the same
  steadiness lagged 20–50 ms. Pressing a button holds the hand still for a moment, so
  that a click lands where the hand was.
* **Where the hand is active** follows mouse mode: always in CatosTV itself; in an
  app only while mouse mode is on for it (Control Center → Mouse), or when the
  app's own Wii profile says so. That keeps it off protected playback.
* **Several remotes**: each has its own buttons and its own game controller, up to
  four. There is one hand; the remote whose button was pressed last moves it.
* **Safety**: every held key, mouse button, gamepad button and the rumble motor are
  released when the app in front changes, the remote disconnects, the profile
  changes, or the service ends. A profile without a way Home still goes Home when
  the Home button is held for 1.5 s.
* **Settings** live in `~/.config/catostv/wiimote.conf`: versioned, validated on
  load, unknown lines ignored, atomic writes.
* **Status truthfulness**: the shell shows "IR signal detected" or "No IR signal
  detected", never "sensor bar connected".
* **Privacy**: no account, no network, no telemetry. Logs name the kind of remote,
  never its Bluetooth address, and never which buttons were pressed.

## 5. Provider catalog

`catostv_core::providers` holds one record per service (routes, input modes,
requirements, DRM, evidence, status). The Store lists them. A record is
**Verified** only with a complete test record (§7.4 of the plan); the type system
refuses to report Verified without one. Services whose official requirements rule
out this device are **Blocked by provider/device requirements** with the reason
and source.
