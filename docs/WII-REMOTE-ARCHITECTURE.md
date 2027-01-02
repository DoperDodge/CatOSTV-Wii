# Wii Remote and streaming support: architecture note

The note `PLAN.md` asks for (§5.1, §13). Sections 1 to 3 were written before any
code: what the fork looked like, the outside facts the design relies on, and where
the plan and the code disagreed. Sections 4 to 13 describe what there is now. Base
commit: `8d187c3` (CatosTV 1.0.3.21) plus `PLAN.md`.

1. [Who owned what before](#1-who-owned-what-before)
2. [Outside facts this design relies on](#2-outside-facts-this-design-relies-on)
3. [Where the plan and the fork disagree](#3-where-the-plan-and-the-fork-disagree)
4. [The path from the remote to an app](#4-the-path-from-the-remote-to-an-app)
5. [The hand](#5-the-hand)
6. [The hand in apps](#6-the-hand-in-apps)
7. [The hand in Android](#7-the-hand-in-android)
8. [The on-screen keyboard](#8-the-on-screen-keyboard)
9. [Connecting, settings, diagnostics](#9-connecting-settings-diagnostics)
10. [Permissions and privacy](#10-permissions-and-privacy)
11. [Streaming services](#11-streaming-services)
12. [Packaging, updates and where pictures come from](#12-packaging-updates-and-where-pictures-come-from)
13. [A game has the remotes themselves](#13-a-game-has-the-remotes-themselves)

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

As it was found. Two of these have changed since: one program draws the hand everywhere
now ([5](#5-the-hand)), and Android has the hand as well ([7](#7-the-hand-in-android)).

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
 │ MotionPlus,       │   │  one thread, all devices    │             zwlr_virtual_pointer_v1
 │ Nunchuk, Classic  │   │            │ time + event   │──▶apps   ── uinput keyboard, touch screen
 │ rumble, LEDs, bat.│◀──│            ▼                │   Android── the same two, TV keys, and a
 └───────────────────┘   │ catostv_core::wiimote       │             helper that knows its screen
                         │  Seat → Engine per remote   │   games  ── uinput gamepad (own profile)
                         │  (pure, no I/O, no clock)   │
                         └──────────▲──────┬───────┬───┘
              control datagrams     │      │       │ where each hand is
              (rumble, capture, …)  │      ▼       ▼
                         ┌────────────────────┐  ┌─────────────────────────────┐
                         │ catostv-shell:     │  │ catostv-overlay: the hands, │
                         │ Settings →         │  │ the on-screen keyboard,     │
                         │ Bluetooth →        │  │ over whatever is in front   │
                         │ Wii Remote         │  └─────────────────────────────┘
                         └────────────────────┘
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
| CatosTV | The shell's own commands (`nav-up`, `select`, `back`, …) | Moves the pointer; A is a click |
| A website, a Linux app, a Store app | Keys from a virtual keyboard | A finger on a touch screen; the pointer goes along unseen |
| An Android app | The same keyboard with a TV remote's keys | A finger, or what a TV remote would do there |
| Anything with the profile *Pointer and mouse* | As above | A mouse |
| A game with the *Game controller* profile | A virtual Xbox-style controller | None |
| A Wii game in CatosTV's Dolphin | The game reads the remote itself ([13](#13-a-game-has-the-remotes-themselves)) | The game's own |

**Nothing stays pressed.** Every held key, mouse button, finger, controller button and
the rumble motor are let go of when the app in front changes, the remote disconnects,
the profile changes or the service ends. If the service is killed, the kernel does it
for the keyboard, the touch screen and the controller, and the compositor for the
pointer.

A remote that only falls silent, because a battery fell out or somebody carried it
away, is reported by Bluetooth after 20 seconds. So a remote that holds something
down and says nothing for 0.7 seconds is asked for its battery level. The driver
waits one second for the answer; if none comes, everything is let go of.

**There is always a way Home.** Every shipped profile leaves Home to CatosTV, except
*Hands off*, which leaves everything to the game. A profile without a way Home still
goes there when the Home button is held for 1.5 seconds.

**Several remotes** (`seat.rs`): up to four, one per player light. Each has its own
buttons, its own hand, its own finger in apps and its own game controller, and behaves as
if it were alone. Two things exist only once, the system's pointer and what it selects on
CatosTV's pages, so one hand leads: the one that was asked for last. Moving a remote asks
for it, unless it only drifts, so one that is taken up has it at once, and one that lies
there never gets it. On CatosTV's pages a press with another hand takes the lead first and
then presses what that hand is on. The D-pad puts all hands aside there, or the pointer
would take the selection back.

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

The pointer gets the result as an absolute position on the chosen display, through
`zwlr_virtual_pointer_v1` (`wlpointer.rs`). A uinput mouse moves by steps and
goes through pointer acceleration, and an absolute uinput device would be a tablet to
libinput. Its events carry the system's monotonic time, as those of real devices do.
Firefox relies on that and tells websites, and those made with Vue 2 ignore a click
that seems older than the button it hits.

**Who draws it.** `catostv-overlay`, a program of its own (`src/overlay.rs`), draws the
hand of every remote, over Home as over every app. So there is one hand in the code, and
it looks the same everywhere: the same size (about a tenth of the screen's height, as on
the Wii), turned with the remote, closed while it presses or holds on to something, with
its player's number, fading when it goes. Each hand is a small picture on the
compositor's layer *overlay*, which it moves about and which lets all input through.
(labwc takes the layer below, *top*, away under full-screen windows.) It is drawn again
only when it looks different. Without a hand there is nothing on the screen, and a film
goes straight to the display as before.

`catostv-inputd` tells it where each hand is (`hands.rs`). One message is the whole state
of a hand, so a lost one doesn't matter, and a hand nobody has spoken of for 1.6 seconds
goes by itself. CatosTV's pages tell whether there is something to press under the hand
that leads: if not, it opens.

**The system's pointer** is where the leading hand is, except in Android, and must not
be seen. It gets a cursor theme of clear pixels, `CatosTV-Unseen` (`wiimote/theme.rs`):
one line more in labwc's `environment` file, and taking it out again brings back what was
there. With HDR on, labwc goes by a copy of that file, which gets the line as well. A
running Firefox had lost its arrow after 40 ms and had it back after 50. Programs for X11
draw the arrow themselves; the X server hides it for everybody while CatosTV asks it to
(`x11.rs`).

Whoever moves a mouse or a touchpad gets the arrow back, and the next movement of a
remote takes it away again (`inputd/mice.rs`). Where the overlay can't draw, the pointer
itself is the hand, from the theme `CatosTV-Wii`. *Pointer → Wii hand in apps* can turn
the hand off in apps (an ordinary arrow moves there then) or keep it for mice as well.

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

## 6. The hand in apps

**The hand is a finger.** Apps know what a finger on a screen means: a tap presses, moving
drags or scrolls and runs out, holding still is a long press. So A puts a finger down where
the hand points, and nobody has to know which of these an app will make of it. The finger
belongs to a virtual touch screen (`touch.rs`, `/dev/uinput`) with one finger for each
remote. To the compositor it is a real one. It lies over all displays together, so a place
on one of them is worked out for the whole arrangement (`outputs.rs`).

The pointer goes along unseen with the hand that leads, so what is under it lights up as
it does under a mouse. While a finger is down it waits where that came down: what
scrolls by lights up nowhere.

What was found out on the virtual TV, with a real kernel, labwc 0.20.3 and real programs:

* Firefox gets touches. A tap is a click, holding for 1.2 s opens its context menu and is
  no click, dragging scrolls and runs out, and two hands arrive as two fingers.
* A program that knows no touch gets a mouse from labwc: a movement, the left button, a
  drag.
* mpv makes mouse clicks of touches by itself. It needs `input-builtin-dragging=no`, or a
  finger would move its window.
* labwc hides its own pointer at a touch and shows it again when the pointer moves.

Three kinds of windows are treated in their own way:

* **CatTube's own pages** follow the pointer with their selection, like CatosTV's do. A
  finger that drags would open what it ends on. There A is a click when it is let go of,
  holding and moving is the wheel, and holding still is *Options* (`gamepad::FOLLOWING`).
* **The film players** (CatTube's, Catfyn's, the one of Files) were made for OK and the
  arrows. `player-hand.lua` teaches them a finger: a tap brings the controls, the next one
  pauses, the bar can be held and moved, lists can be pulled.
* **The profile *Pointer and mouse*** makes the remote a mouse, with a left and a right
  button and a wheel. It is for programs that want exactly that.

CatosTV's own pages don't use the finger. There the hand moves and clicks with the
pointer, as it always did, and a page that is held follows the hand (`src/pointer.rs`):
the selection goes on by one whenever the hand has come far enough, and the list with it.
A list that is only pointed at stays where it is, or something else would be under the
hand a moment later (`src/scroll.rs`).

## 7. The hand in Android

CatosTV installs Android TV, and its apps are made for a remote with arrows. On the
virtual TV, with Android TV 16 and Jellyfin for Android TV:

| | A finger taps | OK on what has the focus |
| --- | --- | --- |
| Android's settings | Opens it | Opens it |
| The file manager, a web page in an app | Opens it | Opens most of it |
| A card of the home screen, a profile in Jellyfin's "Who's watching?" | **Nothing happens** | Opens it |

A mouse click does nothing on those cards and profiles either. They are made with the
toolkit for TV apps (Leanback), so other apps made with it may be the same. Its rows don't
follow a finger: they move when the focus does.

So there is **a helper inside Android** (`android/hand/Hand.java`, 13 kB, no app and
nothing to install). It tells what lies under each hand and gives it the focus when A is
pressed, and the service makes of that what a remote would do (`android_hand.rs`):

* On something that takes the focus, A is OK, and holding A is OK held down.
* A list that is held follows the hand, by moving the focus.
* On web pages, sliders, games and apps for phones, where a finger does the right thing,
  A stays a finger. So it does while the helper isn't there or doesn't answer within a
  second.

TV apps show what has the focus, not what a hand is on. So the overlay draws a frame in
the player's colour around that.

The helper uses Android's interface for test programs (`UiAutomation`), which shows the
places of things on the screen and what they can do. It runs as Android's own user
`shell`, the one that *adb* uses. Only root can start something in Android's container, so
a unit does (`catostv-android-hand@.service`), when the service connects to its socket, which
only the TV account can open. It ends with that connection. Android has only one such
interface: while a hand is used there, a test program that wants it has to wait.

Worth knowing for whoever works on this:

* All of Android shows in one window, whatever app is in front. CatosTV can't tell them
  apart from outside.
* Android draws an arrow where a mouse moves. So nothing moves the pointer there, and there
  is no second cursor.
* Android answers questions about an app from a copy, and a web page renews that only
  while somebody asks. The helper has the copy cleared before it believes it
  (`clearCache`).
* A web page inside an app (WebView) is one thing for Android and never says which of its
  boxes has the focus. Every part of it that is looked at takes 15 to 20 ms on the virtual
  TV. So the helper looks at what lies under the press first, and goes through the rest
  only now and then, for 0.3 s at most. In a very large page, a box that wasn't pressed
  itself may not be found.
* Game controllers reach Android on a way of their own (`android-pads`), not through the
  compositor.
* On an image without Google's services, Android's first screen was LineageOS's own setup.
  `android-tv-density` switches that off at every start of Android.

## 8. The on-screen keyboard

Websites and apps get the keyboard CatosTV's own pages have. `catostv-overlay` draws it
(`src/overlay/keyboard.rs`), and its rules are in `app_keyboard.rs`.

**When it opens.** When a press led to a text box. Programs tell the compositor when one of
their text boxes waits for text (`zwp_input_method_v2`), but they also do that when a window
comes back to the front or a page puts the cursor somewhere by itself. So a box counts only
within 2 seconds after a press in the app, and a password box within 8, because many sites
ask for it on a second page. A click with a real mouse doesn't open it: there is a real
keyboard, too. In Android the helper tells it. Programs that tell nobody (those for X11,
such as Steam, and those made with Chromium) get it from **Keyboard** in Quick settings, or
from a button with the job *On-screen keyboard*, and then it stays until it is closed.

**When it goes.** With Back, *Done* or Return, a press elsewhere in the app, when the text
box is gone, and with everything that brings CatosTV to the front: Home, Quick settings,
the volume. And as soon as somebody types on a real keyboard.

**How it types.** As the keys of a keyboard (`zwp_virtual_keyboard_v1`), with the US key map
and the numbers real keys have. That reaches everything: Wayland programs, X11 programs,
and Android, which looks at nothing but the numbers. While it is open, the arrows, OK and
Back of every remote, controller and keyboard work on it: the input method may hold all
other keyboards, and passes on what it has no use for. In Android controllers are held as
well, because they have their own way in.

It lies at the bottom, or at the top when the text box is below. The hand presses its keys,
up to four hands at once.

**Android's own keyboard** ignores a finger, so it couldn't be used with the hand. While the
helper runs, it is off, and CatosTV's opens in its place. Android switches it on again
whenever an app is ended and no keyboard is left; the helper looks at each press. When the
helper ends, Android's keyboard is what it was.

What the trials showed:

* The program that holds the keyboards still sees the keys it pressed itself on a *second*
  connection, so both are on one.
* labwc's own key combinations come before all of this. That is good: Home always works.
* A key that was pressed before it takes hold is let go of afterwards, and that has to be
  passed on. One that is pressed meanwhile and let go of later gives the program a release
  without a press. So it holds on until nothing has been pressed for 0.3 s.
* In Firefox a press next to a text box says "text box" and "no text box" in the same
  moment, and going from one box to the next says both, too. So it waits 60 ms before it
  opens and 250 ms before it goes.
* Return in a form sends it and says nothing about the text box.

What is typed is not kept and not logged, by nobody in this chain. The helper in Android
doesn't read what is in a text box, only where it is.

## 9. Connecting, settings, diagnostics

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

A hand moves all the time, so the compositor can't tell whether somebody does something
while one is there. For the shell, which has to know whether a window was closed by hand
or went by itself, the service writes down when a button went down last: the time in
`catostv-wii-pressed` in the same directory, and nothing else.

**Diagnostics.** `catostv-diag wiimote` prints the driver, Bluetooth, the remotes'
parts and the service's view of them, without addresses. The *Help* page in Settings
shows the same in plain words and says what is missing. The service's log says when a
remote comes and goes and what didn't work.

## 10. Permissions and privacy

* The service is `catostv-inputd`, which already ran as the TV account with the group
  `input`. It reads `/dev/input`, writes `/dev/uinput` and the remote's rumble, all of
  which that group already could. `catostv-overlay` is an ordinary program of the TV
  account.
* **Two things need root.** One is starting the helper in Android's container
  (`catostv-android-hand@.service`). The unit does only that. It takes no arguments, and
  the helper itself runs as Android's `shell`, not as root. Its socket can be opened by
  the TV account alone. What goes through it are places on the screen and what can be done
  there, never text.
* The other is giving a remote to a game: another of the kernel's drivers takes it over
  (`catostv-wii-lend@.service`, [13](#13-a-game-has-the-remotes-themselves)). The unit
  takes no arguments, knows Nintendo's two kinds of remote by their numbers and touches
  nothing else, and its socket, too, is for the TV account alone.
* `70-catostv-wiimote.rules` opens the raw side of Wii Remotes (`/dev/hidraw…`) to the
  group `input`, and of no other device: a keyboard's passwords go through the same door.
* The four player lights belong to root. `70-catostv-wiimote.rules` gives the group
  `input` their brightness and nothing else.
* Opening a service's page in Google Play is a root unit (`catostv-android-store@`),
  like the ones that open and close Android apps. polkit allows exactly "start", for
  the TV account, with a checked package name.
* Nothing leaves the TV: no account, no server, no telemetry.
* Logs name the kind of remote, never its Bluetooth address, and never which buttons
  were pressed or what was typed on the on-screen keyboard.

## 11. Streaming services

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

## 12. Packaging, updates and where pictures come from

* Everything ships in `target-root/`, which the installer, updates and
  `scripts/deploy.sh` copy. No package was added: the kernel driver, BlueZ and
  python-gobject are on every CatosTV already.
* The cursor theme's other names (`pointer`, `text`, …) are links. `wii-cursors` makes
  them in `post-install`, because neither the repository nor an update package
  carries links.
* The pointer that can't be seen is a second theme, `CatosTV-Unseen`: clear pixels under
  the same names.
* The helper in Android is one small `.jar`, built from `android/hand` with Android's own
  tools (`scripts/build-android-hand.sh`) and no library.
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

## 13. A game has the remotes themselves

Dolphin can use real Wii Remotes, but it wants to talk to them itself: to ask for what
they say raw, point with their camera, play their speaker. That only works while the
kernel's Wii driver is not in between, and that driver is what moves the hand. So CatosTV
lends the remotes: to the game while it plays, back to the hand for the menus. Nobody has
to pair anything again.

**How.** A remote that is connected by Bluetooth has one of two drivers in the kernel.
`wiimote` makes buttons, camera and motion of it for everybody. `hid-generic` passes on what it
says, byte for byte (`/dev/hidraw…`). `wii-lend` moves a remote from one to the other. The
Bluetooth connection is below both and stays. `hid-generic` refuses a device that has a
driver of its own unless the kernel is told not to mind, which the helper does for the
moment of the change only. It moves the remotes back when the service closes the
connection to it, for whatever reason, so a crash can't leave them without a driver.

**When.** CatosTV's build of Dolphin ([dolphin](../dolphin)) writes down which game runs
(`catostv-game`). `catostv-inputd` lends while that game's window is in front or under Quick
settings, and says in which order the players come (`catostv-wii-lent`). It takes them back
when that has been over for 0.4 seconds, because windows come and go in several steps.
Dolphin takes those remotes and no others. In Dolphin's own menus the hand works as in any app.

**The way out.** The service goes on listening at the lent remote, which the raw side allows
to more than one program. It only looks at Home. Held for 1.5 seconds it opens Quick
settings over the game, which waits meanwhile, and there the remote's buttons and its hand are read from
the same raw reports (`wiimote/raw.rs`), without asking the remote for anything: the game has
set it up and must find it unchanged. **End game** ends the game and leads back to
Dolphin's list. A short press on Home is the game's.

**GameCube games** know no Wii Remote. While one is in front, each remote is a game
controller (profile *Game controller*), and Dolphin is set up for that one.

**Through a USB adapter** such as the DolphinBar, a remote never has the Wii driver. Dolphin
finds it by itself, but it can't be used in CatosTV's menus.
