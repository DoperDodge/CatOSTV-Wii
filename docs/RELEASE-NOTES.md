# Release notes

CatOSTV-Wii is CatosTV 1.0.3.21 with the Wii Remote, a list of streaming services that says
how well each one works, and what came after the first evenings in front of a real TV.

What was tried, on what, and what wasn't is in the [test report](TEST-REPORT.md).

- [1.0.3.21-wii.2](#10321-wii2), the next one
- [1.0.3.21-wii.1](#10321-wii1), December 2026

## 1.0.3.21-wii.2

**Most of this has only been tried on a virtual TV**, with an emulated Wii Remote. What to
try on a real one is a [list in the test report](TEST-REPORT.md#8-trying-it-on-a-real-tv).

### How to get it

The version before can't update itself. Write this ISO to a stick, start the computer from
it and choose **Update**: your apps, sign-ins, saves, settings and Android stay, and the
version before stays on the disk as a way back. From then on new versions come over the
internet, in Settings → Updates.

### New

**One Wii hand everywhere** ([manual](../MANUAL.md#the-hand-in-apps))

- The same hand, with its player number, over Home, websites, Android apps, films and games.
  No arrow next to it any more.
- In apps it is a finger: press, hold, move to scroll. Android TV apps that only know a
  D-pad get a frame that follows the hand, and A presses what is in it.
- **An on-screen keyboard** opens when you press A on a text box, in websites, Linux apps and
  Android apps.

**Windows** ([manual](../MANUAL.md#open-windows-and-running-programs))

- Back from Quick settings or Home, the window that was in front is in front again: the
  game, and not the launcher that started it.
- *Recents* shows every open window, *All programs* everything that runs, with its processor
  time and memory. Each can be switched to, closed or stopped.
- Small windows, such as a sign-in, keep their size in the middle of the screen, and have an
  **X**.
- A program that takes a while to open says what it is doing.

**Games**

- **Dolphin is built in** ([manual](../MANUAL.md#gamecube-and-wii-games-dolphin)), for
  GameCube and Wii games that you own. In its menus you have the hand. In a Wii game the
  remote is a real Wii Remote, without pairing anew. Hold Home to get out. Saves, settings and
  folders of the Dolphin from the Store move in, and then it goes.
- Old games with a low resolution are as large as the TV and keep their shape.
- Steam opens in a window or in Big Picture, whichever you choose in the menu of its tile.
- A performance display shows what makes an app slow.

**Picture and sound**

- The sound comes from the TV whenever one is connected, and comes back with it. The
  computer's speakers can still be chosen, and then stay chosen.
- Mute does one thing per press, however long you hold it. And while the volume bar is on the
  screen, a press by hand is for what you point at; until now it muted or unmuted.
- The volume bar can be pressed: its speaker, its level, and the output beside it.
- *Automatic* resolution prefers a smooth picture: 1080p with 60 pictures a second rather
  than 4K with 30.
- A picture of your own behind Home: hold OK on it in Files.

**The system**

- **Updates** ([how they work](UPDATES.md)): signed, prepared while you watch, safe when the
  power goes, and with a way back to the version before.
- *Permissions* in the options of an app from the Store: see and change what it may use.
- A *Terminal* for whoever wants one.
- Large downloads of browsers from the Store go to the disk. They used to go to memory, and
  ended with "disk full".
- The stick's plain entry starts newer NVIDIA cards with NVIDIA's own driver. If no driver
  works, a slow picture comes instead of a black screen. Not tried with such a card.

### What is different for you

- If you had chosen another sound output in the version before, choose it once more.
- *Dolphin* from the Store is replaced by the built-in one, and its tile with it.
- 1.0.3.21-wii.1 calls itself *1.0.3.21*. After *Return to version 1.0.3.21* there is no
  *Updates* page that could go forward again. Hold Space while the computer starts, and choose
  the newer one. Once is enough.

### Known limits

- Nothing of the above is a promise for your TV before it was tried there.
- In Dolphin, no real game could be tried here. For GameCube games only the first player's
  controller is set up by itself. More of them, and Nintendo's GameCube adapter, are up to you.
- A game in a window of its own fixed size stays small with the newest Proton.
- An app that never says that it wants text needs *Keyboard* in Quick settings.
- [What is still open](TEST-REPORT.md#still-open) has the rest.

Dolphin Emulator is under the GNU GPL, version 2 or later. The source of the one in here is
its release named in [dolphin.lock](../dolphin/dolphin.lock) with the
[changes in this repository](../dolphin/README.md).

## 1.0.3.21-wii.1

### What was new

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

### New settings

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

### Its limits

- **Wii Remote**: needs a Bluetooth adapter with Bluetooth Classic. Pairing works
  with SYNC, not with 1 and 2. Many copies of the remote don't follow the
  original closely enough.
- Pointing needs a sensor bar with power. CatosTV can only tell whether the
  remote sees infrared light, not whether it comes from a bar.
- In Android apps the pointer was Android's arrow, not the hand. (The hand since wii.2.)
- A game can't make the remote rumble, and the remote's speaker stays silent.
- *Pair a new device* still searches with one Bluetooth adapter only. The search for
  a Wii Remote uses all of them.
- **Streaming services**: nothing is verified yet. Netflix, Disney+ and Prime
  Video rule out CatosTV's Android, and Hulu and Disney+ their website on Linux.
  CatosTV doesn't work around that.
- Firefox on Linux has software copy protection only, so services limit the
  picture: Prime Video to standard definition, Netflix to 1080p at best.
- **Updates**: this version can't update itself.

### Coming from CatosTV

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
