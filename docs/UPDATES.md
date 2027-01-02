# How CatosTV updates itself

How a TV gets a new version, why a power cut does no harm, and what the maintainer does for
it. What was tried, and how, is in [TEST-REPORT.md](TEST-REPORT.md).

## What it is like

*Settings → Updates* shows when there is a new version and what is in it. *Install* gets it
ready while you go on watching. It takes effect with the next restart: at once with *Restart
now*, or whenever the TV is next switched on.

- Your apps, sign-ins, saves, settings and Android stay as they are.
- A power cut does no harm, whenever it comes.
- If the new version doesn't start, the TV goes back to the old one by itself.
- If you don't like it, *Return to version …* brings the old one back.

## The idea

**Nothing that is running is ever changed.** The new version is put together next to the
running one, on the same disk. The next start swaps the two. Until then the old one is
untouched, and after that it is still there.

"The version" means the system's own parts:

| Part | What it is |
| --- | --- |
| `/usr`, `/opt` | All programs: Arch Linux's, CatosTV's, the graphics drivers |
| `/var/lib/pacman` | The list of what is installed |
| `/etc` | The system's settings. What you have changed there is carried over, see below |
| Kernel and start-up image | On the boot partition, for each version its own |
| A few files in the TV's home | Those CatosTV brings, such as the window manager's `rc.xml` |

Everything else belongs to you and is the same for both versions: the TV's home with all
apps' data, Android, apps from the Store, Bluetooth and its remotes, logs.

## Where a new version comes from

From this repository's [releases](https://github.com/DoperDodge/CatOSTV-Wii/releases). Next
to the ISO, a release has:

- `manifest.json`: the version, what is new, the day of the Arch Linux Archive it was tested
  with, and the package's SHA-256.
- `manifest.json.sig`: a GnuPG signature of it.
- `catostv-VERSION-COMMIT.tar.zst`: CatosTV's own programs and files.

The TV asks GitHub every 6 hours for the list of releases, and takes the highest version
that has a manifest and a signature. So a release you withdraw is no longer offered. It
sends nothing about itself.

It installs only what is **signed with this project's key**. The public half is part of
CatosTV (`/usr/share/catostv/releases.gpg`). The secret half is in the repository's secrets,
where only the release's workflow can read it. The package is checked against the signed
checksum, and Arch's packages against the signatures of Arch's packagers.

It never installs an older version, or a release of another edition of CatosTV. This
edition's versions are numbered `1.0.3.21-wii.2`: the original's version it is based on, and
then its own number.

## Step by step

1. **Look.** Find the newest release, check the signature, compare the versions.
2. **Download** CatosTV's package and the Arch packages that are newer on the release's day.
   They are kept if it is interrupted. Most come from Arch's fast mirrors, and only what
   those no longer have comes from the archive.
3. **Put together.** From here on, the *new* version's own program does the work, so a
   fault in the old one can't spoil it.
   - Overlays are laid over `/usr`, `/etc`, `/opt` and `/var/lib/pacman`, in a place only
     this program sees. The packages are installed into those. The running system notices
     nothing.
   - The result becomes a full copy of the system. Files that didn't change are hard links
     and take no space.
   - A new start-up image is made, with the small program that does the swap.
4. **Arm.** Kernel and start-up image are copied to the boot partition and read back. Last
   of all, the new version's entry in the boot menu is written. It has two tries.
5. **Swap.** At the next start, before the system itself starts, the start-up image moves
   the running version's parts aside and the new ones into their places.
6. **Prove.** When the interface has run for a minute, the new version counts as good: its
   entry is valid for ever, and the downloads are deleted. The old version stays until the
   next update has downloaded everything.

## When the power goes

| During | What happens |
| --- | --- |
| Download | It goes on by itself at the next start. What was there is kept |
| Putting together | The half-finished copy is thrown away, and it begins again |
| Arming | The entry is written last. Without it, the old version starts as always |
| The swap | Every step is a renaming, which the file system does completely or not at all. The next start sees which parts are where and goes on |
| The first start of the new version | It is tried once more. Then the boot menu takes the old version, and its start-up image swaps back |

A new version that gets stuck counts as tried, too:

| Where | What happens |
| --- | --- |
| The kernel or systemd gives up, or the start ends in the emergency shell | The computer starts again after 10 seconds, until the two tries are used up |
| The system runs, but the interface doesn't, or only without the graphics chip, for 5 minutes | The TV goes back by itself and restarts |
| Nothing moves at all | Switch the computer off and on. After the second time, the old version starts |

## Going back

