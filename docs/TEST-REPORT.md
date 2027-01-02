# Test report

What was tried on this edition, on what, and what wasn't. The base is CatosTV
1.0.3.21, commit `8d187c3`. Sections 1 to 6 are about the first build, 2026-12-30,
commit `63598ca`.

**No real Wii Remote, sensor bar, TV or streaming account was used for them.** The
whole system ran, from building the ISO to clicking in Firefox with the hand, but on a
virtual TV and with an emulated remote. Whatever depends on a radio, on infrared
light, on a graphics card or on a streaming service was open.

**Then the first build ran on a real TV**, with real remotes.
[After the first real TV](#9-after-the-first-real-tv) says what came of that, and what
was tried of everything that has changed since.
[Trying it on a real TV](#8-trying-it-on-a-real-tv) has the steps for the next time.

| | Result |
| --- | --- |
| Automatic checks | 1,037 tests pass, no warnings |
| ISO, installation, upgrade, update, going back | Work on the virtual TV |
| Wii Remote: connecting, pointing, buttons, settings | Work on the virtual TV |
| The first build on a real TV, with real remotes, on one laptop with Intel graphics | Installs, starts, connects, points. [A list of faults](plans/2027-01-01-after-the-first-real-tv.md) |
| What has changed since then | On the virtual TV only |
| Other adapters, sensor bars, graphics cards, 4K screens | **Not tested** |
| Android with a Wii Remote | Works on the virtual TV, with Android TV 16 |
| Streaming services | **Not tested**, so none is verified |

1. [What it ran on](#1-what-it-ran-on)
2. [Automatic checks](#2-automatic-checks)
3. [Installing and updating](#3-installing-and-updating)
4. [The Wii Remote on the virtual TV](#4-the-wii-remote-on-the-virtual-tv)
5. [Hardware](#5-hardware)
6. [Streaming services](#6-streaming-services)
7. [The plan's checklist](#7-the-plans-checklist)
8. [Trying it on a real TV](#8-trying-it-on-a-real-tv)
9. [After the first real TV](#9-after-the-first-real-tv)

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
| `cargo test --workspace` | 654 passed, 0 failed | 1,037 passed, 0 failed |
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

To see whether the tests notice a fault, 505 were put in on purpose, one at a time: in
the pointer, the buttons and profiles, connecting, the settings pages, the dark screen,
the installer, the list of services and the check of the edition. 499 were caught, 79 of
them only after a test had been made stricter. Two of these 79 showed a gap in the
program itself, which is closed. The other six were in lines that made no difference,
which are gone.

Some faults only show when things happen in an order nobody thinks of, so chance had its
turn as well:

| What happened at random | Length | Found |
| --- | --- | --- |
| Two remotes: buttons, pointing, apps, profiles, the bar going off, switching remotes on and off | 400,000 evenings with the service as it is now, 2 million before that | Three faults on the way there, all fixed. One left an arrow pressed. Nothing since. |
| One remote: whatever can reach the service, in any order | 12 million steps with the service as it is now, 61 million before that | Nothing |
| A remote on the table, or two. People walk past the bar and cover it in part, it goes off and on, lamps come and go. Then somebody takes a remote up. | 900,000 evenings with one remote, 540,000 with two | Fourteen evenings with one remote in which the hand came uncalled and left after six seconds. Each time a lamp was next to the bar, and one end of the bar at the very edge of the camera's picture. |
| The settings pages of the Wii Remote: keys, clicks, the remote's buttons, remotes that come and go | 750,000 steps, and 58,500 more drawn in English and Chinese | Nothing |
| All of CatosTV, with devices, apps and networks that come and go | 1.4 million steps, and 120,000 more drawn | No crash |
| Damaged settings, status and release files | 150,000 files | No crash. What can be read is kept. |

Short versions of the first four are part of the tests.

Two automated code reviews went through the whole difference, four more through what came
after them. What changed after the last one was tested and read through once more, but had
no review of its own. What the reviews found is fixed and has a test, except for three rare
cases:

- Pressing 1 and 2 on a remote that is already paired, while the TV looks for a new one,
  makes the TV forget it. SYNC connects it again.
- Going back to the original while a Wii Remote is connected leaves the hand in its apps.
  The [release notes](RELEASE-NOTES.md#coming-from-catostv) say how to avoid that.
- A Bluetooth Low Energy remote that calls itself a game controller could reach Android
  apps twice. None is known that does.

## 3. Installing and updating

Everything here ran with the project's own scripts and CatosTV's own installer. The
packages came from the Arch Linux archive of 2026-12-28, for the last installation from
that of 2026-12-29. Releases were signed with a key made for the test, which is in no
commit.

| What | Result |
| --- | --- |
| Build the ISO | 18 to 22 minutes on 4 cores, 1,989,693,440 bytes, SHA-256 `0ce3b02980ca24a08e93571781d09918f942168d5425f6c39573c8fdd62e8e28`. Its files are those of commit `63598ca`, among them the pairing helper, the device rule, the hand and its licence; its programs were built from that commit. Later commits don't touch the programs. Its 581 packages are Arch Linux's own, and nothing of the machine that built it is in it: no key, certificate, name or address. |
| Let GitHub build it | With commit `6cb7f96` the build took 24 minutes. The ISO it left for download holds the same installed system as the one above, file for file. Its packages are the same as well, except that the firmware is one packaging older. It started from a USB stick on the virtual TV without a failed service, as far as the choice of the disk. The release `v1.0.3.21-wii.1` got its ISO the same way, 21 minutes after it was published. Downloaded from there, it passed the same checks. |
| Start from the ISO and install | All 12 steps went through in 23 minutes, on a network that blocks time servers. The TV then started from its own disk with no failed service, and a Wii Remote connected at the first try. This was the ISO of `8848d69`. Since then only what a click does on the volume and on the accent colours has changed, which was tried on that TV with the new interface. The ISO of `63598ca` was started from a DVD as far as the installer's first page, and from a USB stick as far as the choice of the disk. There the installer recognises its own stick and doesn't offer it. Outside the virtual TV the 12 steps took 198 s, onto a disk image. |
| Install while no package server can be reached | After three tries the installer says that the download failed and that the disk was partly written. *Try again* leads back to the choice of the disk. With the servers back, the second try went through. |
| Turn the original into this edition | `deploy.sh --session` took 31 s. Colours, clock, screensaver, keyboard layout and all 613 packages stayed. The Wii Remote that had been paired with the original showed the hand at once. |
| Update in Settings → Updates | 1.0.3.21 → 1.0.3.22 with 299 new packages (1,106.54 MiB), among them Linux 7.2.9 → 7.3.11 and BlueZ 5.87 → 5.88. The settings and pairing of the remote stayed. |
| A second update, by pointing only | 1.0.3.22 → 1.0.3.23 took 36 s. An added website stayed, with its Firefox profile. |
| Releases that must be refused | One for another edition, one with a wrong signature and a damaged one were refused. Nothing had changed. |
| Back to the original | Its own `deploy.sh` took 31 s, then a restart. Settings, apps and pairing stayed, and it ignored the rest. |
| And forward again | The remote's settings were still there and in use. |
| Restart, cold start | The remote was connected before the home screen was up. |
| Sleep | One press of a button connects the remote again. The virtual TV loses its picture in standby, so this says nothing about waking the screen. |

## 4. The Wii Remote on the virtual TV

The tests ran while the work was going on, each with the build of that moment. At the end
the main path was gone through once more on the freshly installed TV: connecting,
pointing, settings, calibrating, apps, profiles, weak batteries, a silent remote,
restarting, disconnecting, forgetting and connecting again.

### Connecting

| What | Result |
| --- | --- |
| SYNC while the page is searching | Found after 0.1 s, connected after about 1 s; 2.7 s at the worst moment of a search |
| A remote that is paired, but has forgotten the TV | 2.4 s |
| The newer kind, `RVL-CNT-01-TR` | Connects, points and clicks |
| Another device answers first | It is left alone, and the remote is found |
| 1 and 2 instead of SYNC, or closing the dialog while it is pairing | Nothing stays behind in the list of devices |
| Through *Pair a new device*, the page for all devices | It hands over to the Wii Remote's own page |
| *Find*, *Disconnect*, a press to come back, *Forget* | Work |
| After a restart of the TV | One press connects the remote. The calibration and the buttons are as before. |
| Two adapters, the remote only in reach of the second | Found, disconnected and forgotten there |

### Pointing

| What | Result |
| --- | --- |
| Exactness after calibrating, at nine places | At most 0.7 % of the width and 1.8 % of the height off |
| Exactness in simulated rooms | From a usual seat 1.0 % of the screen's height off on average and 5.2 % at worst, from up to 35° to the side 2.6 % and 6.2 %. Whoever aims about 2 cm beside the targets while calibrating gets 4.5 % on average. |
| A remote that lies still | The hand came to rest after 3 to 6 s, although the lights went on flickering by a pixel. It then left CatosTV's pages, and the remote counts as not used. |
| Somebody walks past the bar meanwhile | Fourteen ways of it, 0.1 to 4 m broad and 0.5 to 3 m/s fast, in front of one remote and of two, and one end of the bar covered for 20 s: nothing reached the film. The first movement of the remote brought the hand back. (With an earlier version the pointer jumped onto the film every time.) |
| A lamp beside the bar, or in its place | Nothing moves while the remote lies there. Only a remote that hasn't seen the bar yet shows the hand once. |
| 720p, 1080p and 4K | The same places, and the hand has the right size, in apps too |
| Only by pointing | Settings with its sliders and colours, the volume in Quick settings, Store, a service's page, adding a website, Files, installing an update |
| The bar goes off | The page says *No IR signal detected*. The buttons go on working. |
| Processor time of the service, outside the emulator | About 1 % of one core while pointing, nothing measurable at rest |

### Buttons and apps

| What | Result |
| --- | --- |
| Another job for a button | The picture lights the button that is pressed, a warning names what it did before, and it does the new job in the app |
| Profiles | Choosing, *Next button profile* in CatosTV and in an app, one app with a profile of its own. After the remote was away, the usual one is back. |
| *Hands off* | The app gets nothing from CatosTV. Holding Home leads back. |
| *Game controller*, held sideways | Moonlight sees an Xbox 360 controller, and up is up |
| Nunchuk and Classic Controller | Buttons and sticks arrive. The page knows within 0.6 s that a Nunchuk was plugged in or pulled out. |
| *Scroll up* and *Scroll down* on a button | One press is one step of the wheel in Firefox |
| *Hand pointer on / off* on a button | The hand goes and comes back |
| A website that ignores clicks made before its menu opened, as those made with Vue 2 do | The hand can use its menus. It couldn't at first, because its clicks carried a time of their own. |
| Files, CatTube, Firefox, mpv | Pointing, clicking, D-pad, Back and Home |
| A film from Files | Home leads to CatosTV and pauses it, *Return to video* goes on. Quick settings and the volume show on top of it. (In the original, Home does nothing there.) |
| *Sleep*, chosen with the hand | The screensaver stays until the remote has been put down for ten seconds and moves again, or a button is pressed. It also stays when the remote switches itself off. |
| *Mouse* and the volume | The note about the pointer comes when the pointer is switched on, and not again after every change of the volume |
| *Mouse* without a bar, or with a lamp in its place | The D-pad moves the pointer, A clicks, B switches it off, and a note says how to get it back. When the bar comes back, so does the hand. |
| An app opened with an ordinary mouse after the Wii Remote has been switched off | The mouse's pointer stays where it clicked |

### When something goes wrong

| What | Result |
| --- | --- |
| The remote falls silent while an arrow is held or its stick scrolls | It is let go of after 1.0 to 1.6 s, each of thirteen times (up to 20 s before this was fixed) |
| An arrow held for 15.7 s on a remote that is all right | It stays held |
| The service is killed while an arrow is held | Let go of after 0.1 to 0.3 s. The service starts again by itself, and the remote works on. |
| The desktop session is killed | It starts again, and the hand appears over apps as before |
| Out of reach, or the adapter is restarted | Everything held is let go of, the page says so, a press connects again |
| Weak batteries | The page shows how much is left, and a note says when they are almost empty |
| The remote is switched off while an app shows the hand | No pointer stays behind, nor in an app that is opened later with the keyboard. A film goes on without its buttons on the picture. |
| The screen is off because nobody used the TV | It stays off. Every button, pointing, a remote that connects, a controller, the mouse and any key bring the picture back. The press opens nothing, not even if it is held until the picture is there. Nor does a second one right after it. (In the original a controller can't wake it.) |
| OK, A or a click in the two seconds in which the picture is black and the screen still on | The same |
| The same while a film plays on behind Home, from Files or cast from a phone | The same. (In the original neither the mouse nor a key can wake it then.) |
| Quick settings or the volume, pressed while the screen is off | They show over Home. (In the original Quick settings came up over an empty screen, with a button to close an "App".) |
| A film that a phone sends while the screen is off (DLNA) | The TV comes on, and the film fills it. (In the original it played on unseen behind Home.) |
| A film or a song that ends behind Home while the screen is off | The screen stays off. The next one from the phone lights it, as in the original. |
| `catostv-diag wiimote` | Names adapter, driver, service and remote, without an address |

### Next to the others

| What | Result |
| --- | --- |
| Two Wii Remotes | A light and a hand of its own for each. The hand comes to the one that is taken up, and nobody has to press anything for it. A slow drift takes it from nobody. While one points, the volume buttons of the other leave it there, and A brings it over. The D-pad works on both. |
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
| Holding still | Lights that flicker by a pixel, or come and go: 1,512 rhythms in simulated rooms | How much they flicker for a real camera. No source says. |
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
| 6 | The same hand in CatosTV and in apps, with source and licence | Virtual TV | [Source](../assets/wii-hand/SOURCE), [licence](../assets/wii-hand/LICENSE). Since [the first real TV](#9-after-the-first-real-tv) in Android, too. |
| 7 | Remapping and profiles never lose the way Home | Virtual TV | Without a button for it, holding Home leads there |
| 8 | Nothing is doubled, stuck or lost | Virtual TV | [When something goes wrong](#when-something-goes-wrong) |
| 9 | Android apps get the same controls | Virtual TV | With Android TV 16, since [the first real TV](#9-after-the-first-real-tv) |
| 10 | The other inputs still work | Virtual TV | [Next to the others](#next-to-the-others) |
| 11 | Every service has an honest status and a test record | Status met, records open | No accounts to test with |
| 12 | *Verified* only after the full test | Met | Nothing is verified, and the list doesn't take it without a complete record |
| 13 | No copy protection or certification is bypassed | Met | A way that would need it is marked *Blocked* |
| 14 | Documents, texts and packaging match the program | Met | Tests compare the list of services and both languages; the rest was read against the program |
| 15 | No passwords, keys or unlicensed parts | Met | No package was added; the whole difference was searched |

By the plan's own measure this edition is ready to be tried on a real TV, not ready to be
released.

## 8. Trying it on a real TV

About an hour and a half with a PC with this edition, a Bluetooth adapter, a Wii Remote, better
two, and a sensor bar that has power. Keep a keyboard at hand: every step works with it
too.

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
9. **Home by hand.** While you only point, the rows stay where they are. Hold A and
   move: the row comes along, as far as the hand goes. Hold A still on an app, choose
   *Move* and point somewhere else: the app goes there, and A puts it down.
10. **The hand in apps**: a website, CatTube, a film, an Android app. It should be as
    big as on Home and do the same: A presses, holding A and moving scrolls. Does it
    lag? Is an arrow anywhere?
11. **An Android app that asks "Who's watching?"** Point at a profile. A frame should
    appear around it, and A should open it. Then hold A and move along a row. If
    nothing happens, note the app's name.
12. **Sign in on a website** (Crunchyroll, for example). Press the box for the name: the
    keyboard should open. Type by hand, *next*, the password, *enter*. Then the same in
    an Android app, and once with the D-pad only.
13. **Two remotes or more at once**, on Home, on a website, on the keyboard. Then move a
    mouse: its arrow should come, and go again with the next movement of a remote.
14. **A game** with the profile *Game controller*.
15. **Minecraft from Modrinth.** In the game open Quick settings and go back: the game
    should be there, not Modrinth. Go Home, then to Recents: both should have a card.
    Close the game there: Modrinth should stay.
16. **Steam's very first start**, if it can be had again (remove Steam in the Store, then
    install it anew). Open it and leave it alone. Its picture should stay and say what it
    is doing, for as long as the download takes, then small windows follow up to the
    sign-in. Did Home come up in between, and how long did it take? The small windows
    should keep their own size in the middle, on a plain dark background. Try their X by
    hand.
17. **Steam in Big Picture**: hold OK on Steam's tile, *Open in Big Picture*. Does it
    still lag? Then switch on Settings → Debug → *Performance display*, let it lag again
    and take a photo of the whole picture: the small table says what is at its limit, and
    whether the graphics chip draws for Steam at all. After that the same in the window
    (*Open in a window*): is that smooth?
18. **An old game**: the Command & Conquer that was too small, full screen by its own
    settings first, then in a window if it has that. Is it as high as the TV, in the
    middle, and not stretched? Does the mouse, or the hand, point where it should? In a
    window, try *Enlarge* in Quick settings. Write down which one it is, and which Proton
    runs it (in Steam: the game's *Properties* → *Compatibility*).
19. **Running programs**: Recents → *All programs*, with Steam, a browser and an Android
    app open. Is everything there under its own name? Close one, stop another.
20. **A big download** with a browser from the Store, larger than the computer's memory if
    possible. It should go through, and be in Files → *Downloads* after the browser was
    closed.
21. **Sound**: it should come from the TV without any setting. Switch the TV off and on
    while music plays, then restart the computer. Press Mute on the keyboard, once shortly
    and once for three seconds: each should change the sound once. Unmute, and open something
    by hand at once, while the volume bar is still there: the sound should stay on.
22. **Let it rest** on the table, once pointing at the bar. The hand should leave after
    about ten seconds, and the remote switch itself off after 15 minutes. Press a button.
23. **Sleep** and wake the TV, then restart it. One button press should be enough
    each time.
24. **The others**: keyboard, controller, phone remote, the TV's own remote.
25. **Another resolution**: Settings → Display, with 4K if the screen has it.
26. **Update from the stick.** Write the new ISO to the stick, start from it and choose
    *Update*. Before that, note three things that have to survive: a sign-in, a Wi-Fi
    network, a file in Files. How long did it take? Is everything still there?
27. **There and back**: Settings → Updates → *Return to version …* (1.0.3.21-wii.1 calls
    itself 1.0.3.21). Is it the old one, with everything in it? Then forward again: from that
    one by holding Space while the computer starts, from later ones in Settings.
28. **The first update over the internet**, once there is a newer release. Pull the plug
    once while it downloads, and go on.
29. **Dolphin, with the remote**: show it the folder with your games, walk through the list
    with the hand and with the D-pad, start a Wii game. Do the buttons, pointing, tilting and
    shaking, the Nunchuk, the rumble and the remote's speaker work? Hold Home → *End game*.
    Is the hand back after a second or two?
30. **Dolphin with two remotes**, and a GameCube game with the remote held sideways and with
    a controller.
31. **Dolphin from the Store**, if it was installed: are its saves, settings and folders in
    the new one, and is the old one gone?
32. **Terminal**: open it, type `ls` with the on-screen keyboard, leave it with `exit`. After
    you have set a password of your own in Settings → Debug, `sudo id` should work with it.
33. **What a Store app may use**: options of a browser → *Permissions* → *Your files* → *No*.
    After its next start it must not find your files. Then *As its maker made it*.
34. **A picture of your own**: Files, hold OK on a picture from a stick, *Use as Home
    background*. Pull the stick out and restart.
35. **The PC that stayed black**: start the stick there with the plain *Install CatosTV*. You
    don't have to install anything; it is enough to see the installer. If it stays black,
    try the other entries, and write down which of them shows a picture.

Then write down:

- the number at the remote's lower end, next to the socket (`RVL-003` is a Wii Remote,
  `RVL-036` a Wii Remote Plus;
  [Nintendo](https://en-americas-support.nintendo.com/app/answers/detail/a_id/2912/~/general-wii-remote-tips)),
  and whether it is an original,
- the sensor bar, its place and your distance,
- the Bluetooth adapter (`lsusb`), the graphics card, the screen's size and resolution,
- what `catostv-diag wiimote` prints over [Debug SSH](../MANUAL.md#debug-ssh). The
  remote's address isn't in it.

## 9. After the first real TV

At the end of December 2026 the first build was installed from one USB stick onto another
and ran on a Dell Latitude E7470 (Intel graphics) with a Samsung TV as second screen and
real Wii Remotes. What didn't work there, and what is to be done about it, is
[a list of its own](plans/2027-01-01-after-the-first-real-tv.md).

Everything below was tried with the program as it is since then, and again on the virtual
TV only, this time with Android TV 16 running in it. Nothing on that list counts as fixed
before somebody has tried it on a real TV.

### One hand everywhere

| What | Result |
| --- | --- |
| The hand over Home, Firefox, CatTube, a full-screen film and Android | The same hand in the same size. No arrow next to it. |
| Firefox, with a page that reports what it gets | A tap is a click, holding and moving scrolls, holding still opens the menu, two hands are two fingers |
| CatTube's own pages | A presses when it is let go of, holding and moving scrolls, holding still opens the options |
| A film (CatTube's, Catfyn's and Files' player) | Controls, pause, the bar and the lists by hand |
| Jellyfin for Android TV: "Who's watching?", adding an account, its rows | By hand. A finger's tap and a mouse click do nothing on these profiles, which fits what was seen on the real TV. |
| Android's file manager, a web page inside an app | By hand |
| Home: pointing at a row, taking it along, carrying an app | A row that is only pointed at stays. One that is held goes as far as the hand. The app goes where the hand points. |
| Two remotes | Each has its hand and presses what it is on, on Home, in Firefox, in Android and on the keyboard |
| A mouse in between | Its arrow is back after 50 ms and goes with the next movement of a remote |
| The program that draws the hands, or the service, is killed | Nothing stays pressed. Both are back after about 2 s. |
| Two remotes press A on the same thing in an Android app, one after the other | It is pressed once, and let go of when the last one lets go |
| The hand slides off the screen while A is down on something in an Android app | It isn't pressed |
| Android's own system ends and starts again | The hand works there again by itself. Android's own keyboard is as it was once the remotes are off. |
| Processor time of drawing, outside the emulator, without a graphics card | While a hand sweeps about 9 % of one core at 1080p and 21 % at 4K, at rest nothing measurable |

### The keyboard over apps

| What | Result |
| --- | --- |
| A sign-in page in Firefox: name, *next*, password, *enter* | By hand, with the D-pad and A, with an ordinary remote in *Mouse*, with two hands at once |
| A page that puts the cursor into a box by itself; a click with a real mouse | No keyboard |
| Jellyfin for Android TV, a web page inside an Android app | By hand, with the D-pad and with a controller |
| Home, Quick settings, the volume | The keyboard goes, and doesn't come back by itself |
| An app that never says that it wants text | *Keyboard* in Quick settings and the button *On-screen keyboard* open it |
| Text from the phone remote while the keyboard is open | It arrives, in a website and in an Android app, and the keyboard closes |

### Windows

There is no Steam account and no real game here. What follows was tried with programs that
behave like Steam's and like a launcher's windows, by hand; the first windows of the real
Steam, up to its sign-in, were tried outside the virtual TV.

| What | Result |
| --- | --- |
| A launcher opens a game of its own, *Quick settings* and *Back* | Back in the game, not in the launcher |
| The same, then *Home* and the launcher's tile | The window that was in front last |
| Android puts its window over an app that is just starting | CatosTV goes back to the app by itself |
| *Recents* with four windows | A card each, with its picture, processor time and memory; switching and closing by hand |
| *All programs* | Every window, a launcher's game with "Opened from …", Android, and the rest as one line |
| A program from there: *Switch to it*, *Close*, *Stop at once* | Tried with a real Flatpak. It had its two seconds to save on *Close*, and was gone at once on *Stop at once*. |
| *Restart Android* | Android ends and starts again by itself. The page stays open. |
| A window of one size (700×440, like Steam's sign-in) | It keeps its size, in the middle of a plain screen. Pressing A on it or next to it doesn't bring anything else to the front. |
| Its title: the **X**, and dragging it | By hand |
| Two small windows of different apps, one after the other | Each alone. One that says only later that it is small gets its plain screen then. |
| The real Steam: updater, loading, sign-in | Each in the middle, none of them stretched |
| Its very first start from the Store, left alone. It downloads 505 MB without a window, sets itself up, downloads the same again and starts a third time | Its picture with what it is doing ("Downloading: 240 of 504 MB") until each window is there. Home never in between. |
| Closing it in the middle of that, in *Recents* or with *Stop at once* | Nothing of it runs any more after a second |
| It ends by itself after the update, without a word, as it did once here: it takes what is left of its own updater for another Steam | CatosTV starts it once more. The picture stays. (Tried with a stand-in.) |

Three faults were found by it and are fixed: two small windows that showed at the same time,
memory that was counted several times over (6.1 GB for an Android that takes one), and every
Store app listed twice. A code review found eleven more, which are fixed and have tests. The
worst: a game that came up late could be taken for another app for good, and a film from a
hidden app could go on behind the PIN.

### Old games

"Command & Conquer isn't sized well on the TV at all": about 1024×768, near the top left.
No such game can be had here. What follows was tried with a real SDL 2 program, and with a
small Windows program in the real Proton (GE-Proton11-20), which do what such games do.

| What | Result |
| --- | --- |
| A Windows game full screen at 1024×768, with GDI, DirectDraw or Direct3D 9 | Proton makes it as high as the TV by itself, in the middle and in its shape |
| A Windows game in a window of that one size | In the first build the compositor stretched the window, and the game went on drawing 1024×768 at its top left: just what the photo of the TV shows. Now it keeps its size, in the middle, with a title. |
| *Enlarge* for that one | Proton 11 makes its windows smaller by as much as the display is drawn larger, so nothing is won. CatosTV notices it within half a second, gives the game its size back and says what to do instead. With a Wine that doesn't do so, the game is as high as the TV, and stays that way. |
| A game for Linux that asks for 1024×768, by way of X11 | At the top left before. Now as high as the TV, in the middle, in its shape. So are 640×480, 1280×720, a 4K TV and a 1366×768 one. |
| The same by way of Wayland, which SDL prefers here | SDL enlarged it, but stretched it to the TV's shape. It keeps its own now. |
| Quick settings over it, *Home*, another app, back, *Enlarge* off and on | Only the game is drawn larger, everything else as usual. The choice is kept. |
| It changes between a window and full screen | It follows |
| The hand and the keyboard over it, by hand | As large as always, and A presses where it points |
| Firefox behind it | It fills the TV again afterwards. (At first it came back too small: the compositor forgets the size of a hidden window.) |
| CatosTV is killed while a game is enlarged | It starts in its usual size |

### Steam, and a smooth picture

| Shown | How |
|---|---|
| Steam opens in Big Picture from the menu of its tile, and from then on with a plain OK; *Open in a window* takes that back | The real Steam in a container, up to its sign-in |
| A 4K TV on an old HDMI output gets 1080p with 60 pictures a second instead of 4K with 30 or 24, and so does 4K on Intel graphics up to generation 9 | Tests with such lists of resolutions |
| The performance display is over Home and goes when it is switched off or the interface ends | Without a screen. On the virtual TV also over Dolphin's list and a running game, with each one's share. |
| It tells what the graphics chip does, and for whom | Only with texts as the kernel's drivers write them: there is no graphics chip here |
| CatosTV itself takes little while an app is in front: interface 4 %, Wii Remotes 3 %, all of Android 22 % of one slow core | Virtual TV |
| An app from the Store that may use Downloads, as nearly every browser may, finds the real folder: 21 GB free. Before it had one of its own, in memory: 3.4 GB, and gone with the app | Virtual TV, with a small app of ours and the same permission |

### Sound

On the virtual TV, with a sound card of the kernel's own for tests. It was set up like a
laptop's: speakers and HDMI on one card that plays on one of them at a time, and a plug that
can be pulled.

| Checked | Result |
| --- | --- |
| Mute held for two seconds, before: the sound went off and on all the while, and ended muted | The window manager repeats what a key does 25 times a second while it is held |
| The same now, and a short press | One change each |
| Mute on the TV's own remote, over HDMI-CEC | Arrives once |
| A press by hand on something else while the volume bar is there, before | It did nothing but mute, or unmute |
| The same now, over Home and over an app | It presses what it points at. Over an app the first press puts the bar away, the next one is the app's. |
| Speaker, level and output on the bar, by hand | Mutes, sets, opens the list |
| A new system with a TV connected, before | The laptop's speakers played until *Use TV speakers* was found in Settings |
| The same now | The TV plays at once |
| TV off, TV on, restarted while it was off, off for 0.3 seconds as with a new resolution | The speakers play while it is off, then the TV again. Programs that were playing follow |
| *Speakers* chosen by hand | Stays, also when the TV comes back and after a restart |

### Updates

On the virtual TV, installed from the released ISO of 1.0.3.21-wii.1. GitHub and Arch Linux's
servers were a stand-in on this computer, with trial releases and a throw-away key.

| Checked | Result |
| --- | --- |
| A new version is put together while the TV is used | None of the 270,407 files of the running one changed |
| Restart into it | Newer programs and kernel, everything as before. It counts as good after a minute. |
| A new Wi-Fi network, a changed and a deleted setting, a new account and a saved game, then back to the old version | All of it came along |
| *Settings → Updates*: look for it, install it, restart; then *Return to version …* | By remote and keyboard |
| Hold Space while the computer starts | The menu with both versions. At first the choice counted only for that one start. Now it stays. |
| *Update* from the stick, with an ISO built by GitHub, on the disk with 1.0.3.21-wii.1 | It finds the CatosTV on the disk and offers *Update* first. 12 minutes here, where everything is slow. |
| *Update* from the stick once more, on the disk that had the update | The same way. The version from before stays as the one to go back to, and the older one goes. Apps, settings and both paired remotes as before. |
| What was there before: files with unusual names, saves, a browser's profile, a Wi-Fi network, accounts, the TV's name, time zone, a paired remote | The same after the update, after going back to 1.0.3.21-wii.1, and after going forward again. The remote connects at the first press. |
| The power goes at six points of the swap, in both directions | Complete each time |
| The power goes while the new version is put together | Nothing happens to the running one, and it begins again |
| A damaged package, a changed release note, a signature of somebody else, no connection | Refused, with the reason, and nothing changed |
| A full disk | "Not enough space on the disk: 1.1 GB are needed". Nothing changed. |
| A new version whose interface ends at once | After five minutes the TV went back by itself and says so in Settings |
| A new version that can't even start its system | At first it stood still until the plug was pulled twice. Now the computer starts again by itself, and the third start is the old version. |
| A new version whose start ends in the emergency shell, because of a disk that isn't there | The same, nobody has to do anything |

### Dolphin

With an emulated Wii Remote on the virtual TV and two tiny programs in place of games. There
is no real game and no real remote here.

| Checked | Result |
| --- | --- |
| The list of games by hand | One press starts a game |
| The list with the D-pad | A starts a game, also as the very first press: one game is always chosen. That holds for the covers, for the list view and after the search. With an empty list A chooses a folder, and games that are copied meanwhile appear and have the D-pad. |
| The remote while a Wii program runs | Dolphin has the remote itself, as a real one, without pairing anew. CatosTV's hand is gone. |
| Two remotes | Dolphin has both, as players 1 and 2. Either one can open Quick settings and end the game, and both hands come back. Remote 2 then had the light of player 1; now it keeps its own. |
| Home held for a second and a half | Quick settings over the game. The D-pad and A work there, and the game keeps the remote. |
| *End game* | Back in the list after about a second, the hand a second later |
| *Close* over a running game | Dolphin ends, Home and the hand are back |
| A GameCube program | The remote arrives as a controller |
| Moving in from the Store's Dolphin, with a real Flatpak of that name | Saves identical, folders and settings there. Only then is the old one removed. |

Found by it and fixed: a remote that went back and forth when Quick settings opened, a crash
of Dolphin while a remote was handed over, a black TV for five minutes after a crash,
*Close* that only ended the game, a list without the D-pad when it had been empty before, a
list where A did nothing until the D-pad had moved to another game, and a
**Games** folder that wasn't searched after moving in.

### Smaller things

| Checked | Result |
| --- | --- |
| The terminal with the on-screen keyboard and with a real one, `sudo` before and after a password was set | It makes room for the keyboard. `sudo` only with a password of one's own. |
| *Permissions* of an app from the Store | With a real Flatpak: what was taken away was gone at its next start, and *As its maker made it* brought it back |
| A picture of one's own behind Home, by hand from Files | Hold A, choose, and it is there. The options of a file, *Delete?* and the keyboard for names had never taken the hand, and neither had Catfyn's keyboard. They do now. |
| A graphics driver that doesn't work, on the installed system | After three failed tries, about ten seconds, Home comes without it and says so |
| The same on the stick | The installer comes without it. When the window manager ended later, there were two installers; now there is always one. |
| Pictures of every kind Files knows as Home's background | Converted with the real ffmpeg; a photo taken upright is turned; the phone's notes in it, such as the place, are not copied |

### Everything once more

On the virtual TV, updated from an ISO built by GitHub, with an emulated Wii Remote: Home,
search, Terminal and Files with the on-screen keyboard, Recents and *All programs*, Dolphin with
a GameCube and a Wii test program and back out of both, Quick settings, the power dialog, and
six pages of Settings. No program crashed, and CatosTV's log has no error of its own. Two faults
came up and are fixed: Dolphin's list showed a frame around a game that A didn't start, and a
press by hand right after a volume key muted the sound (see [Sound](#sound)). Both fixes were
tried on the same TV, put in by hand.

### Still open

- Updates: with a real release, on a real disk and a real USB stick, where it takes longer.
- Dolphin: every real game, also with several players, a remote's speaker and rumble.
- The black screen on a PC with an NVIDIA card. Something that explains it was found and
  changed, but there is no such card here.
- All of it on a real TV, with real remotes, a real graphics card and real sign-in pages.
- Old games: which Command & Conquer it was, and whether it ran in a window. With the
  newest Proton a game in a window stays small; `gamescope` could enlarge it, but doesn't
  run here. Very old games for Linux that take the screen without asking the compositor
  stay as they are.
- Steam after the sign-in, games out of it, and whether a second press on its tile brings its
  window back from the tray.
- What makes Steam's Big Picture lag on the laptop's Intel graphics, if 4K wasn't it.
- Whether the sound that stopped on the real TV was one of these. The TV may also have muted itself;
  CatosTV can't see or change that on a laptop without HDMI-CEC.
- A window that changes its one size later isn't put in the middle again, unless it is a
  game's. A small window that opens over an app fills the screen for a moment first.
- Which app has opened a window is certain for X11 programs, such as Steam and most games. For
  Wayland programs it is a guess: the one that was in front, or was started last.
- While a Wii hand is there, CatosTV can't tell that a window was closed with the keyboard.
  The app's picture may then come back for a moment; *Back* or *Home* leaves it.
- Three and four hands at once were only tried in the automatic tests.
- Other Android apps than these: some may listen to neither the hand nor the frame. The
  D-pad and A are there for them.
- A box that appears in an app more than 2 seconds after the press that led to it (8 for a
  password) needs a press of its own. In a very large web page inside an Android app, a box
  that wasn't pressed itself may not be found.
