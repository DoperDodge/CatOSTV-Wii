<p align="center">
  <img src="assets/logo.svg" width="72" alt="CatosTV logo">
</p>

<h1 align="center">CatosTV</h1>

<p align="center">A no-nonsense Linux distro built for TV screens.<br>
This edition adds the Wii Remote and an honest list of streaming services.</p>

<p align="center">
  <a href="https://github.com/DoperDodge/CatOSTV-Wii/releases"><strong>Download ISO</strong></a>
  &nbsp;·&nbsp; <a href="#install">Install</a>
  &nbsp;·&nbsp; <a href="MANUAL.md">Manual</a>
  &nbsp;·&nbsp; <a href="MANUAL.md#wii-remote">Wii Remote</a>
  &nbsp;·&nbsp; <a href="docs/STREAMING-SERVICES.md">Streaming services</a>
  &nbsp;·&nbsp; <a href="ANDROID.md">Android setup</a>
  &nbsp;·&nbsp; <a href="https://t.me/+0SUpfEJNYFhhNzZh">Telegram community</a>
</p>

![CatosTV Home](assets/screenshots/home.webp)

> CatOSTV-Wii is a fork of [CatosTV](https://github.com/CatosTV/CatOSTV)
> 1.0.3.21. The original's ISO and updates don't contain what this edition
> adds. What changed is in the [release notes](docs/RELEASE-NOTES.md), what
> has been tested and what hasn't in the [test report](docs/TEST-REPORT.md).

CatosTV turns an x86-64 PC into a TV box. It boots into a home screen you
can use with a remote, keyboard or controller. The home screen has no ads,
and CatosTV does not require an account.

## On your TV

- **YouTube:** [CatTube](https://github.com/coderastic/CatTube), with search,
  subscriptions, subtitles and phone control.
- **Your media:** Catfyn connects to [Jellyfin](https://jellyfin.org) and
  [Plex](https://www.plex.tv), with continue watching and next-episode playback.
- **Wii Remote:** connect it over Bluetooth, point at the screen with a sensor
  bar and give every button the job you like. Works with the Nunchuk and the
  Classic Controller. See the [manual](MANUAL.md#wii-remote).
- **GameCube and Wii games:** [Dolphin](https://dolphin-emu.org) is built in and gets the Wii
  Remotes you have connected, for the games you own. See the
  [manual](MANUAL.md#gamecube-and-wii-games-dolphin).
- **Streaming services:** Netflix, Crunchyroll, Hulu, Disney+, Prime Video,
  Twitch and YouTube, opened the official way only. Several are blocked by the
  service's own device rules, and nobody has confirmed the others on a real TV
  yet. [Which is which, and why](docs/STREAMING-SERVICES.md).
- **Android TV apps:** set up Google Play or Aurora, then open Android apps
  from the same home screen. See the [Android guide](ANDROID.md).
- **Linux apps and games:** install from Flathub in the Store. Moonlight
  and a file browser are included.
- **TV controls:** quick settings, app switching, HDMI-CEC, Bluetooth
  remotes, controllers and a phone remote.
- **Your layout:** choose Flat or Glassy, pick an accent colour and arrange
  your apps.

Apps and streaming services may need their own accounts. Android app
compatibility depends on the app and your hardware.

<details>
<summary>More screenshots</summary>

**CatTube**

![CatTube](assets/screenshots/cattube.webp)

**Catfyn** · [Standalone app](https://github.com/coderastic/Catfyn)

![Catfyn](assets/screenshots/catfyn.webp)

**Store**

![Store](assets/screenshots/store.webp)

**Quick settings**

![Quick settings](assets/screenshots/quick-settings.webp)

**Wii Remote test**

![Wii Remote test](assets/screenshots/wii-remote.webp)

**Streaming services**

![Streaming services](assets/screenshots/streaming-services.webp)

</details>

## Install

You need a **UEFI x86-64 PC**, a disk of **20 GB or more**, an internet
connection and a USB stick of **8 GB or more**. A 64 GB disk gives Android
apps and games more room.

1. Get the ISO from this edition's
   [releases](https://github.com/DoperDodge/CatOSTV-Wii/releases), or
   [build it](#build-from-source). The
   [original's ISO](https://github.com/CatosTV/CatOSTV/releases/latest)
   installs CatosTV without Wii Remotes and the list of services.
2. Write the ISO to USB, then boot the PC from it.
3. Choose **Install CatosTV** and follow the installer. Installation erases
   the disk you select. If the display stays dark, try **basic graphics**.
4. Remove the USB stick and restart when installation finishes.

The [manual](MANUAL.md) covers USB creation, keyboard and remote controls,
network setup, apps and troubleshooting.

## Updates

Store app updates are in **Store → Updates**. You choose when to install
them.

New versions of CatosTV are in **Settings → Updates**. They are put together next to the
running one and take effect with a restart: a power cut does no harm, your apps, sign-ins and
settings stay, and you can go back. Releases of the original CatosTV are not installed, since
they would take the Wii Remote and the list of services away.

**1.0.3.21-wii.1 and older** can't do that yet. Write the new ISO to a USB stick, start from
it, choose the disk CatosTV is on and then **Update**.

The [manual](MANUAL.md#updates) says more, and [docs/UPDATES.md](docs/UPDATES.md) how it works
and how releases are signed.

## Build from source

On Arch Linux:

```sh
sudo pacman -S --needed base-devel git rustup libevdev archiso grub reflector ttf-dejavu freetype2 jdk-openjdk
rustup default stable
git clone https://github.com/DoperDodge/CatOSTV-Wii.git
cd CatOSTV-Wii
sudo pacman -S --needed $(./scripts/build-dolphin.sh --packages)
./scripts/build-iso.sh
```

The ISO is written to `out/`. The first time takes an hour or so, most of it for
[Dolphin](dolphin).

Without Arch Linux, GitHub can build it for you. Publish a release in
your repository or fork, and the ISO is attached to it. Or open **Actions → iso → Run
workflow**: the ISO is then at the bottom of the finished run's page, for two weeks. GitHub
shows that button once the workflow is on the default branch, and you have to be signed in.

## Credits and licence

Android TV images come from [SupeChicken666](https://github.com/supechicken)
and [WayDroid-ATV](https://github.com/WayDroid-ATV/waydroid-builds).
CatosTV uses [Arch Linux](https://archlinux.org),
[labwc](https://labwc.github.io), [Waydroid](https://waydro.id),
[mpv](https://mpv.io), [egui](https://github.com/emilk/egui),
[Papirus icons](https://github.com/PapirusDevelopmentTeam/papirus-icon-theme)
(GPL-3.0) and the [Inter font](https://rsms.me/inter/).

The Wii Remote is read by the Linux kernel's `hid-wiimote` driver and
connected by [BlueZ](https://www.bluez.org). The hand pointer was drawn for
this edition ([source and licence](assets/wii-hand/SOURCE)). The
[architecture note](docs/WII-REMOTE-ARCHITECTURE.md) explains how it all fits
together.

CatosTV is licensed under [MIT](LICENSE). Included software and assets
retain their own licences. Dolphin is free software under the GPL (version 2 or later);
[dolphin](dolphin) has the changes to it and how it is built, and is not connected with
the Dolphin project.

Wii, Wii Remote, Nunchuk and GameCube are trademarks of Nintendo. The names of the
streaming services belong to their owners. This project isn't connected with
any of them.
