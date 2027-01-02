# The CatosTV manual

The things you can't tell just by looking at the screen. If something here
doesn't match your TV, please open an issue.

- [Installing](#installing)
- [Keys and buttons](#keys-and-buttons)
- [A picture of your own behind Home](#a-picture-of-your-own-behind-home)
- [Open windows and running programs](#open-windows-and-running-programs)
- [The on-screen keyboard](#the-on-screen-keyboard)
- [CatTube (YouTube)](#cattube-youtube)
- [Catfyn (Jellyfin and Plex)](#catfyn-jellyfin-and-plex)
- [Apps that need a mouse](#apps-that-need-a-mouse)
- [What Store apps may use](#what-store-apps-may-use)
- [Android apps](#android-apps)
- [Streaming services](#streaming-services)
- [Wii Remote](#wii-remote)
- [GameCube and Wii games (Dolphin)](#gamecube-and-wii-games-dolphin)
- [Your phone](#your-phone)
- [Your TV's remote (HDMI-CEC)](#your-tvs-remote-hdmi-cec)
- [Updates](#updates)
- [Terminal](#terminal)
- [Debug SSH](#debug-ssh)
- [When something goes wrong](#when-something-goes-wrong)

---

## Installing

First write the ISO to a USB stick **as an image**. Copying the file onto the
stick isn't enough. On Windows use [Rufus](https://rufus.ie/en/) and pick
*DD Image mode* when it asks. On a Mac or Linux use
[balenaEtcher](https://etcher.balena.io). Everything on the stick is erased.

Boot the PC from the CatosTV USB stick in **UEFI mode**. The menu starts the
first entry after ten seconds.

| Entry | When to use it |
|---|---|
| **Install CatosTV** | Almost always. The installer picks the graphics drivers. |
| **Install with NVIDIA's driver** | For GeForce GTX 16 / RTX 20 or newer. *Install CatosTV* chooses it by itself when the picture comes from such a card. |
| **Install with the open-source NVIDIA driver** | Older NVIDIA cards, or when NVIDIA's driver gives no picture. |
| **Install with basic graphics** | The screen stays black or garbled with the others. Fine for installing, too slow for films. |
| **Install with compatibility settings** | The PC freezes during installation. Disables Intel panel self-refresh and NVMe power saving. |

The graphics choice on the final confirmation screen controls the installed
system. If you used basic graphics to reach the installer, select that row
and press OK to choose accelerated graphics before installing.

The installer needs **internet**, because it downloads the newest
version, and it takes 10 to 30 minutes. **The disk you pick is erased.**
After the restart CatosTV opens on Home. There's nothing to sign in to.

---

## Keys and buttons

Hold **OK** on anything for its options. On Home that includes *Move*, to
put your apps in the order you like: with the arrows, or with a mouse or a Wii
Remote, which the app follows until you click.

| Keyboard | Controller | Wii Remote | Does |
|---|---|---|---|
| Enter | A | A | OK |
| Esc | B | B | Back |
| Esc three times, or hold Esc | | | Leave the app you're in |
| Home | Guide (Xbox / PS button) | Home | Home, from anywhere, also inside games |
| F10 | X or Select | Hold Home | Quick settings |
| | Y or Start | 1 | Options |
| Start typing | | | Search |

A volume key shows the **volume bar** for three seconds. While it is there, Up and Down change
the volume, OK mutes, and Left opens the list of sound outputs. With a mouse or a Wii Remote's
hand you press the speaker, the level or the output yourself.

While an **Android app** is in front, only the Guide button belongs to
CatosTV; the other controller buttons go to the app.

Each controller can switch to the **Nintendo layout** (A and B swapped) or
use other buttons in **Settings → Navigation & controllers**. Turn off
*Use controllers in CatosTV* if you only want them in games.

---

## A picture of your own behind Home

In **Files**, hold OK on a picture and choose **Use as Home background**. CatosTV keeps a
copy, so a USB stick can go again. The picture is cut to the shape of the TV and darkened a
little, so that what is on it stays readable.

**Settings → Customization → Home background** has it as *Own picture*, next to *Glow*, *Cats*
and *Random photos*.

---

## Open windows and running programs

**Home** leaves an app open. **Recents** shows everything that is open, with a
card for each window: a game that a launcher started has its own, and so has the
second window of a browser.

| In Recents | Does |
|---|---|
| Left, right | The next card |
| OK | Goes to that window |
| Up, then OK | Closes it (the X) |
| Down, then OK | Closes everything |
| Hold OK, or the Menu key | What else there is, such as its place on Home |

An app ends with its last window. Closing a launcher also ends the games it has
started, so you are asked first. If a program stays open because it wants to ask
you something, CatosTV says so after a few seconds.

**All programs**, next to *Close all* (also **Settings → Apps → Running
programs**), lists everything that runs, with the processor time and the memory it
takes: programs without a window, programs that aren't on Home, and Android. From
there you can go to a program, close it, or **stop it at once** when it hangs. It
can't save anything then. Hidden apps are one line without names; OK on it asks for
the PIN.

While an app opens you see its picture, and after a few seconds what it is doing. The
**first start** of a large one can take minutes: Steam first downloads about 500 MB,
twice, most of it without a window. Let it work, or go **Home** meanwhile; it comes up
by itself. Another press on its tile only shows the picture again.

Steam opens in a window. Hold OK on its tile and choose **Open in Big Picture** for its
interface for a TV. CatosTV remembers which one you took last.

Programs fill the TV. A question, or a window that is made for one size (Steam's
sign-in, for example), keeps its own, in the middle. With a Wii Remote or a mouse
you can close it with the **X** above it and move it by its title; otherwise close
it in Recents or with **Close** in Quick settings.

### Old games

A game made for 640×480 or 1024×768 is drawn as large as the TV, in the middle, and
keeps its shape. **Enlarge** in Quick settings, while the game is open, turns that on or
off for it, and CatosTV remembers your choice. It is also there for other programs that
fill only a corner of the TV.

- **Windows games from Steam:** choose full screen in the game's own settings. Proton,
  the part of Steam that runs them, then makes them as large as the TV. One that runs
  in a window stays small, in the middle. You can try *Enlarge* there as well: if it
  doesn't work with this game, CatosTV puts everything back and says so the next time
  you open Quick settings.
- While a game is enlarged, its own list of resolutions ends at the one it has. To give
  it a higher one, turn *Enlarge* off first.

---

## The on-screen keyboard

Press a text box on a website or in an app, and a keyboard opens at the bottom
of the screen, or at the top when the box is down there. Type with the arrows
and OK of any remote or controller, or with the hand of a Wii Remote. Several
hands can type at once.

| Key | Does |
|---|---|
| **next** | Goes to the next box, from the name to the password for example |
| **enter** | Enter: sends off a box of one line and closes the keyboard, starts a new line in a larger one |
| **move** | Puts the keyboard at the other end of the screen |
| **Done**, or Back | Closes the keyboard |

It closes by itself when you press something else in the app or type on a real
keyboard, and it doesn't open when you click with a real mouse. If a sign-in page
takes a few seconds to appear after your press, press its box once.

Some apps never say that they want text, Steam for example. Open the keyboard
yourself then, with **Keyboard** in Quick settings or with a Wii Remote button
that has the job *On-screen keyboard*. It stays until you close it.

In the [terminal](#terminal) it has the keys of a command line.

---

## CatTube (YouTube)

To sign in, open the account button in CatTube. It shows a code: type it at
**google.com/device** on your phone. More than one account works.

To use the YouTube app on your phone as a remote, go to *Settings → Watch
on TV → Link with TV code* in the phone app and type the code from
CatTube's Settings.

---

## Catfyn (Jellyfin and Plex)

- **Jellyfin**: Catfyn finds servers on your network. If yours isn't
  listed, type its address, for example `192.168.1.20:8096`.
- **Plex**: choose *Sign in with Plex* and type the code it shows at
  **plex.tv/link**.

You can add both. *Incognito* on an account, in Catfyn's settings (the
button with your name), keeps what you watch off CatosTV's Home.

---

## Apps that need a mouse

To hide an app, open **Settings → Apps**, select it and choose **Move to
hidden apps**. Create and confirm a four-digit PIN on first use. This also
works for bundled apps such as Catfyn.

Open **Settings → Apps → Hidden apps** and enter the PIN to see these apps.
OK opens an app. Hold OK for **Open** and **Unhide**; Unhide puts just that
app back on Home. Leaving the folder or opening an app locks it again.
**Change PIN** is available inside the unlocked folder. Five wrong attempts
pause PIN entry for 30 seconds. The PIN protects access through CatosTV;
it does not encrypt app data or restrict access through SSH.

**Settings → Android → Restart Android** restarts Android while keeping its
apps and sign-ins. The separate **Reset Android** option removes Android's
apps, sign-ins and settings after confirmation.

Desktop apps made for a mouse get a pointer: the arrows move it, OK clicks,
and holding OK is a right click. **Back** puts the remote back to normal.
It comes on by itself for apps that need it; **Mouse** in Quick settings,
while the app is open, turns it on or off for that app for good. The hand of a
[Wii Remote](#the-hand-in-apps) works in every app without it.

---

## What Store apps may use

Every app from the Store comes with a list of what it may use, made by the people who made
the app. Hold OK on it (on Home, then press Down) and choose **Permissions** to see and change that: the internet, your
files, USB drives, controllers and other devices, sound, and Bluetooth. OK goes through the
choices. A change counts from the next start of the app.

Some apps see no files because their makers want it that way (Tor Browser, for example), and
some games ask for *Devices* because they look for controllers themselves. If an app no longer
works after a change, **As its maker made it** takes everything back.

Android apps have their own page for this, in Android's settings.

---

## Android apps

Use the main volume panel for Android apps too. Android's media volume is
automatically kept at maximum, so volume and mute use the same control.

The hand of a Wii Remote works in Android apps as it does
[everywhere else](#the-hand-in-apps).

Everything about Android (setup, Google Play or Aurora Store, installing
APKs, fixing problems) is in **[the Android guide](ANDROID.md)**.

---

## Streaming services

**Store → Streaming services** lists YouTube, Netflix, Crunchyroll, Hulu,
Disney+, Prime Video and Twitch, with the official ways to watch each of them
here and a status for every way:

- **Verified**: somebody watched a protected film with it on a named computer
  and wrote everything down.
- **Partially verified**: part of that worked, the rest is open.
- **Blocked by provider/device requirements**: the service's own rules leave
  CatosTV out. The page says which rule, and what to use instead.
- **Untested**: nothing speaks against it, but nobody has recorded a test.

So far nothing is verified. Try a service you already have before you pay for
one.

A service with a website can be put on Home with **Add**. It then opens like an
app, in Firefox, and you sign in with the
[on-screen keyboard](#the-on-screen-keyboard), a real one or your phone. The
sign-in stays on this TV. **Remove** signs you out and deletes everything the site
stored.

All the details, and how to record a test yourself, are in
**[Streaming services on CatosTV](docs/STREAMING-SERVICES.md)**.

---

## Wii Remote

A Wii Remote or Wii Remote Plus controls everything a TV remote can, and with
a sensor bar you point with a hand: at CatosTV, at websites and in every app. The
page for it is **Settings → Bluetooth → Wii Remote**.

You need a Bluetooth adapter that can do Bluetooth Classic (nearly all can)
and, for pointing only, a **sensor bar with power**: the one of a Wii that is
switched on, or one that runs on USB or batteries. The Nunchuk and the Classic
Controller work too. Many copies of the remote don't.

### Connecting

1. Choose **Connect a Wii Remote**.
2. Take off the battery cover on the back and press the red **SYNC** button
   once. The four lights blink for about 20 seconds.
3. Stay close to the TV until it says *Connected*, then choose **Calibrate**.

Holding 1 and 2, as some computers ask for, doesn't work here.

From then on any button on the remote connects it. CatosTV switches it off after
15 minutes without use, to save its batteries; **Switch off when not used**
changes that. When they are almost empty, a note on the screen says so. A remote
that was used with a Wii in the meantime has forgotten the TV and needs SYNC once
more.

Up to four remotes can be connected. The first light on the remote is player 1,
and so on. Each has its own buttons and its own hand, with the player's number on
it, and all of them work at the same time. Only one thing can be selected on
CatosTV's own pages: what the hand that moved last is on. A on another remote
presses what that one points at.

### The sensor bar

Put it in the middle, **right above or right below the screen**, its front
level with the TV's and nothing in between. Say which of the two under
**Pointer → Sensor bar**. Sit 1 to 4 metres away. Sunlight, lamps and candles
near the TV confuse the remote's camera.

The page shows **IR signal detected** when the remote sees the bar. It can't
tell more than that: a bar without power looks like no bar at all.

### Calibrating

**Pointer → Calibrate** asks where the bar is and shows four targets, one after
the other. Sit where you usually do, point at each and press A; B goes back. Take
your time: the hand will be as exact as you point now. Then try whether it is where
you point. **Undo** brings the old setting back.

If the hand trembles, raise **Smoothing** or the **Jitter filter** on the same
page. **Reset the pointer** starts over. **Point without a sensor bar** moves the
hand by turning the remote. That is less exact and off at first.

### Buttons

| Button | Does |
|---|---|
| D-pad | Moves the selection and puts the hand aside |
| A | OK. With the hand: press what it is on, hold and move to scroll, hold still for options |
| B | Back |
| Home | Home; held, Quick settings (*Control Center* in the list of actions) |
| 1 | Options |
| 2 | Play / pause |
| + and − | Volume |
| Nunchuk stick, Z, C | D-pad, OK, Back |

**Buttons → Set up a button** changes that: choose what it should do, then press
the button. Two or three at once work too. If the button had a job already,
CatosTV asks what should happen to it.

A set of buttons is a **profile**. These come with CatosTV, and you can make up
to twelve of your own:

| Profile | For |
|---|---|
| **CatosTV** | Everything here, with the hand or the D-pad |
| **TV navigation** | D-pad and media buttons, no hand |
| **Pointer and mouse** | Programs that want a real mouse: A clicks, 2 is the right click, B held scrolls by hand |
| **Game controller** | Games: held sideways, or with a Nunchuk |
| **Hands off** | Other programs that read the remote themselves (CatosTV's Dolphin doesn't need it) |

**Profiles for single apps** gives an app its own, for example *Game controller*
for one game. A button with the job *Next button profile* goes through the profiles
from the sofa, and keeps that job in each of them. **Use this profile** on a
profile's page ends that. The Home button always leads back to CatosTV. If it has
another job, hold it for a moment.

### The hand in apps

It is the same hand everywhere. It comes when you move the remote, and goes when
the remote has been still for a few seconds, so that it never lies on a film.

| | On CatosTV's pages | In an app |
|---|---|---|
| Press A | OK | A tap, like a finger on a phone |
| Hold A and move | Takes the list along | Scrolls the page, or moves a slider |
| Hold A still | Options | What the app does when a finger stays down |
| B | Back | Back |
| D-pad | Moves the selection | Moves the app's selection |

The D-pad puts the hand aside until you move the remote again.

- **Films** in CatTube, Catfyn and Files: the first press brings the controls, the
  next one pauses. Hold the bar and move to get to another place in the film.
- **Android** apps for TVs are made for arrows, so CatosTV presses the arrows for
  you: a frame shows what the hand is on, A opens it, and while you hold A the row
  comes along. If an app doesn't react at all, the D-pad and A still work.
- **Text boxes**: press one to get the
  [on-screen keyboard](#the-on-screen-keyboard). While a Wii Remote is connected
  that is also the one in Android apps.

For a program that wants a real mouse, give it the profile *Pointer and mouse*.
**Pointer → Wii hand in apps** says what you see in apps: *With a Wii Remote*
(the hand while you use one, an arrow for a mouse), *Always* or *Never*.

Without a sensor bar there is no hand. Where an app needs a pointer, switch
**Mouse** on in Quick settings while the app is open: the D-pad then moves the
pointer, A clicks, and B switches *Mouse* off, as on every other remote.

Whether a button does something in an app is up to the app: CatosTV presses keys,
taps and clicks, or acts as a game controller.

---

## GameCube and Wii games (Dolphin)

**Dolphin Emulator** on Home plays them. It is a build of
[Dolphin](https://dolphin-emu.org) that belongs to CatosTV and works with the Wii Remotes
you have connected to it. There are no games in CatosTV: copy your own, made from discs you
own, into **Games** in your home folder (**Files** can do that from a USB drive).

- **In Dolphin's menus** the hand works as everywhere, and so does the D-pad in the list of
  games. One press starts a game.
- **In a Wii game** the remote is the game's: pointer, motion, Nunchuk, Classic
  Controller, speaker and rumble. You don't connect anything again. Player 1 is whoever has the first
  light.
- **Out of a game**: hold **Home** for a moment. The game waits, and Quick settings open over
  it. **End game** leads back to your games, **Close** ends Dolphin, and **B** goes on
  playing. The D-pad and A always work there. The hand is there only in games that use the
  pointer. A short press on Home opens the Wii's own Home menu, if the game has one.
- **GameCube games** see a Wii Remote as a controller. Held sideways: **2** is A, **1** is B, **A** is X, the
  trigger is Y, **+** is Start, and the D-pad is the stick (the D-pad itself while **−** is held). With a
  Nunchuk its stick is the stick, **Z** is L and **C** is R. A Classic Controller has everything
  where you expect it. Other controllers are set up in Dolphin under **Controllers**.
- **Where the sensor bar is** comes from **Settings → Wii Remote**.

**If you had the Dolphin from the Store**: it moves in by itself after the update. Saves,
settings and game folders are copied and compared first, and only then is the old one removed.
The **Games** folder is searched as well from then on. The old one's
own folder stays on the disk as a second copy (`~/.var/app/org.DolphinEmu.dolphin-emu`).

Dolphin is free software (GPL 2 or later). What CatosTV changes in it, and how it is
built, is in [dolphin](dolphin).

---

## Your phone

**Settings → Cast & remote** shows the phone remote's address and PIN.
Open the address in your phone's browser on the same Wi-Fi. It has a
touchpad and a keyboard.

The TV's hostname also works if it resolves on your network. To use a
custom DNS name, add it to `/etc/catostv/remote-hosts`, one name per line,
and restart the TV session.

- **Casting**: apps that "play to" a DLNA device see the TV as
  **CatosTV**. Casting from the YouTube app plays in CatTube. Turn casting
  on or off with **Settings → Cast & remote → Cast to this TV**.
- **KDE Connect**: the TV shows up as **CatosTV**. Pair it from the phone
  and accept on the TV. KDE Connect's own mouse and keyboard remote doesn't
  work; use the phone remote instead.

---

## Your TV's remote (HDMI-CEC)

The remote that came with your TV works over the HDMI cable. Its *Home* or
*Menu* key goes Home and the *Settings* key opens Quick settings. The power button does nothing to the
PC, on purpose.

---

## Updates

New versions show up in **Settings → Updates**, with what is in them, and an accent dot on
the clock pill marks that there is one. They start when you select them:

1. **Install version …** gets it ready. You can go on using the TV meanwhile. It downloads
   a few hundred megabytes and can take a while on a USB stick.
2. **Restart now**, or switch the TV off and on whenever it suits you. The first start takes
   a minute longer.

Your apps, sign-ins, saves and settings stay, and a power cut does no harm. Each update brings
the Arch Linux packages it was tested with, so the system underneath only changes together
with CatosTV.

**If something is wrong with the new version**, *Return to version …* on the same page brings
the old one back. If the new one doesn't start properly, that happens by itself. Without any
picture, hold **Space** on a keyboard while the PC starts and pick the old version.

**From 1.0.3.21 or 1.0.3.21-wii.1**, which can't do this yet: write the new ISO to a USB stick,
start the PC from it, choose the disk CatosTV is on and then **Update**. Nothing is lost. The
same way repairs a CatosTV that doesn't start any more.

Releases of the original CatosTV are for another edition: they would take the Wii Remote and
the list of streaming services away, and aren't installed.

Store app updates and their release notes are in **Store → Updates**, with **Check for
updates** and **Update all**.

How it works, and how to make a release: [docs/UPDATES.md](docs/UPDATES.md).

---

## Terminal

**Terminal** on Home is the TV's command line, for a real keyboard or for the
on-screen one: a press anywhere in it opens that, and the terminal becomes as much
smaller as the keyboard is high. The first row has **esc**, **ctrl** (for the next
letter: ctrl, then c) and the arrows; the digits are behind **#+=**. `exit`, or *Close*
in Quick settings, ends it.

Commands that change the system need `sudo`, and that needs a password of your own:
**Settings → Debug → Change password**. Until you have set one, `sudo` refuses.

What you install with `pacman` stays through updates. Home doesn't show it, unless you
add it to `~/.config/catostv/apps.toml`. With a `~/.config/foot/foot.ini` of your own the
terminal looks as you like it ([foot](https://codeberg.org/dnkl/foot)).

---

## Debug SSH

**Settings → Debug → Debug SSH** lets you log in from another computer.
Choose **Off**, **Until restart**, or **Always on**. With the default
password, **Always on** requires an SSH key and disables password login.

```bash
ssh catostv@<the TV's IP address>      # Settings → System shows it
```

The password is `catostv` until you change it on the same page. Change it
first: otherwise anyone on your network can log in as administrator.

---

## When something goes wrong

| Problem | Try |
|---|---|
| Black screen after choosing *Install* | Wait for the CatosTV start-up screen; if it never comes, use *Install with basic graphics*. |
| "The graphics driver doesn't work" | The picture then comes without the graphics chip: everything works, but slowly. Restart the TV once. If it says so again after an update, wait five minutes: the TV goes back to the version before. |
| No picture after installing on an NVIDIA card | Reinstall with *Install with the open-source NVIDIA driver*. |
| The edges of the picture are cut off | Many TVs enlarge the picture a little. Switch that off in the TV's own menu, under picture size or aspect ratio: it is often called *Screen Fit*, *Fit to screen*, *Just Scan*, *Full pixel* or *1:1*. That helps everywhere. If your TV has nothing like it, *Settings → Display → Picture fit* shrinks CatosTV's own pages; apps, websites and films still fill the whole picture. |
| An app is slow | Settings → Debug → *Performance display* puts a small table over every app: how busy the processor and the graphics chip are, and with which programs, and whether something waits for the disk or for memory. A photo of it helps others to help you. |
| Everything moves in jerks, most of all the hand | Settings → Display → Resolution → *Automatic*. Over HDMI, many computers can show 4K only 30 times a second. *Automatic* then takes 1080p, 60 times a second. It does the same for 4K on Intel graphics from before 2020. Films in 4K are sharper if you choose 4K yourself. |
| A game is small, or sits in a corner | Choose full screen in the game's own settings, or try [*Enlarge*](#old-games) in Quick settings. |
| No sound from the TV | Sound comes from the TV whenever one is connected, and from the computer's own speakers while there is none. To see where it goes, press a volume key and then Left; *TV (HDMI)* is the TV. CatosTV remembers what you choose there. |
| The TV stays silent or mutes itself | Press CatosTV's Mute. If its volume bar shows a crossed-out speaker, CatosTV was muted; press Mute once more. If not, the TV has muted itself, and only its own remote can change that. |
| An app from the Store can't find your files or a USB drive | Hold OK on it, then [**Permissions**](#what-store-apps-may-use). |
| An app froze | Press Home, then close it in Recents. If it stays, choose *All programs* there, the app, and *Stop at once*. |
| CatosTV itself is stuck | Settings → Debug → *Restart the interface*, or Quick settings → Power → Restart. |
| Android won't start or keeps crashing | Settings → Android → *Reset Android* (see [the Android guide](ANDROID.md)). |
| The Wii Remote isn't found | Choose *Connect a Wii Remote* first, then press SYNC once. New batteries help; so does switching off a Wii or another computer nearby. |
| The Wii Remote doesn't connect again | Press any button and wait a few seconds. If it was used with a Wii in between, connect it with SYNC once more. |
| *No IR signal detected* | The sensor bar needs power and belongs right above or below the screen. Keep sunlight and lamps away. The buttons work without it. |
| The hand isn't where you point | Pointer → *Calibrate*, and check that *Sensor bar* says where the bar really is. |
| A Wii Remote button does nothing in an app | Try the D-pad and A. Some apps only listen to a mouse: give them the profile *Pointer and mouse*. |
| No keyboard opens on a text box | Press the box once more, or choose *Keyboard* in Quick settings. |
| Something else with the Wii Remote | Wii Remote → *Help* says what this TV has and what's missing. With Debug SSH, `catostv-diag wiimote` shows the same in more detail, without the remote's address. |
