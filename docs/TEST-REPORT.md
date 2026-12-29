# Test report

What was tried on this edition, on what, and what wasn't. 2026-12-29, commit
`c00ca57`. The base is CatosTV 1.0.3.21, commit `8d187c3`.

**No real Wii Remote, sensor bar, TV or streaming account was used.** The whole
system ran, from building the ISO to clicking in Firefox with the hand, but on a
virtual TV and with an emulated remote. Whatever depends on a radio, on infrared
light, on a graphics card or on a streaming service is still open.
[Trying it on a real TV](#8-trying-it-on-a-real-tv) says how to close that gap.

| | Result |
| --- | --- |
| Automatic checks | 954 tests pass, no warnings |
| ISO, installation, upgrade, update, going back | Work on the virtual TV |
| Wii Remote: connecting, pointing, buttons, settings | Work on the virtual TV |
| Real remotes, adapters, sensor bars, graphics cards, 4K screens | **Not tested** |
| Android with a Wii Remote | **Not tested.** A stand-in for its window got the right keys |
| Streaming services | **Not tested**, so none is verified |

1. [What it ran on](#1-what-it-ran-on)
2. [Automatic checks](#2-automatic-checks)
3. [Installing and updating](#3-installing-and-updating)
4. [The Wii Remote on the virtual TV](#4-the-wii-remote-on-the-virtual-tv)
5. [Hardware](#5-hardware)
6. [Streaming services](#6-streaming-services)
7. [The plan's checklist](#7-the-plans-checklist)
8. [Trying it on a real TV](#8-trying-it-on-a-real-tv)

## 1. What it ran on

**The virtual TV** is a PC in QEMU: UEFI, 4 cores, 4 GB of memory, a screen of
1280 × 720. The computer it ran on has no virtualization, so every instruction was
emulated and the TV was many times slower than a real one. On it was CatosTV as its
own installer installs it: Linux 7.3.11, BlueZ 5.88, labwc 0.20.3, Firefox 162.0.2,
mpv 0.42.0.

**The emulated remote** is a program on that TV. It plays a Bluetooth adapter with a
Wii Remote in range, and the kernel, its `hid-wiimote` driver and BlueZ deal with it
as with a real one: the search, the PIN, the link key, the remote's memory and
reports with buttons, infrared dots, movement, battery, Nunchuk and Classic
Controller. It plays both kinds, `RVL-CNT-01` and `RVL-CNT-01-TR` with MotionPlus
built in. How a remote behaves was taken from [WiiBrew](https://wiibrew.org/wiki/Wiimote),
Dolphin and the driver's source. What those get wrong, the emulated remote gets
wrong too.

**Simulated rooms** are part of the automatic tests: a TV, a sensor bar and somebody
in a seat whose hand trembles. What the remote's camera would see goes through the
same code as on a TV.

## 2. Automatic checks

| Check | CatosTV 1.0.3.21 | This edition |
| --- | --- | --- |
| `cargo fmt --all -- --check` | clean | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | clean |
| `cargo test --workspace` | 654 passed, 0 failed | 954 passed, 0 failed |
| `cargo build --release --workspace --bins` on Arch Linux, Rust 1.101.0 | success | success |

These are the results with Rust 1.101.0, the version GitHub's check of every push uses.
That check passes on GitHub, too. Clippy reports nothing in CatosTV itself; the bundled
`smithay-client-toolkit` has 5 warnings of its own, the same as before.

Every commit since the base was also built and tested on its own. Two don't pass alone,
and the next one puts each right: `a934e63` reads a device rule that came one commit
later, and in `2413f80` one test fails. On GitHub the pushes from `045c284` to `dc37f3c`
are marked as failed. Its clippy comes from Rust 1.101.0 and stops at two places that
the one of 1.100.1, which checked these commits before, accepts. `1234f4b` puts them
right without changing what the program does.

To see whether the tests notice a fault, 214 were put in on purpose, one at a time: in
the pointer, the buttons and profiles, connecting, the settings pages, the installer, the
list of services and the check of the edition. 212 were caught, 24 of them only after a
test had been made stricter. One of these 24 showed a gap in the program itself, which is
closed. The other two were in lines that made no difference, which are gone.

Some faults only show when things happen in an order nobody thinks of, so chance had its
turn as well:

| What happened at random | Length | Found |
| --- | --- | --- |
| Two remotes: buttons, pointing, apps, profiles, the bar going off, switching remotes on and off | More than 60,000 evenings | Three faults, all fixed, and nothing since. One left an arrow pressed. |
| The settings pages of the Wii Remote: keys, clicks, the remote's buttons, remotes that come and go | 750,000 steps, and 58,500 more drawn in English and Chinese | Nothing |
| All of CatosTV, with devices, apps and networks that come and go | 1.4 million steps, and 120,000 more drawn | No crash |
| Damaged settings, status and release files | 150,000 files | No crash. What can be read is kept. |

Short versions of the first two are part of the tests.

Two automated code reviews went through the whole difference, a third one through the
last part of it. What they found is fixed and has a test, except for three rare cases:

- Pressing 1 and 2 on a remote that is already paired, while the TV looks for a new one,
  makes the TV forget it. SYNC connects it again.
- Going back to the original while a Wii Remote is connected leaves the hand in its apps.
  The [release notes](RELEASE-NOTES.md#coming-from-catostv) say how to avoid that.
- A Bluetooth Low Energy remote that calls itself a game controller could reach Android
  apps twice. None is known that does.

## 3. Installing and updating

Everything here ran with the project's own scripts and CatosTV's own installer. The
packages came from the Arch Linux archive of 2026-12-28. Releases were signed with a key
made for the test, which is in no commit.

| What | Result |
| --- | --- |
| Build the ISO | 28 minutes on 4 cores, 1,989,648,384 bytes, SHA-256 `f61e5275a0c5310480e5afc84adadb16418533dbc411948497c7540c78114ee8`. Its files are those of commit `c00ca57`, among them the pairing helper, the device rule, the hand and its licence; its programs were built from that commit. Later commits only add a test and texts. |
| Start from the ISO and install | The ISO starts and its installer goes through the steps up to the packages. The rest is being tested. Outside the virtual TV the installer has gone through all 12 steps in 198 s, onto a disk image. |
| Turn the original into this edition | `deploy.sh --session` took 31 s. Colours, clock, screensaver, keyboard layout and all 613 packages stayed. The Wii Remote that had been paired with the original showed the hand at once. |
| Update in Settings → Updates | 1.0.3.21 → 1.0.3.22 with 299 new packages (1,106.54 MiB), among them Linux 7.2.9 → 7.3.11 and BlueZ 5.87 → 5.88. The settings and pairing of the remote stayed. |
| A second update, by pointing only | 1.0.3.22 → 1.0.3.23 took 36 s. An added website stayed, with its Firefox profile. |
| Releases that must be refused | One for another edition, one with a wrong signature and a damaged one were refused. Nothing had changed. |
| Back to the original | Its own `deploy.sh` took 31 s, then a restart. Settings, apps and pairing stayed, and it ignored the rest. |
| And forward again | The remote's settings were still there and in use. |
| Restart, cold start | The remote was connected before the home screen was up. |
| Sleep | One press of a button connects the remote again. The virtual TV loses its picture in standby, so this says nothing about waking the screen. |

## 4. The Wii Remote on the virtual TV

The tests ran while the work was going on, each with the build of that moment.

### Connecting

| What | Result |
| --- | --- |
| SYNC while the page is searching | Found after 0.1 s, connected after about 1 s; 2.7 s at the worst moment of a search |
| A remote that is paired, but has forgotten the TV | 2.4 s |
| The newer kind, `RVL-CNT-01-TR` | Connects, points and clicks |
| Another device answers first | It is left alone, and the remote is found |
| 1 and 2 instead of SYNC, or closing the dialog while it is pairing | Nothing stays behind in the list of devices |
| *Find*, *Disconnect*, a press to come back, *Forget* | Work |
| Two adapters, the remote only in reach of the second | Found, disconnected and forgotten there |

### Pointing

| What | Result |
| --- | --- |
| Exactness after calibrating, at nine places | At most 0.3 % of the width and 2.2 % of the height off |
| Exactness in simulated rooms | On average 1.6 % of the screen's height off, at worst 4.0 % from a usual seat and 5.8 % from up to 35° to the side |
| 720p, 1080p and 4K | The same places, and the hand has the right size, in apps too |
| Only by pointing | Settings with its sliders, Store, a service's page, adding a website, Files, installing an update |
| The bar goes off | The page says *No IR signal detected*. The buttons go on working. |
| Processor time of the service, outside the emulator | About 1 % of one core while pointing, nothing measurable at rest |

### Buttons and apps

| What | Result |
| --- | --- |
| Another job for a button | The picture lights the button that is pressed, a warning names what it did before, and it does the new job in the app |
| Profiles | Choosing, *Next button profile* in CatosTV and in an app, one app with a profile of its own |
| *Hands off* | The app gets nothing from CatosTV. Holding Home leads back. |
| *Game controller*, held sideways | Moonlight sees an Xbox 360 controller, and up is up |
| Nunchuk and Classic Controller | Buttons and sticks arrive |
| Files, CatTube, Firefox, mpv | Pointing, clicking, D-pad, Back and Home |
| *Mouse* without a bar | The D-pad moves the pointer, A clicks, B switches it off. When the bar comes back, so does the hand. |

### When something goes wrong

| What | Result |
| --- | --- |
| The remote falls silent while an arrow is held | The arrow is let go of after 1.6 s (20 s before this was fixed) |
| An arrow held for 15.7 s on a remote that is all right | It stays held |
| The service is killed while an arrow is held | Let go of after 0.14 s. The service starts again by itself, and the remote works on. |
| The desktop session is killed | It starts again, and the hand appears over apps as before |
| Out of reach, or the adapter is restarted | Everything held is let go of, the page says so, a press connects again |
| Weak batteries | The page shows how much is left |
| The screen is off because nobody used the TV | One press brings the picture back |
| `catostv-diag wiimote` | Names adapter, driver, service and remote, without an address |

### Next to the others

| What | Result |
| --- | --- |
| Two Wii Remotes | A light and a hand of its own for each. The one whose button was pressed last points. |
| Keyboard, mouse, Xbox 360 controller, ordinary Bluetooth remote | As before |
| The TV's own remote (HDMI-CEC) | As before |
| Phone remote | PIN, keys, text and touchpad as before; a wrong PIN is refused |
| Android | A stand-in took the place of Android's window. D-pad, A, B, 1, 2, + and − arrived there as the keys Android expects, Home led back. *Pointer and mouse* moved and clicked a pointer. Android itself was not running. |

## 5. Hardware

None of this was tried on a real device. The middle column says what stood in for it.

| What the plan asks for | Tried on the virtual TV | Still open |
| --- | --- | --- |
| Wii Remote and Wii Remote Plus | Both kinds, emulated | Every real one, and copies |
| Bluetooth adapters | An emulated one, also two at once | Every real one, its range and its delays |
| Sensor bar above and below, all edges, several resolutions | Both places in simulated rooms, 720p, 1080p and 4K | Real bars, sunlight, candles, mirrors |
| Intel, AMD, NVIDIA | A virtual graphics card | Every real one, NVIDIA's own driver |
| 1080p and 4K screens | Place and size of the hand | A real 4K screen. It would say nothing about 4K from a streaming service. |
| Sleep | Connecting again | Whether the picture comes back |
| Cold start | Works | With a real adapter |
| Connecting again | After out of reach, a restarted adapter, a restarted service | In a real room |
| Low battery | The page's display, with an emulated level | What real batteries report |
| Infrared covered | The message; the buttons go on working | Real light |
| Several remotes | Two | Three and four, and all on one real adapter |
| Mouse, keyboard, controller, Bluetooth remote, HDMI-CEC, phone | All of them, emulated | Real ones |

## 6. Streaming services

Nobody signed in to a service or played anything, because there was no account to do
it with. So there is no test record, and the catalog claims nothing: every way is
*Untested*, or *Blocked by provider/device requirements*. Blocked is what the service's
own rules leave out, and on Android also Disney+ and Prime Video, which refuse to play
there according to CatosTV's [Android guide](../ANDROID.md). The services' pages were read
on 2026-12-29; [the list](STREAMING-SERVICES.md#the-services) has the reasons and the
sources.

| Service | Android TV app | Website | CatosTV app |
| --- | --- | --- | --- |
| YouTube | Untested | – | Untested |
| Netflix | Blocked | Untested | – |
| Crunchyroll | Untested | Untested | – |
| Hulu | Untested | Blocked | – |
| Disney+ | Blocked | Blocked | – |
| Prime Video | Blocked | Untested, standard definition only | – |
| Twitch | Untested | Untested | – |

What the plan wants to know about each (region, plan, app and browser version, sign-in,
playback and how long, codec, resolution, HDR, dropped frames, sound, subtitles,
seeking, leaving, the Wii Remote, error messages) are the lines of a test record.
`catostv-diag service-test` starts one and fills in what the TV knows about itself;
[Testing a service](STREAMING-SERVICES.md#testing-a-service) has the steps.

What could be tried without a service is adding one. On the virtual TV, Netflix's name
pointed to the TV itself, which answered with a page of its own, so nothing reached
Netflix. CatosTV asked whether to allow protected video, with *Cancel* chosen at first.
The website then was on Home and opened in Firefox, with a profile of its own and with
the hand. Home led back, and the website was still there after an update.

## 7. The plan's checklist

**Met** needs no TV to be sure of. **Virtual TV** works there and has to be tried on a
real one. **Open** was not tried at all.

| | From the plan, shortened | | Why |
| --- | --- | --- | --- |
| 1 | Fork, base commit and baseline are known | Met | `8d187c3` builds, and its 654 tests pass |
| 2 | Connect, disconnect, forget and reconnect in Settings | Virtual TV | [Connecting](#connecting) |
| 3 | The buttons work in CatosTV and in all kinds of apps | Virtual TV | In CatosTV and Linux apps; Android is point 9 |
| 4 | Pointing with a sensor bar; its settings stay | Virtual TV | [Pointing](#pointing); they stay after a restart and an update |
| 5 | The hand is the Wii's, not CatosTV's | Met | Drawn new after pictures of it |
| 6 | The same hand in CatosTV and in apps, with source and licence | Virtual TV | [Source](../assets/wii-hand/SOURCE), [licence](../assets/wii-hand/LICENSE). Android draws an arrow of its own. |
| 7 | Remapping and profiles never lose the way Home | Virtual TV | Without a button for it, holding Home leads there |
| 8 | Nothing is doubled, stuck or lost | Virtual TV | [When something goes wrong](#when-something-goes-wrong) |
| 9 | Android apps get the same controls | Open | Only with a stand-in for Android |
| 10 | The other inputs still work | Virtual TV | [Next to the others](#next-to-the-others) |
| 11 | Every service has an honest status and a test record | Status met, records open | No accounts to test with |
| 12 | *Verified* only after the full test | Met | Nothing is verified, and the list doesn't take it without a complete record |
| 13 | No copy protection or certification is bypassed | Met | A way that would need it is marked *Blocked* |
| 14 | Documents, texts and packaging match the program | Met | Tests compare the list of services and both languages; the rest was read against the program |
| 15 | No passwords, keys or unlicensed parts | Met | No package was added; the whole difference was searched |

By the plan's own measure this edition is ready to be tried on a real TV, not ready to be
released.

## 8. Trying it on a real TV

About half an hour with a PC with this edition, a Bluetooth adapter, a Wii Remote and
a sensor bar that has power. Keep a keyboard at hand: every step works with it too.

1. **Connect.** Settings → Bluetooth → Wii Remote → *Connect a Wii Remote*, then
   SYNC. It should say *Connected* within about five seconds and light the first
   light.
2. **Calibrate**, then point at the middle and the four corners. The hand should be
   where the remote points, about as exact as the hand is big.
3. **The same with the bar on the other side** of the screen, and from the seat
   furthest to the side.
4. **Hold still, sweep, click.** Does the hand tremble, lag or slip off when you
   press A? *Smoothing* and *Jitter filter* are for that; which numbers felt right?
5. **D-pad only**: from Home into Settings and back. Then every other button, and
   Home from inside an app.
6. **Cover the front of the remote.** The page must say *No IR signal detected*, and
   the buttons must go on working.
7. **Take out a battery while you hold an arrow.** The selection must stop.
8. **Nunchuk or Classic Controller**: plug it in and out while connected.
9. **An app**: a website or Files with *Mouse* on, a film, a game with the profile
   *Game controller*, an Android app.
10. **Let it rest** for 15 minutes; it should switch itself off. Press a button.
11. **Sleep** and wake the TV, then restart it. One button press should be enough
    each time.
12. **The others**: keyboard, controller, phone remote, the TV's own remote, a second
    Wii Remote.
13. **Another resolution**: Settings → Display, with 4K if the screen has it.

Then write down:

- the number at the remote's lower end, next to the socket (`RVL-003` is a Wii Remote,
  `RVL-036` a Wii Remote Plus;
  [Nintendo](https://en-americas-support.nintendo.com/app/answers/detail/a_id/2912/~/general-wii-remote-tips)),
  and whether it is an original,
- the sensor bar, its place and your distance,
- the Bluetooth adapter (`lsusb`), the graphics card, the screen's size and resolution,
- what `catostv-diag wiimote` prints over [Debug SSH](../MANUAL.md#debug-ssh). The
  remote's address isn't in it.
