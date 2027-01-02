# How CatosTV updates itself

This is the design, written before the code. Where the finished program differs, this page
is changed with it.

## What it is like

*Settings → Updates* shows when there is a new version and what is in it. *Install* gets it
ready while you go on watching. It takes effect with the next restart: at once with *Restart
now*, or whenever the TV is next switched on.

- Your apps, sign-ins, saves, settings and Android stay as they are.
- A power cut does no harm, whenever it comes.
- If the new version doesn't start, the TV goes back to the old one by itself.
- If you don't like it, *Go back to version …* returns to the old one.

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

The TV asks GitHub every 6 hours for the list of releases. It sends nothing about itself.

It installs only what is **signed with this project's key**. The public half is part of
CatosTV (`/usr/share/catostv/releases.gpg`). The secret half is in the repository's secrets,
where only the release's workflow can read it. The package is checked against the signed
checksum, and Arch's packages against the signatures of Arch's packagers.

It never installs an older version, or a release of another edition of CatosTV.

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
   next update.

## When the power goes

| During | What happens |
| --- | --- |
| Download | It goes on by itself at the next start. What was there is kept |
| Putting together | The half-finished copy is thrown away, and it begins again |
| Arming | The entry is written last. Without it, the old version starts as always |
| The swap | Every step is a renaming, which the file system does completely or not at all. The next start sees which parts are where and goes on |
| The first start of the new version | It is tried once more. Then the boot menu takes the old version, and its start-up image swaps back |

## Going back

*Settings → Updates → Go back* writes a boot menu entry for the old version and restarts.
The swap is the same, in the other direction. Without a picture, hold Space while the
computer starts and choose the old version in the menu.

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

## The first time

The versions up to 1.0.3.21-wii.1 can't do any of this. They are updated with the USB
stick: write the new ISO to it, start from it, and choose *Update* instead of *Install*. It
does steps 2 to 4 for the CatosTV on the disk, and nothing is lost. Going back from there
works too.

The same way repairs a CatosTV that doesn't start any more.

## For the maintainer

**Once:** make the key with `scripts/new-release-key.sh`. It writes the public half into the
repository and tells you where to put the secret half: GitHub → Settings → Secrets and
variables → Actions, as `RELEASE_KEY`. Keep a copy of the secret half in a safe place.
Whoever has it can make updates for every TV, and without it nobody can.

**For each release:** raise the number in `VERSION`, write what is new into
`docs/whats-new.txt` (one line each, shown on the TV), and publish a release. The workflow
builds the ISO and the update from the same programs, signs, checks the signature with the
public key in the repository, and attaches everything. Without the secret, it attaches only
the ISO and says so.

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
