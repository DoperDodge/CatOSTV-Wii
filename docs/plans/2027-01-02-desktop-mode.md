# Desktop mode: the plan

"a windows pc like mode similar to that of the steam deck"

This is a plan only. Nothing of it is built, and nothing will be before the maintainer has
answered the questions at the end.

## What it is like

- *Power → Switch to desktop*. The TV asks first, because open apps close. After a few
  seconds there is a desktop: a bar at the bottom with a start menu, windows to move and
  resize, a clock, sound, Wi-Fi and Bluetooth in the corner.
- In it: files, a web browser, a command line, a task manager, a text editor, and every app
  from the Store. Saves, sign-ins and downloads are the same ones as on the TV, because it
  is the same account.
- *Return to TV mode* is a large symbol on the desktop and a button in the bar. Holding
  Home on a Wii Remote for a second and a half, or the Guide button of a controller, asks
  the same. On a keyboard it is Super+Home.
- The TV always starts in TV mode, unless *Settings → System → Start with* says otherwise.
- If the desktop crashes twice in a row, the TV goes back to TV mode by itself.

## Two ways to build it

| | A: KDE Plasma (as on the Steam Deck) | B: a bar and a file manager on today's window manager |
|---|---|---|
| Looks and works like a Windows PC | Yes: start menu, its own settings, widgets, snapping windows | Roughly. Plain, and the settings are in several places |
| More to download at an installation | 198 MB, on top of 1,540 | 5 MB |
| More on the disk | 0.6 GB, on top of 4.3 | 30 MB |
| The ISO | No larger: programs are downloaded during the installation | No larger |
| Open apps when switching | They close | They stay open |
| The Wii hand and the keyboard | Have to be fitted to it (below) | Work as they are |
| Work for us | Much | Little |
| Upkeep | KDE's own, with every update | We would be putting a desktop together ourselves |

The sizes are counted from Arch Linux's package lists of 1 January 2027, for plasma-desktop,
kscreen, plasma-nm, plasma-pa, bluedevil, powerdevil, xdg-desktop-portal-kde,
kde-gtk-config, dolphin, konsole, plasma-systemmonitor, plasma-keyboard and kate. Firefox
is there already. Left out for their size: the picture viewer gwenview, the screenshot
program spectacle and KDE's store discover bring 100 to 120 MB of download each.

**Recommended: A.** It is what was asked for, and what people know from the Steam Deck.

## How A works

**Switching.** `catostv-session` is already the program that starts the window manager and
starts it again when it ends. It gets a second thing to start. *Switch to desktop* leaves a
note in `/run` and ends the TV's window manager; the session finds the note and starts
Plasma instead. When Plasma ends, the TV mode comes back. So there is no second account, no
login screen and no password, and after a power cut the note is gone: TV mode.

**What belongs to the TV mode** ends with it, as it does today: Home, the hand's overlay,
the services for HDMI-CEC, casting and the phone remote, and Android's screen. In the
desktop only the Wii and controller service runs, with a profile of its own. HDMI-CEC,
casting and the phone remote are for the TV mode.

**The Wii Remote.** Plasma's window manager is a different one, and the hand of the TV mode
is drawn with means it may not have. The safe way is the one from the first version of this
edition: the remote moves the real mouse pointer, and the pointer looks like the hand.

| Wii Remote | On the desktop |
|---|---|
| Pointing | The mouse pointer, as a hand |
| A, B | Left and right mouse button; holding A drags |
| Up and down, or the Nunchuk's stick | Scroll |
| + and − | Volume |
| 1 | The on-screen keyboard |
| Home | The start menu; held: *Return to TV mode?* |

Several hands at once stay a matter of the TV mode: a desktop has one pointer. A controller
moves the pointer with its left stick, as *mouse mode* does today.

**The on-screen keyboard.** KDE has one of its own (plasma-keyboard, 2 MB). Whether it opens
for a pointer and not only for a finger has to be tried. If not, CatosTV's keyboard is shown
over the desktop and types like a real one.

**The picture.** Only on the TV, as in TV mode, with the same resolution, and twice as large
so that text is readable from the sofa. The dark look and a background of CatosTV.

**Store apps.** The ones installed in the Store are in the start menu, and programs of the
TV mode that make sense there, Dolphin Emulator and Steam for example. (KDE's file manager
is called Dolphin too. Its entry will say *Files*.) Installing and updating stays in the
TV mode's Store.

**Safe by default.** No lock screen: the TV's account has no password anyone knows, so a
locked desktop could not be opened again. Administrator rights only with the password from
*Settings → Debug*, as in the Terminal. CatosTV's own updates stay in TV mode; a version
counts as good there, or after a minute of the desktop if the TV is set to start with it.

## Steps

Each ends with something that can be tried, a commit, and a line in the test report.

- [ ] **1. Try the ground.** Plasma on the virtual TV, by hand. Does the pointer of the Wii
      service arrive, with the right place on the screen? Does the keyboard open? How much
      memory does it take, and how long does switching take? If something here doesn't
      work, back to the maintainer before going on.
- [ ] **2. There and back.** The note, the session, the question in the power menu, the way
      back, two crashes in a row, a power cut. Tests with stand-ins for both window managers.
- [ ] **3. The desktop's look.** Screen, size of text, bar, symbols, background, no lock
      screen, the keyboard layout as set in CatosTV. Set once; what people change
      afterwards stays.
- [ ] **4. Wii Remote, controllers, keyboard**, with the profile above, and two remotes at
      once without a fight over the pointer.
- [ ] **5. Apps in both modes.** The start menu, Steam and Dolphin Emulator with a real Wii
      Remote in the game, sound on the TV.
- [ ] **6. Updates and installation.** It arrives on existing installations with an update,
      going back takes it away again, and the settings of both modes survive.
- [ ] **7.** Manual, test report, and a list of what to try on the real TV.

## What may go wrong

- **Memory.** Plasma needs more than the TV mode, perhaps 1 GB. On a computer with 4 GB
  and a browser open that is tight. Step 1 measures it.
- **The installation on a USB stick.** 0.6 GB more of small files makes installations and
  updates slower there.
- **Two desktops' worth of settings** in one account can get into each other's way, such as
  the look of GTK programs. Plasma's own settings stay in files the TV mode doesn't read.
- **NVIDIA cards** behave differently with every window manager. None can be tried here.

## Questions to the maintainer

1. **A or B?** Recommended: A, KDE Plasma.
2. **For everybody or on request?** Recommended: on request. *Switch to desktop* then asks
   the first time, downloads 198 MB and is there from then on. Whoever never uses it has a
   smaller installation and quicker updates. The other way is to install it with the next
   update on every TV.
3. **Close open apps when switching?** With A there is no other way; the TV would ask first.
   Is that all right?
4. **Anything missing** from the list: files, browser, command line, task manager, text
   editor, Store apps?
