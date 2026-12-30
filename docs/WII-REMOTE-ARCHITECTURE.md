# Wii Remote and streaming support: architecture note

The note `PLAN.md` asks for (§5.1, §13). Sections 1 to 3 were written before any
code: what the fork looked like, the outside facts the design relies on, and where
the plan and the code disagreed. Sections 4 to 9 describe what was built. Base
commit: `8d187c3` (CatosTV 1.0.3.21) plus `PLAN.md`.

1. [Who owned what before](#1-who-owned-what-before)
2. [Outside facts this design relies on](#2-outside-facts-this-design-relies-on)
3. [Where the plan and the fork disagree](#3-where-the-plan-and-the-fork-disagree)
4. [The path from the remote to an app](#4-the-path-from-the-remote-to-an-app)
5. [The hand](#5-the-hand)
6. [Connecting, settings, diagnostics](#6-connecting-settings-diagnostics)
7. [Permissions and privacy](#7-permissions-and-privacy)
8. [Streaming services](#8-streaming-services)
9. [Packaging, updates and where pictures come from](#9-packaging-updates-and-where-pictures-come-from)

## 1. Who owned what before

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

## 2. Outside facts this design relies on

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
* A paired remote that sleeps can't be called by the TV. It connects when one of
  its buttons is pressed.
* wlroots releases held buttons when a virtual pointer's client goes away. Before
  0.20 it keeps the kind of scrolling (wheel, finger) only for the axis that was
  named last, so CatosTV names it after the axis.
* labwc reloads the cursor theme on `--reconfigure` (0.8.0 and later).

To check them again: Arch's packages of
[Linux](https://gitlab.archlinux.org/archlinux/packaging/packages/linux)
(`config.x86_64`) and
[BlueZ](https://gitlab.archlinux.org/archlinux/packaging/packages/bluez), the
[`autopair` plugin](https://kernel.googlesource.com/pub/scm/bluetooth/bluez/+/refs/tags/5.88/plugins/autopair.c)
of BlueZ 5.88, which also explains SYNC and 1+2,
[WiiBrew](https://wiibrew.org/wiki/Wiimote) and
[Dolphin](https://github.com/dolphin-emu/dolphin) for the remote itself,
[wlroots](https://gitlab.freedesktop.org/wlroots/wlroots) and
[labwc](https://github.com/labwc/labwc).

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

## 4. The path from the remote to an app

```text
 hid-wiimote (kernel)          catostv-inputd                             destinations
 ┌───────────────────┐   ┌─────────────────────────────┐
 │ buttons, IR, accel│──▶│ inputd/wiimote.rs           │   shell  ── ShellCommand (nav-*, home, …)
 │ MotionPlus,       │   │  one thread, all devices    │   apps   ── uinput keyboard
 │ Nunchuk, Classic  │   │            │ time + event   │──▶        zwlr_virtual_pointer_v1
 │ rumble, LEDs, bat.│◀──│            ▼                │   Android── the same two, TV keys
 └───────────────────┘   │ catostv_core::wiimote       │   games  ── uinput gamepad (own profile)
                         │  Seat → Engine per remote   │
                         │  (pure, no I/O, no clock)   │
                         └──────────▲──────┬───────────┘
              control datagrams     │      │ status file
              (rumble, capture, …)  │      ▼
                         ┌─────────────────────────────┐
                         │ catostv-shell: Settings →   │
                         │ Bluetooth → Wii Remote      │
                         └─────────────────────────────┘
```

**One owner per event.** The service grabs the remote's nodes (`EVIOCGRAB`), and
`evdev::Watcher`, the Bluetooth key relay and `android-pads` skip them. Its own
virtual devices are named `CatosTV …` and are never read back. A press goes to
exactly one place, chosen when the button goes down; letting go undoes exactly
that, whatever has changed in between.

**All decisions are in a pure core module** (`catostv_core::wiimote`): input with a
time in seconds goes in, a list of outputs comes out. The tests drive it with a
simulated remote, sensor bar and TV. The device layer (`bin/inputd/wiimote.rs`,
`bin/inputd/tv.rs`) only moves bytes.

| In front | Buttons | The hand |
| --- | --- | --- |
| CatosTV | The shell's own commands (`nav-up`, `select`, `back`, …) | Always, drawn by the shell |
| A Linux app | Keys from a virtual keyboard | Only with *Mouse* on for this app (Quick settings), or with a profile that wants it |
| An Android app | The same keyboard with a TV remote's keys | Only with a profile that wants it; Android draws its own arrow |
| A game with the *Game controller* profile | A virtual Xbox-style controller | No |

**Nothing stays pressed.** Every held key, mouse button, controller button and the
rumble motor are let go of when the app in front changes, the remote disconnects,
the profile changes or the service ends. If the service is killed, the kernel does
it for the keyboard and controller and the compositor for the pointer.

A remote that only falls silent, because a battery fell out or somebody carried it
away, is reported by Bluetooth after 20 seconds. So a remote that holds something
down and says nothing for 0.7 seconds is asked for its battery level. The driver
waits one second for the answer; if none comes, everything is let go of.

**There is always a way Home.** Every shipped profile leaves Home to CatosTV, except
*Hands off*, which leaves everything to the game. A profile without a way Home still
goes there when the Home button is held for 1.5 seconds.

**Several remotes** (`seat.rs`): up to four, one per player light. Each has its own
buttons and its own game controller. There is one hand, and it belongs to the remote it
was last asked for with. Moving a remote asks for it, unless it only drifts, so one that
is taken up has it at once, and one that lies there never gets it, whatever happens in
front of it. While somebody points with another remote it takes a press that may need
the hand, such as OK; the volume, Back or Home leave it to them. If that one sees the
bar and this one doesn't, the hand stays where it is, and the D-pad of this one puts it
aside in CatosTV: it would take the selection back. OK on another one that sees the bar
only brings its hand: it would press what the first one has selected.

The place of the system's pointer goes from one remote to the next (and stays with the
seat when a remote is switched off), so that it is put out of sight when an app opens,
whoever moved it last. If a mouse has moved it since, it is left alone; the shell sees
that and tells the service.

**Batteries.** The camera runs only while a hand is wanted and sleeps after five
minutes without use. The remote is disconnected after 15 minutes (a setting), which
switches it off. With one bar of four left, a note says so once per connection.

## 5. The hand

1. **Dots → bar.** The pair of dots that looks most like the bar: level (the
   accelerometer knows which way is down), where it was a moment ago, and as wide.
   One dot is enough while the other is out of view: if it is where an end of the bar
   was, or nothing else was in view, and not for longer than a minute. Any other
   single dot may be a lamp or the sun. The hand follows it as the best guess (one
   end of a bar can be covered from the start), until the D-pad or a stick is used.
2. **Bar → aim.** The middle of the bar, turned back by the remote's roll.
3. **Aim → screen.** Calibration asks for four targets and keeps the screen's four
   corners as the camera sees them. Two would do for somebody right in front of the
   TV; from the side the bar looks tilted, more so the further away from it the
   remote points, and only all four show that. In simulated rooms, with seats up to
   35° to the side, the hand was off by 1.4 % of the screen's height on average and by
   6.2 % at worst (with two targets: 2.6 % and 19.9 %). Aiming about 2 cm beside the
   targets makes that 4.5 % on average. Working out a seat that fits the four aims,
   instead of keeping them as they are, would make it 3.6 %, but it would go wrong with
   a bar in an unusual place. Without calibration a 50" TV at 2.5 m is assumed.
4. **Screen → hand.** Smoothing that follows quicker the further the hand is behind,
   then a small radius the aim can wander in without moving it. In a simulated
   hand's movements this lagged 10 to 20 ms where a One-Euro filter of the same
   steadiness lagged 20 to 50 ms. Pressing a button holds the hand still for a
   moment, so that a click lands where the hand was.
5. **At rest** (`lights.rs`). The picture is never quite still, not even with the
   remote on the table: a dot goes to and fro between neighbouring pixels. When the
   lights of the bar have on average stayed within three pixels for three seconds, the
   remote lies there. It does so until they are seen to move with it, or the bar is
   seen somewhere else. Otherwise the hand would never leave the home screen, the
   camera and the remote would never go to sleep, and a website's player would keep its
   buttons on the picture.

   What else can be seen is no movement. The bar goes off and on with the TV. Somebody
   walks past and covers one LED after the other, so that what is left of a light is a
   little beside its place, along the bar. A lamp goes on: those that were in view
   together with the bar are known, and one on its own counts only when it moves. None
   of that brings a hand onto a film. It comes back when the remote is moved or a
   button is pressed that needs it, and that press does nothing else. In simulated
   rooms every remote on a table came to rest, and none in a calm hand. (How much a
   real camera flickers is not known; the simulated ones did by up to two pixels.)

The kernel only reports what has changed. No report means the same picture again, so
the hand still arrives where the remote points when nothing more comes.

The result goes to the compositor as an absolute position on the chosen display
through `zwlr_virtual_pointer_v1` (`wlpointer.rs`). A uinput mouse moves by steps and
goes through pointer acceleration, and an absolute uinput device would be a tablet to
libinput. Its events carry the system's monotonic time, as those of real devices do.
Firefox relies on that and tells websites, and those made with Vue 2 ignore a click
that seems older than the button it hits.

**Who draws it.** On CatosTV's own screens the shell draws the hand (`src/hand.rs`),
so that it turns with the remote, presses, shows its player number and fades, and
turns the compositor's cursor off meanwhile: there is never a second one. Everywhere
else the compositor draws the same hand from the cursor theme `CatosTV-Wii`
(`wiimote/theme.rs`): while a Wii Remote is connected, one line more in labwc's
`environment` file names that theme, and taking it out again brings back what was
there. With HDR on, labwc goes by a copy of that file, which gets the line as well.
The hand is about a tenth of the screen's height, as on the Wii, and follows the
display's scale.

**The screensaver** ends with any button and with a movement (`src/pointer.rs`).
Whoever chooses *Sleep* with the hand still holds the remote, so movements only count
once the pointer has rested for ten seconds. A pointer that the compositor merely
reports again, in the same place, has not moved.

With the screensaver off **the display goes off** instead. The least movement and every
key light it again: swayidle sees to that, and so does the shell (`idle.rs`),
because swayidle hears nothing while a player keeps the TV awake, not even from behind
CatosTV. Buttons are no such input: on CatosTV's pages they come as messages
(`ipc.rs`), and with nothing to draw the shell's own loop rests. So the thread that
receives them lights the display. What is pressed in the first second after that does
nothing, as after standby (`power.rs`). Neither does letting go of what lit it. A button
that has nothing to say there, because it has no job or changes the profile, sends
`wake`, and so does a remote that connects.

While it is dark, CatosTV still counts as what is in front. Taken for an app, it made
the service put the pointer aside, and that movement lit the display again. For the same
reason nobody brings CatosTV to the front when a film, a song or an app ends meanwhile:
the keys that do so are input like any other. Something else can light the display, too,
swayidle for a film that starts to play behind Home for example. Nothing is drawn while
it is off. If something is, more than 1.5 s after it went off, it must be on again, and
Home is shown (`display.rs`). A film from a phone lights the display before its player
opens: labwc has no size for a full-screen window while the display is off, and the
picture would stay small in a corner.

**Without a sensor bar** the D-pad moves the selection as with every remote. A stick
can move the hand, and *Point without a sensor bar* moves it by turning the remote
(MotionPlus) or tilting it (accelerometer). That is off at first and called less
exact, because motion drifts and can't know where the screen is.

In mouse mode the D-pad then moves the pointer and B ends it, as with every remote.
With a bar in view, both belong to the app. A bar can go off, so it counts only if it
was seen within the last minute and the D-pad was not used since. That is decided when
the app comes to the front, and once more when the bar comes into view, so that the
arrows don't change their meaning in the middle of an app.

The same goes for a profile that shows the hand in apps. In *Pointer and mouse* the
D-pad scrolls up and down; without a bar it moves the pointer all four ways, and holding
B scrolls. In Android, which is made for arrows, it does so only in a profile without
them.

**The settings page** says "IR signal detected" or "No IR signal detected", never
"sensor bar connected": the bar is nothing but two lights.

## 6. Connecting, settings, diagnostics

**Pairing** (`wii-pair`, `wiimote/pairing.rs`). The helper runs only while the dialog
*Connect a Wii Remote* is open, at most 45 seconds, and ends when its stdin closes;
BlueZ then ends the search with it. It takes the first Wii Remote that answers,
pairs, trusts and connects it. BlueZ's own `autopair` plugin answers with the PIN, so
there is no pairing agent and no Bluetooth code of our own. The TV itself never
becomes visible. *Forget* asks first, then removes the pairing.

BlueZ asks for a device's name only when a search of ten seconds is over, and the
remote answers for no more than twenty. So the helper starts as soon as a device of a
Wii Remote's kind answers (class `0x002504` or `0x000508`), and the connection brings
the name. Only with the right one is the device trusted. Anything else is dropped and
forgotten again, and the search goes on. BlueZ would rest for five seconds after each
search; the helper starts the next one at once. A remote whose pairing fails or is
called off is forgotten too, or BlueZ would keep it in its list.

**Several Bluetooth adapters** (`bluetooth/adapters.rs`), such as a USB stick beside a
built-in one. The helper searches with all that are on. `bluetoothctl`, which CatosTV
otherwise uses, knows only the one BlueZ met last; with several, BlueZ is asked
directly (`busctl`), so that every device is in the lists and can be disconnected and
forgotten.

**Settings** (`wiimote/config.rs`) are in `~/.config/catostv/wiimote.conf`: versioned
text, written atomically, checked line by line when read. A damaged line costs only
that line; the heading of a profile or an app costs what is under it, which would
otherwise go to the one above. Shipped profiles are written only when somebody changed
them, so an update can still improve the others.

**Service and shell** talk through two files in the user's runtime directory
(`wiimote/status.rs`): a status file the service writes, and a socket for requests.
A request that takes the buttons away (the test page, setting up a button) holds for
1.5 seconds and is repeated while the page is open. A shell that hangs never leaves
the remote without its buttons.

**Diagnostics.** `catostv-diag wiimote` prints the driver, Bluetooth, the remotes'
parts and the service's view of them, without addresses. The *Help* page in Settings
shows the same in plain words and says what is missing. The service's log says when a
remote comes and goes and what didn't work.

## 7. Permissions and privacy

* The service is `catostv-inputd`, which already ran as the TV account with the group
  `input`. **No new root service.** It reads `/dev/input`, writes `/dev/uinput` and
  the remote's rumble, all of which that group already could.
* The four player lights belong to root. `70-catostv-wiimote.rules` gives the group
  `input` their brightness and nothing else.
* Opening a service's page in Google Play is a root unit (`catostv-android-store@`),
  like the ones that open and close Android apps. polkit allows exactly "start", for
  the TV account, with a checked package name.
* Nothing leaves the TV: no account, no server, no telemetry.
* Logs name the kind of remote, never its Bluetooth address, and never which buttons
  were pressed.

## 8. Streaming services

`catostv_core::providers::PROVIDERS` holds one entry per service: its ways (CatosTV
app, Android TV app, website), what each needs, the input it takes, the copy
protection, and the service's own words with link and date. The Store's section, the
launch code, `catostv-diag providers` and the tables in
[STREAMING-SERVICES.md](STREAMING-SERVICES.md) all read it from there; a test keeps
the page and the catalog the same.

**The status is worked out, not written down.** A way is *Blocked by provider/device
requirements* where the service's own rules leave CatosTV out. Otherwise it follows
from records of tests (`providers/record.rs`), one small file per test. *Verified*
takes a protected title and all nine steps of the rubric; without a record there is
no claim.

**Websites as apps** (`providers/website.rs`). A site added from the Store opens
full screen in Firefox with a profile folder of its own and is an app like any other.
Which sites were added, and whether the user allowed protected video, is in
`ui.conf`; cookies stay in Firefox's profile. The site sees Firefox on Linux, which is
the truth. If the user allows it, Firefox itself fetches Widevine from Google, as in
any other Firefox; CatosTV ships none.

**Android apps** come from Google Play only: CatosTV opens the app's page there.

**What CatosTV doesn't do**: pass itself off as a certified device or another browser,
ship or change a DRM module, or call a blocked way supported.

## 9. Packaging, updates and where pictures come from

* Everything ships in `target-root/`, which the installer, updates and
  `scripts/deploy.sh` copy. No package was added: the kernel driver, BlueZ and
  python-gobject are on every CatosTV already.
* The cursor theme's other names (`pointer`, `text`, …) are links. `wii-cursors` makes
  them in `post-install`, because neither the repository nor an update package
  carries links.
* **Editions.** CatosTV's update server only has the original's releases. The next one
  would have replaced this fork's programs and taken the Wii Remote away.
  `updates.conf` now names the edition (`edition = wii`), releases can name theirs, and
  a TV installs only its own. The installer takes the packages of the day its ISO was
  built from when there is no release of its edition.
* **The hand** is a new drawing (`assets/wii-hand/draw.py` holds its shapes);
  `SOURCE` next to it says what it was compared with, and what its licence can't
  cover.
* **The pictures of the remote, Nunchuk and Classic Controller** are drawn by the
  settings page itself (`src/ui/wii.rs`) from measured outlines. No photo and no
  provider's logo is in the repository; services show the first letter of their
  name.
