# Release notes

CatOSTV-Wii is CatosTV 1.0.3.21 with two additions: the Wii Remote and a list
of streaming services that says how well each one works. The version number is
still CatosTV's; **Settings → Debug → Build** shows the commit.

What was tried, on what, and what wasn't is in the
[test report](TEST-REPORT.md).

## New

**Wii Remote** ([manual](../MANUAL.md#wii-remote))

- Point at the screen with a Wii Remote and a sensor bar. The hand turns with the
  remote, closes when you grab, shows the player number, and is the pointer in
  Linux apps too.
- Settings → Bluetooth → **Wii Remote**: connect with the red SYNC button, find,
  test, disconnect and forget remotes. From SYNC to connected takes one to three
  seconds.
- Calibration with four targets, also right from a seat at the side.
- The remote's buttons work everywhere: CatosTV, Linux apps, Android apps and,
  as a game controller, games. Nunchuk and Classic Controller too.
- Every button can get another job, also two at once or held. Five profiles come
  with CatosTV, up to twelve of your own, and every app can have its own.
- Up to four remotes, each with its own light, buttons and controller. The hand goes
  to the one that is taken up. While somebody points with another one, A brings it
  over, and nothing else.
- A remote on the table leaves the screen alone, whoever walks past the sensor bar
  and whatever lamps go on.
- A remote nobody uses is switched off after 15 minutes, and a note says when its
  batteries are almost empty. One that falls silent, out of reach or without
  batteries, holds no button for longer than two seconds.

**Streaming services** ([details](STREAMING-SERVICES.md))

- Store → **Streaming services**: YouTube, Netflix, Crunchyroll, Hulu, Disney+,
  Prime Video and Twitch, each with its official ways to watch, a status, the
  reason and the source.
- Websites can be added to Home as apps, each with a profile of its own.
- Android TV apps open on their page in Google Play.
- A way counts as *Verified* only with a complete test record.
  `catostv-diag service-test` starts one.

**Better without a Wii Remote, too**

- Bluetooth controllers reach Android apps again. BlueZ brings them in another
  way than it used to, and CatosTV took them for its own.
- A keyboard works on Home from the start. It did nothing there until the first app
  had been opened.
- Home leaves a film that was opened in Files. It did nothing there, and the film went
  black behind Quick settings.
- *Sleep* can be chosen with a pointer. The screensaver ended again as soon as the
  mouse moved on; now it waits until the mouse or the remote has been put down.
- A click on a slider sets it, in Settings and in Quick settings, and one on an
  accent colour takes it.
- Tabs and categories open when the pointer stays on them, not when it only passes.
  Places in Files and seasons in Catfyn load at once under the pointer.
- While an app opens, Home and a controller's B take you back at once, and no key
  presses anything behind its picture.
- A setting that is being changed shows its spinner beside its value, not on top of it.
- With *Mouse* on, the note about the pointer no longer lies on the app after every
  change of the volume.
- A TV that went dark because the screensaver is off wakes with a game controller, and
  with any key also while a film or music plays on behind Home. Neither worked. It shows
  a film that a phone sends to it, which used to play unseen behind Home, and its Quick
  settings no longer offer to close an app that isn't there.
- With a second Bluetooth adapter, its devices are in the lists as well and can be
  disconnected and forgotten.
- A new keyboard layout applies at once again when the desktop was restarted in the
  meantime, and with HDR.
- `deploy.sh --session` brings the picture back. The screen stayed black until a
  restart.
- The installer works on networks that block time servers. It erased the disk, loaded
  all packages and then refused them. It also gives slow PCs more time.
- `catostv-diag wiimote` and `catostv-diag providers` say what a report about
  either needs, without personal data.
- A TV only installs releases of its own edition.
- GitHub can build the ISO, for whoever has no Arch Linux, and attaches it to a
  release ([how](../README.md#build-from-source)).

## New settings

| Where | Setting | At first |
| --- | --- | --- |
| Settings → Bluetooth → Wii Remote | Switch off when not used | 15 minutes |
| … → Pointer | Pointer | On |
| | Sensor bar | Below the screen |
| | Speed, Smoothing, Jitter filter, Dead zone, Acceleration | 50, 40, 30, 30, 30 |
| | Swap left and right, Swap up and down | Off |
| | Screen | Automatic |
| | Point without a sensor bar | Off |
| | Rumble on buttons | On |
| | Wii hand in apps | With a Wii Remote |
| … → Buttons | Profile | CatosTV |
| | Profiles for single apps | None |
| Store → Streaming services | Added websites, *Allow protected video* | None, asked for each site |

## Known limits

- **Wii Remote**: needs a Bluetooth adapter with Bluetooth Classic. Pairing works
  with SYNC, not with 1 and 2. Many copies of the remote don't follow the
  original closely enough.
- Pointing needs a sensor bar with power. CatosTV can only tell whether the
  remote sees infrared light, not whether it comes from a bar.
- In Android apps the pointer is Android's arrow, not the hand.
- A game can't make the remote rumble, and the remote's speaker stays silent.
- *Pair a new device* still searches with one Bluetooth adapter only. The search for
  a Wii Remote uses all of them.
- **Streaming services**: nothing is verified yet. Netflix, Disney+ and Prime
  Video rule out CatosTV's Android, and Hulu and Disney+ their website on Linux.
  CatosTV doesn't work around that.
- Firefox on Linux has software copy protection only, so services limit the
  picture: Prime Video to standard definition, Netflix to 1080p at best.
- **Updates**: there is no update service for this edition. Settings → Updates
  shows the original's releases as *Another edition*.

## Coming from CatosTV

- `./scripts/deploy.sh <TV's address> --session` turns a TV with the original into
  this edition. Settings, apps, Android and sign-ins stay. Only a list of apps that you
  changed by hand (`~/.config/catostv/apps.toml`) is replaced, as with every update of
  CatosTV: copy it first.
- Nothing is converted. The remote's settings are in a file of their own,
  `~/.config/catostv/wiimote.conf`, that is made when you first change one.
  Added websites are extra lines in `ui.conf`, which the original skips.
- A Wii Remote that was paired before keeps its pairing. It used to be a simple
  controller; now it is a remote.

**Going back** to the original:

1. Set *Wii hand in apps* to *Never*, or the hand stays in its apps. Forget the Wii
   Remote if you don't want it as a controller there.
2. Run `./scripts/deploy.sh <TV's address>` in the original's own checkout, without
   `--session`, then restart the TV. Its `--session` leaves the screen black.

Settings, apps, Android and pairings stay. The remote's settings are kept as well and
used again if this edition returns. Websites you added go from the list as soon as the
original saves one of its settings; their sign-ins are still there when you add them
again.

## For the Updates page

One line per note, as `scripts/make-update.sh --notes` takes them:

```text
Wii Remote: point, click and navigate with a hand on the screen
Settings → Bluetooth → Wii Remote: connect, calibrate, set up buttons and profiles
Nunchuk, Classic Controller and up to four remotes
Store → Streaming services: official ways to watch, with an honest status
Bluetooth controllers work in Android apps again
```
