# Streaming services on CatosTV

CatosTV opens a streaming service the official way or not at all: with
CatosTV's own app (CatTube for YouTube), with the service's app for Android TV
from Google Play, or on the service's website in Firefox. They are in
**Store → Streaming services**, each with its status and the reason for it.

- [What the statuses mean](#what-the-statuses-mean)
- [The services](#the-services)
- [Websites as apps](#websites-as-apps)
- [Why a service is blocked](#why-a-service-is-blocked)
- [What helps instead](#what-helps-instead)
- [Testing a service](#testing-a-service)
- [Adding a service](#adding-a-service)

## What the statuses mean

A status is never set by hand. It follows from what the service publishes and
from records of tests on real TVs.

| Status | Means |
| --- | --- |
| **Verified** | Somebody watched a protected title on a named computer, all nine steps below passed, and everything is written down. |
| **Partially verified** | Part of that was tried and worked. The rest is open. |
| **Blocked by provider/device requirements** | The service rules out what CatosTV is, or a test showed that videos don't play. The reason stands next to it. A lucky picture on one TV doesn't change what the service supports. |
| **Untested** | Nothing the service publishes speaks against it, and nobody has recorded a test. It may work or not. |

Apps you install yourself (Flathub, an APK) work like any other
app. They aren't in this list, so nothing is said about them.

## The services

<!-- made from the catalog -->

Nobody has recorded a test on CatosTV yet, so nothing here is verified.

| Service | Way | Status | What to know |
| --- | --- | --- | --- |
| YouTube | CatosTV app | **Untested** | CatosTV's own YouTube app |
|  | Android TV app | **Untested** | Plays once this TV is registered with Google |
| Netflix | Android TV app | **Blocked by provider/device requirements** | Netflix only runs on Android devices certified by Google. CatosTV's Android isn't one. |
|  | Website | **Untested** | Up to 1080p. Netflix gives no guarantee and no support on Linux. |
| Crunchyroll | Android TV app | **Untested** | Sign in with a code at crunchyroll.com/activate |
|  | Website | **Untested** | Crunchyroll supports Firefox but says nothing about Linux. |
| Hulu | Android TV app | **Untested** | Hulu supports some Android TV models, not all. |
|  | Website | **Blocked by provider/device requirements** | Hulu's website supports Windows, macOS and ChromeOS. Linux isn't on its list. |
| Disney+ | Android TV app | **Blocked by provider/device requirements** | CatosTV's Android has software copy protection only (Widevine L3). Disney+ refuses to play, keeps loading or drops to low quality. |
|  | Website | **Blocked by provider/device requirements** | Disney+'s website supports Windows, macOS and ChromeOS. Linux isn't on its list. |
| Prime Video | Android TV app | **Blocked by provider/device requirements** | CatosTV's Android has software copy protection only (Widevine L3). Prime Video refuses to play, keeps loading or drops to low quality. |
|  | Website | **Untested** | Standard definition only: Prime Video limits the quality on Linux. |
| Twitch | Android TV app | **Untested** | Chat is read-only. Finish signing in on a phone or computer. |
|  | Website | **Untested** | Twitch supports Firefox but says nothing about Linux. |

### YouTube

Free. Read on 2026-12-29.

- **CatosTV app**, `cattube`
  - Runs in: CatosTV. Needs: nothing more is published.
  - Takes: focus navigation, buttons, keyboard, media keys.
  - Copy protection: Nothing published was found.
  - [github.com](https://github.com/coderastic/CatTube): CatosTV's YouTube client; not made by YouTube.
- **Android TV app**, `com.google.android.youtube.tv`
  - Runs in: Android with Google Play. Needs: Google Play, so a device registered with Google.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Nothing published was found.
  - [play.google.com](https://play.google.com/store/apps/details?id=com.google.android.youtube.tv): YouTube for Android TV, by Google LLC.
  - [ANDROID.md](../ANDROID.md): “YouTube for Android TV plays once the TV is registered.”
  - [support.google.com](https://support.google.com/googleplay/answer/7165974): “Only Play Protect certified devices are eligible to include Google apps, like the Google Play Store app.”

### Netflix

Netflix membership. Read on 2026-12-29.

- **Android TV app**, `com.netflix.ninja`
  - Runs in: Android with Google Play. Needs: A Play Protect certified device.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: HD needs Widevine L1 (said of phones and tablets), Ultra HD needs HDCP 2.2.
  - [help.netflix.com](https://help.netflix.com/en/node/57688): “If your device isn't certified, you'll need to use a supported device to watch Netflix.”
  - [help.netflix.com](https://help.netflix.com/en/node/23939): HD needs Widevine L1. “If your device is rooted or uses a modified OS version, you might not be able to download the Netflix app.”
  - [help.netflix.com](https://help.netflix.com/en/node/23924): Ultra HD needs HDCP 2.2.
  - [ANDROID.md](../ANDROID.md): “Apps that insist on hardware protection, such as Netflix, Prime Video and Disney+, refuse to play, keep loading or drop to low quality.”
- **Website**, `https://www.netflix.com/`
  - Runs in: Firefox. Needs: Firefox 129 or later.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: Up to Full HD (1080p) in Firefox on Linux.
  - [help.netflix.com](https://help.netflix.com/en/node/30081): “You can watch Netflix on some computers with GNU/Linux operating systems (OS).” “Due to the many configurations of Linux, we can't guarantee Netflix will work on devices with a Linux OS and may have issues.”

### Crunchyroll

Crunchyroll account. Read on 2026-12-29.

- **Android TV app**, `com.crunchyroll.crunchyroid`
  - Runs in: Android with Google Play. Needs: nothing more is published.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Nothing published was found.
  - [play.google.com](https://play.google.com/store/apps/details?id=com.crunchyroll.crunchyroid): Crunchyroll, by Crunchyroll, LLC, listed for TVs too.
  - [www.crunchyroll.com](https://www.crunchyroll.com/activate): Codes for Android TV and Google TV.
- **Website**, `https://www.crunchyroll.com/`
  - Runs in: Firefox. Needs: Firefox 117 or later.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: Nothing published was found.
  - [help.crunchyroll.com](https://help.crunchyroll.com/hc/en-us/articles/204537599-Basic-Video-Help-Browser-Streaming): Chrome 117, Firefox 117, Edge 117 or later and Safari 16.1 or later; nothing about Linux.

### Hulu

Hulu subscription, United States only. Read on 2026-12-29.

- **Android TV app**, `com.hulu.livingroomplus`
  - Runs in: Android with Google Play. Needs: Some Android TV models with Android 6 or later.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Nothing published was found.
  - [help.hulu.com](https://help.hulu.com/article/hulu-supported-android-tv): “Hulu is supported on a variety of Android TV models with Android OS 6.0 or later”; “not all devices using an Android TV operating system will be supported.”
  - [www.hulu.com](https://www.hulu.com/terms): “The ESPN and Hulu Services are only available in the United States and certain of its territories.”
- **Website**, `https://www.hulu.com/`
  - Runs in: Firefox. Needs: Windows 10, macOS 10.13 or ChromeOS.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: 720p needs a browser that can check HDCP; Firefox stops at 480p.
  - [help.hulu.com](https://help.hulu.com/article/hulu-supported-computers): “Mac OS X 10.13 or above, Microsoft Windows 10 or above, and the latest version of Chrome OS.”

### Disney+

Disney+ subscription, Where Disney+ is offered. Read on 2026-12-29.

- **Android TV app**, `com.disney.disneyplus`
  - Runs in: Android with Google Play. Needs: One of the Android TV models Disney+ lists, with Android 6 or later.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Nothing published was found.
  - [help.disneyplus.com](https://help.disneyplus.com/en-GB/article/disneyplus-en-ee-android-tv): “Disney+ supports a range of Android TV models and set-top boxes with Android OS 6.0 or later, including:” a list of models.
  - [ANDROID.md](../ANDROID.md): “Apps that insist on hardware protection, such as Netflix, Prime Video and Disney+, refuse to play, keep loading or drop to low quality.”
- **Website**, `https://www.disneyplus.com/`
  - Runs in: Firefox. Needs: Windows 10, macOS 11 or ChromeOS.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: Nothing published was found.
  - [help.disneyplus.com](https://help.disneyplus.com/article/disneyplus-computer-browser-requirements): Windows 10, macOS 11 or later and ChromeOS; Linux isn't mentioned.

### Prime Video

Amazon Prime or Prime Video membership. Read on 2026-12-29.

- **Android TV app**, `com.amazon.amazonvideo.livingroom`
  - Runs in: Android with Google Play. Needs: Google TV; Android TV isn't named.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Up to Ultra HD on Google TV.
  - [www.primevideo.com](https://www.primevideo.com/help?nodeId=GTAQMQBSRQKKE9FJ): Lists “Google TV/TV Streamer”, up to Ultra HD.
  - [ANDROID.md](../ANDROID.md): “Apps that insist on hardware protection, such as Netflix, Prime Video and Disney+, refuse to play, keep loading or drop to low quality.”
- **Website**, `https://www.primevideo.com/`
  - Runs in: Firefox. Needs: The latest Firefox.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: Standard definition on everything but Windows and macOS.
  - [www.primevideo.com](https://www.primevideo.com/help?nodeId=GUX9FYHU5D8LC9EJ): “Prime Video is available via a web browser on a computer running Windows, macOS, Chrome OS, or Linux.” “If you're running an operating system other than Windows or macOS, playback is restricted to standard definition.”

### Twitch

Free. Read on 2026-12-29.

- **Android TV app**, `tv.twitch.android.app`
  - Runs in: Android with Google Play. Needs: Android TV or Google TV with Google Play.
  - Takes: focus navigation, buttons, media keys.
  - Copy protection: Nothing published was found.
  - [help.twitch.tv](https://help.twitch.tv/s/article/twitch-on-tv?language=en_US): Android TV, Google TV and NVIDIA Shield through Google Play; chat is view-only.
  - [ANDROID.md](../ANDROID.md): Twitch plays normally.
- **Website**, `https://www.twitch.tv/`
  - Runs in: Firefox. Needs: One of the two latest versions of Firefox.
  - Takes: pointer, keyboard, media keys.
  - Copy protection: Nothing published was found.
  - [help.twitch.tv](https://help.twitch.tv/s/article/supported-browsers?language=en_US): The two latest versions of Chrome and Firefox; nothing about Linux.

<!-- end -->

The services' names belong to them. CatosTV shows a letter instead of their
logos and isn't connected with any of them.

## Websites as apps

**Add** on a service's page puts its website on Home. From then on it is an
app: it opens full screen, Home leaves it running, Recents brings it back or
closes it.

- **Protected video.** Films on these sites need Widevine, closed-source
  software by Google. It isn't part of CatosTV. CatosTV asks before the site is
  added, and only after **Allow** may Firefox download it from Google, for this
  one site.
- **The first start.** Firefox shows its own terms once per site. Point at
  **Continue** and press OK (on a keyboard: Tab, then Enter).
- **The remote.** Websites are made for a mouse, so the arrows move a pointer
  and OK clicks. With a Wii Remote you point with the hand: A presses, and holding A
  and moving scrolls. Play, pause and skip reach the site as media keys; what it
  does with them is up to the site.
- **Signing in.** Press the box for the name or the password, and the
  [on-screen keyboard](../MANUAL.md#the-on-screen-keyboard) opens. A real keyboard
  and the phone remote work, too. The sign-in stays on the TV, in a Firefox
  profile of its own for each site (`~/.local/share/catostv/firefox/`). CatosTV
  doesn't read it, and Firefox doesn't offer to save passwords.
- **Remove** deletes the app, that profile and its Widevine. It asks first.

Firefox tells every site the truth: that it is Firefox, on Linux.

## Why a service is blocked

Three things decide it. None of them is a missing button or a bug that CatosTV
could fix by itself.

**Certification.** Google certifies Android devices, and some services only run
on certified ones. CatosTV's Android runs in a container on any PC and isn't
certified. Registering the TV with Google
([Android guide](../ANDROID.md#google-play-certification)) lets you sign in to
Google Play. It doesn't certify the TV.

**Copy protection.** Services send good quality only to devices with Widevine
L1: keys in the hardware, put there by a manufacturer with a licence from
Google. CatosTV's Android and Firefox on Linux have software protection only.
No open-source project can add the other kind.

**The cable.** Some services want HDCP on the way to the screen, version 2.2
for Ultra HD. CatosTV never switches HDCP on: the display code of its window
system doesn't know that setting (wlroots 0.20,
[`backend/drm/properties.c`](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/0.20.0/backend/drm/properties.c)).
A 4K picture on the TV says nothing about 4K from a service.

What CatosTV doesn't do, whatever the status: pass itself off as a certified
device, another browser or another system; ship, change or take apart a
copy-protection module; get around HDCP; fetch apps from mirror sites; or call
something proven because a test licence played.

How well a service's videos are decoded depends on the graphics and the codec
the service sends. Nobody can know that beforehand, so a test record asks for
the codec, the measured resolution and the dropped frames.

## What helps instead

To watch a blocked service, connect a device it supports to another input of
the TV. The services list them on the pages linked above.

Making a blocked service work on CatosTV itself is a decision about the
product, not a change to this code. For whoever wants to make it:

- Hardware with an Android TV or Google TV that Google has certified, with
  CatosTV's interface on top. This needs an agreement with Google and a maker of
  such devices.
- A Widevine licence for CatosTV ("A license agreement is required for the use
  of Widevine products or services.",
  [Google](https://developers.google.com/widevine/drm/overview)) and hardware
  that can hold its keys. Each service still has to approve the device.
- Asking a service whether it wants to support Linux on a TV.

None of these has been started.

## Testing a service

Every real test helps, a failed one too. You need your own account and about an
hour.

1. Log in to the TV with [Debug SSH](../MANUAL.md#debug-ssh) and start a record. CatosTV fills in what
   it knows: date, computer, graphics, screen, versions.

   ```sh
   mkdir -p ~/.config/catostv/service-tests
   catostv-diag service-test netflix website > ~/.config/catostv/service-tests/netflix-website.conf
   ```

   The ways are `catostv`, `android` and `website`.

2. Go through the steps with a title that is copy-protected, and write `pass`
   or `fail` behind each:

   - `official`: the app or page came from its official channel
   - `opens`: it opens and can be used on a TV
   - `sign_in`: signing in works the way the service intends
   - `plays`: a protected title plays with steady picture and sound
   - `controls`: pause, resume, seek and leaving work
   - `subtitles`: subtitles and audio tracks can be chosen
     (or `not offered`)
   - `remote`: the Wii Remote's buttons work, and its pointer where the app takes one
   - `quality`: resolution, HDR and codec were measured, not guessed
   - `repeat`: all of it again after a clean start

3. Fill in the other lines. Some sites have a hidden panel with resolution,
   codec and dropped frames (Netflix: Ctrl+Alt+Shift+D on a keyboard; Netflix
   doesn't document it). If you can't measure something, leave it empty.

The Store shows the result on this TV right away. `catostv-diag providers
netflix` shows it too, with the steps that are still open and what was wrong
with a file it couldn't read.

To share a test, add the file to
`target-root/usr/local/share/catostv/service-tests/` in a pull request.
**It becomes public.** Write the kind of plan, never
whose. No names, addresses, passwords, links from your account or screenshots
with your profile. CatosTV refuses files with e-mail addresses or links that
carry a session, but it can't recognize everything.

## Adding a service

One entry in `PROVIDERS`
([`crates/catostv-core/src/providers/mod.rs`](../crates/catostv-core/src/providers/mod.rs))
is all it takes. The Store, the search, the apps, `catostv-diag` and this page
follow from it. An entry has:

- its ways, best first, each with the package name from Google Play or the
  official address;
- what the service itself says about devices, browsers and copy protection,
  with links, and the day you read it;
- `blocked` with a reason if that rules CatosTV out, otherwise one line worth
  knowing before.

Then write this page's list again, and add the new texts to
`locales/frag-services/zh-CN.yml` (a test names those that are missing):

```sh
UPDATE_DOCS=1 cargo test -p catostv-core --lib the_page_in_the_docs
```

There is no field for "works". Only a test record can say that.
