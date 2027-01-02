# After the first test on a real TV

The first build ran on a real TV, with real Wii Remotes, at the end of December 2026:
a Dell Latitude E7470 (Intel graphics), CatosTV on a 128 GB USB stick, a Samsung TV as
second screen. It installs and runs. This is the list of what the maintainer found and
wants next, what is known about each item, and how it will be done.

**How to read it.** A box is ticked when the work is in the branch with its tests.
*Needs the TV* means that no test here can show it: it gets a step in
[the checklist for a real TV](../TEST-REPORT.md#8-trying-it-on-a-real-tv) and counts as
fixed only after somebody has tried it there. Words in quotation marks are the
maintainer's.

**Rules for the work**

* Find the cause first. Then a test that fails, the fix, all tests, a small commit, push.
* MANUAL.md and the other documents say what the build does, not what it should do.
* Nothing is merged into `main` and no release is published without the maintainer's OK.
* The rules of `PLAN.md` still hold: no DRM tricks, official apps and sites only, no new
  root service for the remote, settings and sign-ins stay on the TV, a keyboard or an
  ordinary remote can always do everything.

**Order:** 1 the hand, 2 windows, 3 Store, Steam and games, 4 sound, 5 updates,
6 Dolphin, 7 smaller items, 8 desktop mode (a plan only).

---

## Group 1: one Wii hand everywhere

"the goal for android apps is that i want it to feel universal like the home screen wii
hand, they should work exactly the same, same as web browser"

### What was different in the first build, and why

| On the TV | Cause in the code |
| --- | --- |
| Outside Home the hand is smaller and always points | Home draws its own hand (`src/hand.rs`), 74/720 of the screen's height, and it turns, presses and opens. Elsewhere the compositor shows a cursor theme (`wiimote/theme.rs`): one picture, in the sizes cursors have |
| In Android there is an arrow | Android draws the mouse pointer itself |
| The hand is missing in apps until *Mouse* is switched on | `Engine::hand_wanted`: in apps only with mouse mode, in Android never |
| Holding A and moving does nothing useful | A is a mouse button there; scrolling by hand is on B, in one profile |
| One hand for all remotes | `Seat` gives the one system pointer to one remote at a time |
| No keyboard on websites | The on-screen keyboard (`osk.rs`) is part of CatosTV's own pages |

### The design

**The hand is a finger.** It does the same thing everywhere, and everything below follows
from this table.

| With the remote | Home | Websites, Linux apps, Store apps | Android |
| --- | --- | --- | --- |
| Point | Selects what is under the hand | The app's own highlight | The hand moves |
| Press A | OK | Tap | Tap, or OK where a tap does nothing (see 6) |
| Hold A and move | Scrolls | Drags and scrolls | Drags and scrolls |
| Hold A still | Options | The app's own long press | The app's own long press |
| B | Back | Back | Back |
| D-pad | Moves the selection; the hand steps aside, and A is OK until the remote is moved | The same | The same. Needed for apps that only listen to a TV remote |

1. **One program draws every hand: `catostv-overlay`** (new, in the GUI crate). It puts
   one surface over everything on the chosen display (`zwlr_layer_shell_v1`, layer
   *overlay*), lets all input through, and draws up to four hands in it: same pictures,
   size, tilt, press, number and fading as Home has now. Home stops drawing its own. So
   there is one hand in the code, and it cannot look different in two places. With no
   hand to show the surface is gone, and a full-screen film goes straight to the display
   as before.
2. **Every remote has its own hand**, up to four. `Seat` keeps one *main* hand, which
   moves the system's pointer (that is what highlights things). The others are shown and
   can press: on Home a press makes that hand the main one, in apps each hand is a finger
   of its own.
3. **Pressing is touching.** In apps the service presses through a virtual touch screen
   (`uinput`, one finger per player). Apps then tap, drag, scroll and long-press by their
   own rules. An app without touch gets a mouse click: labwc translates. In Android this
   also takes the arrow away, because nothing moves Android's mouse any more.
4. **No second pointer.** While a hand is on the screen the system's pointer is
   invisible; a mouse or touchpad that moves brings the normal arrow back. Without
   `catostv-overlay` (an older or broken session) the cursor theme is used as today.
5. **The on-screen keyboard** is drawn by the same program, in the look of CatosTV's own.
   labwc tells it when a text box gets the focus (`zwp_input_method_v2`), and it types
   through the same way. It opens after a press on a text box, moves out of the way of
   that box, and works with the hand, the D-pad and every other remote. Programs that
   don't report text boxes (Steam and other X11 programs) get it from Quick settings or
   a button of the remote. In Android it takes the place of Android's own, which ignores
   the hand, for as long as a Wii Remote is connected.
6. **In Android TV a finger is not enough.** Its home screen and many of its apps are made
   for arrows and let a tap go by. A small helper inside Android (`android/hand`) says what
   is under each hand, gives it the focus when A is pressed, and A is then OK. Found out
   while trying the ground; it was not in the first version of this plan.
7. **What is pointed at stays where it is.** CatosTV's own lists scrolled as if the hand
   were an arrow key, and something else was under it a moment later. They now move only
   when they are held, and then exactly as far as the hand (`src/scroll.rs`).

### Steps

- [x] **1.1 Try the ground** on the virtual TV: a surface over a full-screen app; a uinput
      touch screen with one and with two displays; what Firefox, CatTube, mpv and an X11
      program do with a tap, a drag and a long press; how Firefox reports a text box; how
      the pointer can be made invisible and visible again, and how long that takes.
      *Done when* each answer is in `docs/WII-REMOTE-ARCHITECTURE.md`.
- [x] **1.2 The overlay's ground floor**: `wayland.rs` learns to pass pictures on;
      `overlay.rs` (surfaces), `hands.rs` (messages from the service). Tests against a
      compositor made of test data, and against labwc.
- [x] **1.3 The hand's drawing** moves from the shell to the overlay. Tests: the same
      picture at the same size as Home's today, at 720p, 1080p and 4K; turned, pressed,
      open, closed; fading.
- [x] **1.4 The finger**: a virtual touch screen in the service, one finger per remote.
      Nothing stays pressed when an app changes, a remote goes or the service ends.
- [x] **1.5 The rules** in `Engine` and `Seat`: the hand in every app with the *CatosTV*
      profile; tap, drag, long press; the D-pad puts it aside everywhere; every remote has
      its hand; a press by another hand on Home.
- [x] **1.6 The pointer underneath**: invisible while a hand is there, back for a mouse.
- [x] **1.7 Home** uses the overlay's hand and tells it when there is something to press.
      Holding A and moving scrolls Home's pages too.
- [x] **1.8 The keyboard** over websites and apps, with the hand, the D-pad and a real
      keyboard; the entry in Quick settings; the button action; Android's setting.
- [x] **1.9 Documents**: MANUAL.md, STREAMING-SERVICES.md, the architecture note, the
      checklist for the TV.
- [x] **1.10 The virtual TV** with everything together: two remotes, a mouse in between, a
      film underneath, the service and the overlay killed on purpose. Results:
      [test report](../TEST-REPORT.md#9-after-the-first-real-tv).

**Needs the TV:** Android (profile screen, scrolling, its keyboard), the size and the speed
of the hand on the Samsung, two or more real remotes, a sign-in on a website.

**To ask:** which Android app has the profile screen on which A did nothing. Jellyfin for
Android TV has one that ignores taps and clicks; there A works now. Another app may be made
differently, and then it helps to know which.

---

## Group 2: windows

### What was wrong, and why

| On the TV | Cause in the code |
| --- | --- |
| Quick settings over Minecraft lead back to Modrinth, and nothing leads to Minecraft | CatosTV remembered *which app* was in front, not which window. Minecraft is no app on Home, so it did not exist for it |
| Recents does not show everything that is open | It listed the apps of Home that run, not windows |
| Steam's small window is stretched over the whole TV | The rule for every window in `rc.xml` says *Maximize*. labwc's rules know that an X11 window calls itself *normal*, not that it is made for one size. The real Steam, run here up to its sign-in, has such a window of 700×440 |
| (found on the way) A program that does not say what its window is stays small, and comes up on Home's desktop | That rule was only for windows that call themselves *normal* |

### The design

1. **Windows, not apps.** One connection stays open and follows every window
   (`windows.rs`). `desk.rs` knows in which order they were used, which app on Home each
   one counts as or was opened from, and which comes next when one goes. Coming back
   means: that window.
2. **Recents has a card for each window.** A game out of a launcher says where it came
   from. Closing an app that has started others asks first.
3. **Running programs** (`programs.rs`, `usage.rs`): what belongs together is told by its
   control group and by what CatosTV has started. *Close* asks the program to end, *Stop
   at once* does not.
4. **Small windows keep their size**, in the middle of the TV.
   * The rules send every window to the apps' desktop, and maximize those of the type
     *normal*.
   * What labwc's rules cannot see CatosTV puts right (`desk::fit`), before it shows the
     window: it asks the X server what each window says about itself (`x11.rs`). One size
     only: that size. No type at all: the whole TV.
   * Above a small window is a title with an X, large enough for the hand
     (`themes/CatosTV`), except where the program draws its own. Without a hand it is
     closed in Recents, or with *Close* in Quick settings.
   * Behind it is a large window of its own app, or a plain dark one
     (`backdrop.rs`): never the browser that happens to be open, which would otherwise
     show around it and get what is pressed beside it.
   * A message in the corner takes nobody away from Home.

### Steps

- [x] **2.1 Back to the window that was in front.**
- [x] **2.2 Recents shows windows**, one card each, with switching and closing.
- [x] **2.3 Running programs**, a page like a task manager: every window and every program
      of the TV account, also those that are not on Home, with memory and processor use.
- [x] **2.4 Small windows keep their size.** Tests with labwc: dialogs, windows of a fixed
      size, splash screens, programs that say nothing about their window, ordinary apps,
      Wayland and X11; and the real Steam up to its sign-in.
- [x] **2.5 A code review** of the whole group: eleven findings, each put right with a test.

**Needs the TV:** Minecraft from Modrinth; Steam's small window.

---

## Group 3: Store, Steam and games

- [x] **3.1 Steam's page says Protontricks.** `parse_app_details` took the first
      `<id>` with the app's name anywhere; Protontricks recommends Steam and comes first.
      Now an app is found by its Flatpak's name or a component's own `<id>`. In Flathub's
      whole catalogue four more apps had another one's page, and 51 add-ons had their
      release notes as description; all are right now.
- [x] **3.2 Steam's first start and Big Picture.** The first start downloads 500 MB twice,
      mostly without a window. After 30 seconds CatosTV took its picture away, and a second
      press started a second Steam on top of the first: that was the "really buggy". Now
      the picture stays and says what happens, and if Steam takes its own updater for
      another Steam and ends (it does that), it is started again.
      Big Picture: the menu of Steam's tile opens it or the window, and remembers which.
      The window stays the default. Why it lags can't be found out without the TV:
      CatosTV's own part is small, the drivers are there. Most likely it was 4K, which
      this laptop can send only 30 times a second; *Automatic* takes 1080p with 60 then.
      If it still lags, *Performance display* shows what is at its limit. `gamescope` was
      not tried: it needs a graphics chip.
- [x] **3.3 Old games fill the screen.** Command & Conquer "isn't sized well on the tv at
      all": about 1024×768, near the top left. While such a game is in front, the
      compositor draws the display larger (`zoom`, `heads`), so the game is as high as the
      TV, in the middle, and keeps its shape; *Enlarge* in Quick settings turns that on or
      off. Proton does it by itself for Windows games that are full screen. Those in a
      window were stretched by our own rule for windows, and drew at the top left: they
      keep their size now. The newest Proton can't be made to enlarge them from outside;
      `gamescope` could, but doesn't run here.
- [x] **3.4 "Disk full" with 88 GB free.** Not certain that it was on CatosTV, but it would
      have happened there. 24 of Flathub's 35 browsers may write to *Downloads*, all the
      well-known ones among them. Flatpak looks up where that is in
      `~/.config/user-dirs.dirs`, and CatosTV had no such file. So each browser made a
      *Downloads* of its own in memory: full after half of the computer's memory, and gone
      with the browser. The interface writes the file now and makes the five usual
      folders. Videos, Music and Pictures of other apps were affected as well.

**Needs the TV:** all of Steam; a big download.

---

## Group 4: sound

- [x] **4.1 One press counts once.** "when i unmute the tv it re mutes itself". It may be
      the TV's own mute. CatosTV's part: labwc repeats what a key does while it is held, 25
      times a second, and each time flipped the mute. Two seconds on the key ended muted
      again. Mute acts on release now, a second arrival within a quarter of a second doesn't
      count, and what is set is *on* or *off*. Every other way (HDMI-CEC, phone remote, Wii
      Remote, mapped keys) was looked at: each arrives once.
      A second cause came up in the last run-through: while the volume bar was there, three
      seconds after each key, a press by hand or mouse on *anything* was OK for the bar, and
      that mutes. So unmuting and then opening something muted again. Now a press is for what
      it points at, and the bar itself can be pressed: speaker, level, output.
- [x] **4.2 Sound that stops after the first time.** On a laptop, speakers and HDMI share one
      sound card, and WirePlumber takes the speakers unless told otherwise. A choice in
      Settings survives the TV's going and coming, but a new system starts on the speakers
      again. So the sound a person had set up in the live system was gone after the
      installation. Now the TV has the sound whenever it is there
      (`52-catostv-tv-first.conf`), and the speakers can be picked and stay picked.

**Needs the TV:** both.

---

## Group 5: updates

The original's updater is in the code (`updates.rs`, `/usr/local/lib/catostv/update`),
but it asks the original's server, and that never has a release of this edition.

- [x] **5.1 The design**, written down first: where releases come from (this repository's
      GitHub Releases), who signs them and where the key is, what happens when the power
      goes in the middle, how to go back, what is kept (apps, sign-ins, saves, settings).
      It is [docs/UPDATES.md](../UPDATES.md): the new version is put together next to the
      running one, and the next start swaps them.
- [x] **5.2 Build it**, with tests on the virtual TV: an update, a power cut at every
      stage, going back, a damaged and a wrongly signed download.
- [x] **5.3 The way there.** The installed version can't update itself to the first one that
      can. A simple manual way, without losing anything: *Update* on the USB stick. Tried
      with an ISO built by GitHub, there and back and forward again.

**To ask:** the signing key. Only the maintainer can put it into the repository's secrets.

---

## Group 6: built-in Dolphin

"i want it to use the public github repo of dolophin emulator and make a version of it
that comes pre installed with the os (installs with the next update on existing systems
using os, and replaces old dolphin app) the new version works directly with the wii remote
system of the os, and basically you should be able to navigate the main menu of the dolphin
app, and when launching a game it switches into the actual wii remote mode."

### What stands in the way

* Nothing lets the TV account open a Wii Remote's `hidraw` device, and through that Dolphin
  reads one that is already connected.
* With that alone it would still not work well. The kernel's own Wii driver goes on talking
  to the remote and switches it back to what *it* needs. Dolphin's source says so itself
  ("we will be forever fighting with it", `IOhidapi.cpp`) and names the cure: for that time
  the remote has to belong to the kernel's general driver. Only root can change that.
* Dolphin also looks for remotes with Bluetooth searches of its own. Here BlueZ has them
  connected, and the searches only disturb.

### The design

* **Lending.** A small helper, run by root only while it is needed, moves the connected Wii
  Remotes to the general driver and back. The remote's service holds a connection to it
  (like the hands inside Android, `catostv-android-hand.socket`). When that ends, however it
  ends, the remotes go back. It can do nothing else. Bluetooth notices nothing, so nothing
  has to be paired or connected again.
* **When.** Dolphin says in a file when a Wii game runs and when it ends. The remotes are
  lent while that game is in front, and only then. In Dolphin's menus there is the hand.
* **The way out.** While a remote is lent, the service listens along. Home pressed shortly
  belongs to the game. Home held for 1.5 seconds stops the game for the moment and opens
  *Quick settings*, where one can go on, end the game, or go Home.
* **GameCube games** know no Wii Remote. For them it becomes a game controller, as the
  *Game controller* profile does it, and Dolphin's first controllers are set to that.
* **Our Dolphin** is a certain commit of the public source and a few small patches in
  `dolphin/`: the file about the running game, ending a game from outside, the list of
  lent remotes instead of searches, one press to start a game. It is set up for a TV once,
  at its first start: large, covers, full screen, no questions about statistics.

### Steps

- [x] **6.1 Lending a remote**: the helper, the access rule for Wii Remotes only, the service
      that lends, listens along and takes back. Tried with the emulated remote.
- [x] **6.2 Our own build** from Dolphin's public source, with our changes as patches in this
      repository, built by GitHub, its source published with it (GPL). No games and no
      Nintendo files.
- [x] **6.3 Menu and game.** In Dolphin's menus the hand, in a game the remote itself
      (buttons, pointer, motion), without pairing again; the hand is back when the game
      ends. Home held for 1.5 seconds always leads out.
- [x] **6.4 Moving in.** Saves, settings and game folders of the Store's Dolphin are copied,
      compared, and only then is the old app removed.

Comes together with group 5 or after it.

---

## Group 7: smaller items

- [x] **7.1** A terminal on the TV.
- [x] **7.2** A page with each Store app's permissions, in plain words. (An idea, not a
      request; Sober asked for `device=input`.)
- [x] **7.3** A picture of one's own as Home's background.
- [x] **7.4** *Settings → Display*: a hint about the TV's own *Screen Fit*, which solved the
      cut-off edges. *Picture fit* for apps too: looked into, and left out. CatosTV could
      only make plain windows smaller. Websites, films, games, Big Picture and Android fill
      the screen by themselves and would stay cut off, so the setting would promise more than
      it does. The TV's own setting helps with all of them.
- [x] **7.5** The black screen after the plain *Install* entry on a PC that probably has an
      RTX 3070 Ti. Looked into without such a card, so the cause is not proven. What was
      found: the plain entry blocked NVIDIA's own driver and left the card to `nouveau`,
      although the installed system takes NVIDIA's driver for it. And when the window
      manager can't draw, the stick started it again for ever, on a black screen. Not the
      cause: missing firmware files (they are there), or `nova_core` (not in these kernels).
  - [x] The plain entry looks at the card (`catostv-live-gpu`): NVIDIA's driver from GTX 16
        and RTX 20 on if the picture comes from that card, `nouveau` for older ones.
  - [x] After three quick failures the stick and the installed system draw without the
        graphics chip. CatosTV says so, and an update that brought this doesn't count as good.
  - [ ] On the PC it happened on: the plain entry, and if it stays black the others.

---

## Group 8: desktop mode, a plan only

"a windows pc like mode similar to that of the steam deck"

- [x] **8.1** A document of its own: [Desktop mode: the plan](2027-01-02-desktop-mode.md).
      Switching there and back, which desktop, what is in it, how the hand and the keyboard
      work in it, how much larger the ISO and the installation get.
- [ ] **8.2** The maintainer's answers to the questions at its end. Nothing is built before
      that.

---

## Settled, not to be touched

* The hand on the laptop's screen instead of the TV: *Pointer → Screen* is the setting.
* Apps and the browser not fitting the TV: the TV's own overscan.

## At the end

- [ ] The whole list once more on the virtual TV, from a new ISO.
- [x] Release notes and the test report say what is tested, and how.
- [ ] Ask the maintainer whether to merge and to publish the release with the ISO.
- [ ] **Last of all: a review** of everything since the release. Not to be started before the
      maintainer has set the effort for it and says go.