*Settings → Updates → Return to version …* puts the old version on top of the boot menu and
restarts.
The swap is the same, in the other direction. Without a picture, hold Space while the
computer starts and choose the old version in the menu. The version you choose there is also
the one that starts from then on. Only a new version that still has one of its tries left
comes up once more.

Apps installed since then stay. Only CatosTV's own apps, CatTube and Catfyn, are part of a
version and go back with it.

## Settings in /etc

Both versions have their own `/etc`, because programs and their settings belong together. But
a Wi-Fi network you joined yesterday must not be gone. So CatosTV keeps a copy of `/etc` as
it was when a version's turn began. At a swap, everything that differs from that copy was
changed by you, or by a setting, and goes along:

- New, changed and deleted files are carried over.
- For accounts and passwords (`passwd`, `shadow`, `group`, `gshadow`) it goes line by line,
  since a new version may add system accounts of its own.
- What programs generate from other files (`ld.so.cache` and the like) stays with its
  version.

From a version that never ran properly nothing is carried over.

Files that CatosTV brings for the TV's home, such as `mpv.conf`, change with the version
unless you changed them. The exceptions are the window manager's `rc.xml` and the sound's
settings, which have to fit the programs: your own changes to those are replaced. The
keyboard layout always stays.

## The first time

The versions up to 1.0.3.21-wii.1 can't do any of this. They are updated with the USB
stick: write the new ISO to it, start from it, and choose *Update* instead of *Install*. It
does steps 2 to 4 for the CatosTV on the disk, and nothing is lost. Going back from there
works too. Forward again is then only possible without Settings, because the old version has
no page for it: hold Space while the computer starts and choose the newer version, or use the
stick once more.

The same way repairs a CatosTV that doesn't start any more.

## On the disk

| Where | What |
| --- | --- |
| `/var/lib/catostv/versions/NAME/` | The parts of the version that isn't running |
| `/var/lib/catostv/versions.txt` | Which version runs, which is ready, which one failed |
| `/boot/loader/entries/catostv-NUMBER+TRIES.conf` | A version's entry. The highest number is started, and one without tries left is not |
| `/boot/catostv/NAME/` | Its kernel and start-up image |
| `/etc/mkinitcpio.d/linux.preset` | Names that place, so a kernel updated by hand goes there |

Each entry names its version for the swap (`catostv.version=NAME`). The programs are
`catostv-versions` (the swap, in the start-up image), `system-update` (putting together,
proving, going back) and `update` (finding, checking, downloading), the last two in
`/usr/local/lib/catostv`. To watch one at work: `journalctl -fu catostv-update`.

## For the maintainer

### Signing

Needed once, and before the first release that TVs should be able to update *from*: a TV
trusts the key that came with its own version.

1. Run `scripts/new-release-key.sh` in a copy of the repository. With only a browser: on
   GitHub, *Code → Codespaces → Create codespace*, and type it into the terminal there.
2. It prints one long line. Put that into GitHub → Settings → Secrets and variables →
   Actions → *New repository secret*, with the name `RELEASE_KEY`. Keep a copy in a safe
   place, such as a password manager. Whoever has it can make updates for every TV, and
   without it nobody can.
3. Commit the other half, as the script says. Delete the codespace.

### Each release

1. Raise the number in `VERSION`, and write what is new into `docs/whats-new.txt`, one line
   each. The TV shows these lines.
2. Publish a release whose tag is `v` and the same number, for example `v1.0.3.21-wii.2`.

The workflow builds the ISO and the update from the same programs, signs, checks the
signature with the public half in the repository, and attaches everything. If the key is
missing or the tag doesn't fit, it attaches only the ISO, and its run fails and says why.

## Why this way

- **Changing the running system**, as the original's updater does, is simpler. But a power
  cut in the middle can leave a TV that doesn't start, and there is no way back.
- **Two system partitions** or **one file with the whole system** would be the textbook
  solution. The TVs that exist have a single partition, and GitHub takes no files above
  2 GB.
- **Snapshots** need another file system than the ext4 of the TVs that exist.

Limits:

- It needs space: about twice the size of the packages that change, a few GB at most. It
  checks before it starts.
- The signature is as safe as the GitHub account behind it: whoever can change the workflow
  can use the key.
- Whether the picture is right, no program can tell. If a new version starts but the screen
  stays black, going back takes the boot menu.
- What you install with `pacman` by hand between *ready* and the restart isn't in the new
  version. CatosTV's own pages refuse it for that time.
- Files that didn't change are shared by both versions. A program that writes *into* a file
  of `/usr`, instead of replacing it, changes it for both. Arch's programs don't do that.
