# CatosTV's Dolphin

CatosTV comes with [Dolphin](https://dolphin-emu.org), the emulator for GameCube and Wii
games, as a build of its own. It is the release named in [dolphin.lock](dolphin.lock) with
the changes in [patches](patches), and nothing else. It is **not** made or supported by the
Dolphin project: what goes wrong with it belongs in this repository's issues, not theirs.

There are no games in CatosTV, and no files of Nintendo's. Dolphin plays copies of discs
that you own.

## What is different

| Patch | What it does |
|---|---|
| [0001](patches/0001-wii-remotes-from-catostv.patch) | Dolphin doesn't look for Wii Remotes itself. It takes the ones that CatosTV lends it, in the order of the players, and leaves those alone that move through the menus. |
| [0002](patches/0002-tell-catostv-which-game-runs.patch) | It says which game runs in `$XDG_RUNTIME_DIR/catostv-game`, and ends that game when it gets the signal `SIGUSR1`. |
| [0003](patches/0003-one-press-starts-a-game.patch) | One press starts a game instead of a double click. One game is always chosen, and the arrow keys go to the games as soon as there are some, also after the search. With an empty list Enter chooses a folder. |

They touch how Dolphin works with the computer it runs on, never how it behaves as a
console. Dolphin's rules leave that to people, and these patches were written with an AI
agent, so they are not offered to the Dolphin project either.

How the remotes get from the menus into a game and back is in
[docs/WII-REMOTE-ARCHITECTURE.md](../docs/WII-REMOTE-ARCHITECTURE.md).

## Building it

`scripts/build-iso.sh` and `scripts/make-update.sh` do it by themselves. Alone, on Arch Linux:

```bash
sudo pacman -S --needed $(./scripts/build-dolphin.sh --packages)
```

```bash
./scripts/build-dolphin.sh /tmp/dolphin-root
```

The first time takes half an hour or more. The result is kept in `~/.cache/catostv-build`
until the recipe or a library changes.

## Licence

Dolphin is free software under the
[GNU General Public License, version 2 or later](https://github.com/dolphin-emu/dolphin/blob/master/COPYING);
parts of it have other free licences. The patches have the same licence as Dolphin, not
the MIT licence of the rest of this repository.

The source of every build that CatosTV hands out is the Dolphin release in `dolphin.lock`, at the
commit named there, together with this folder and `scripts/build-dolphin.sh`, as they are at the tag of the
CatosTV release. On a TV, `/opt/catostv/dolphin/SOURCE` names both, and the licences are
in `/opt/catostv/dolphin/licenses`.
