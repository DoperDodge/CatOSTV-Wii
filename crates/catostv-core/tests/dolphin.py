"""target-root/usr/local/bin/catostv-dolphin in a made-up home. `cargo test`
runs this (lib.rs); by hand:
python3 -I -B crates/catostv-core/tests/dolphin.py"""
import contextlib
import importlib.machinery
import importlib.util
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = f"{HERE}/../../../target-root/usr/local/bin/catostv-dolphin"
OLD = ".var/app/org.DolphinEmu.dolphin-emu"


class Cut(Exception):
    """The power goes."""


class Dolphin(unittest.TestCase):
    def setUp(self):
        loader = importlib.machinery.SourceFileLoader("catostv_dolphin", SCRIPT)
        spec = importlib.util.spec_from_loader("catostv_dolphin", loader)
        self.d = d = importlib.util.module_from_spec(spec)
        loader.exec_module(d)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = d.HOME = Path(tmp.name)
        d.SHARE, d.CONFIG = self.home / ".local/share", self.home / ".config"
        d.STATE, d.RUNTIME = self.home / ".local/state/catostv", self.home / "run"
        d.GAMES, d.RESERVE = self.home / "Games", 0
        d.STATE.mkdir(parents=True)
        d.RUNTIME.mkdir()
        d.PROGRAM = str(self.home / "dolphin-emu")
        Path(d.PROGRAM).touch(0o755)
        d.log = lambda _: None
        self.ran, self.running, self.documents = [], "", ""
        d.subprocess = type("Run", (), {
            "run": self.run_, "DEVNULL": None, "TimeoutExpired": subprocess.TimeoutExpired,
            "SubprocessError": subprocess.SubprocessError})
        d.os = type("Os", (), {**vars(os), "sync": lambda: None, "fsync": lambda _: None,
                               "execve": lambda *a: self.ran.append(("start", a)),
                               "execvp": lambda *a: self.ran.append(("start", a))})

    def run_(self, args, **_):
        self.ran.append(args)
        out = {"ps": self.running, "documents": self.documents}.get(" ".join(args[1:2]), "")
        if "uninstall" in args:
            os.rename(self.home / ".local/share/flatpak/app/org.DolphinEmu.dolphin-emu",
                      self.home / "gone")
        return subprocess.CompletedProcess(args, 0, out, "")

    def file(self, path, text):
        path = self.home / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def read(self, path):
        return (self.home / path).read_text()

    def from_the_store(self):
        self.file(".local/share/flatpak/app/org.DolphinEmu.dolphin-emu/current", "")
        self.file(f"{OLD}/data/dolphin-emu/Wii/title/00010000/save.bin", "a save")
        self.file(f"{OLD}/data/dolphin-emu/GC/MemoryCardA.USA.raw", "a card")
        self.file(f"{OLD}/config/dolphin-emu/Dolphin.ini",
                  "[General]\nISOPaths = 2\nISOPath0 = /run/user/1000/doc/zis6wCuELTgOnFpf0gGJ7A/Wii games\n"
                  f"ISOPath1 = /media/stick\nNANDRootPath = {self.home}/{OLD}/data/dolphin-emu/Wii\n"
                  "[Display]\nFullscreen = False\n[Core]\nGFXBackend = Vulkan\n[DSP]\nBackend = Pulse\n")
        self.file(f"{OLD}/config/dolphin-emu/WiimoteNew.ini",
                  "[Wiimote1]\nSource = 1\nButtons/A = `Click 0`\n")
        self.documents = f"zis6wCuELTgOnFpf0gGJ7A\t{self.home}/Downloads/Wii games\n"

    def calls(self, word):
        return [a for a in self.ran if word in a]

    def test_the_first_start_is_set_up_for_a_tv(self):
        d = self.d
        d.main([])
        ini = d.ini(d.CONFIG / "dolphin-emu/Dolphin.ini")
        self.assertEqual(ini["Interface"]["ConfirmStop"], "False")
        self.assertEqual(ini["General"]["ISOPath0"], str(d.GAMES))
        self.assertTrue(self.d.GAMES.is_dir())
        remotes = d.ini(d.CONFIG / "dolphin-emu/WiimoteNew.ini")
        self.assertEqual([remotes[f"Wiimote{n}"]["Source"] for n in range(1, 5)], ["2"] * 4)
        pads = d.ini(d.CONFIG / "dolphin-emu/GCPadNew.ini")
        self.assertEqual(pads["GCPad2"]["Device"], "evdev/1/CatosTV Wii gamepad")
        (_, (program, args, env)), = self.calls("start")
        self.assertEqual((program, args[0]), (d.PROGRAM, d.PROGRAM))
        for option in ("Display.Fullscreen=True", "Display.RenderToMain=False", "Interface.PauseOnFocusLost=True"):
            self.assertIn(f"Dolphin.{option}", args)
        self.assertEqual(env["QT_SCALE_FACTOR"], "1.0")

    def test_what_the_user_changes_stays(self):
        d = self.d
        d.main([])
        file = d.CONFIG / "dolphin-emu/Dolphin.ini"
        file.write_text("[Display]\nFullscreen = False\n")
        d.main([])
        self.assertEqual(file.read_text(), "[Display]\nFullscreen = False\n")

    def test_the_sensor_bar_is_where_the_settings_say(self):
        self.assertEqual(self.d.sensor_bar(), {})
        for where, number in (("above", "1"), ("below", "0")):
            self.file(".config/catostv/wiimote.conf", f"[pointer]\nbar = {where}\n")
            self.assertEqual(self.d.sensor_bar(), {"SYSCONF.BT.BAR": number})

    def test_a_tv_without_vulkan_shows_its_games_too(self):
        code = 1
        self.d.subprocess.run = lambda *_, **__: subprocess.CompletedProcess([], code, "", "")
        self.assertEqual(self.d.graphics(), {"Dolphin.Core.GFXBackend": "OGL"})
        self.file(".config/dolphin-emu/Dolphin.ini", "[Core]\nGFXBackend = Vulkan\n")
        self.assertEqual(self.d.graphics(), {}, "the user's choice")
        self.file(".config/dolphin-emu/Dolphin.ini", "[Core]\nGFXBackend =\n")
        code = 0
        self.assertEqual(self.d.graphics(), {})
        compile(self.d.VULKAN, "VULKAN", "exec")

    def test_the_menu_grows_with_the_tv(self):
        for size, scale, factor in (("1280x720", 1, 1.0), ("1920x1080", 1, 1.5),
                                    ("3840x2160", 1, 3.0), ("3840x2160", 2, 1.5)):
            out = (f"HDMI-A-1 \"A TV\"\n  Modes:\n    640x480 px, 60.000000 Hz\n"
                   f"    {size} px, 60.000000 Hz (preferred, current)\n  Scale: {scale}.000000\n")
            self.d.subprocess.run = lambda *_, out=out, **__: subprocess.CompletedProcess([], 0, out, "")
            self.assertEqual(self.d.size(), factor, size)

    def test_everything_moves_and_then_the_old_one_goes(self):
        self.from_the_store()
        self.d.main(["--move"])
        share, config = ".local/share/dolphin-emu", ".config/dolphin-emu"
        self.assertEqual(self.read(f"{share}/Wii/title/00010000/save.bin"), "a save")
        self.assertEqual(self.read(f"{share}/GC/MemoryCardA.USA.raw"), "a card")
        ini = self.d.ini(self.home / config / "Dolphin.ini")
        self.assertEqual(ini["General"]["ISOPath0"], f"{self.home}/Downloads/Wii games")
        self.assertEqual(ini["General"]["ISOPath1"], "/media/stick")
        # The one that the empty list speaks of.
        self.assertEqual(ini["General"]["ISOPath2"], str(self.d.GAMES))
        self.assertEqual(ini["General"]["ISOPaths"], "3")
        self.assertTrue(self.d.GAMES.is_dir())
        self.assertEqual(ini["General"]["NANDRootPath"], f"{self.home}/{share}/Wii")
        # Own choices stay, but the remotes are the real ones now.
        self.assertEqual(ini["Display"]["Fullscreen"], "False")
        self.assertEqual(ini["Core"]["GFXBackend"], "Vulkan")
        # An output that the new one doesn't know would be silence.
        self.assertEqual(ini["DSP"]["Backend"], "Cubeb")
        self.assertEqual(self.d.ini(self.home / config / "WiimoteNew.ini")["Wiimote1"]["Source"], "2")
        # The old saves are still there, the old program isn't.
        self.assertEqual(self.read(f"{OLD}/data/dolphin-emu/GC/MemoryCardA.USA.raw"), "a card")
        self.assertEqual(len(self.calls("uninstall")), 1)
        self.assertEqual(self.calls("start"), [])
        # Once.
        self.d.main(["--move"])
        self.assertEqual(len(self.calls("uninstall")), 1)

    def test_a_tv_without_the_new_one_keeps_the_old_one(self):
        # scripts/deploy.sh brings CatosTV's own files, and no Dolphin.
        d = self.d
        self.from_the_store()
        Path(d.PROGRAM).unlink()
        self.assertEqual(d.main(["--move"]), 0)
        self.assertEqual(self.ran, [])
        self.assertFalse((d.SHARE / "dolphin-emu").exists())
        d.main(["/a game.iso"])
        (_, (_, args)), = self.calls("start")
        self.assertEqual(args, ["flatpak", "run", d.STORE_APP, "-e", "/a game.iso"])
        # And with neither of them it says so.
        (self.home / ".local/share/flatpak").rename(self.home / "gone")
        self.ran.clear()
        self.assertEqual(d.main([]), 1)
        self.assertEqual([a[0] for a in self.ran], ["notify-send"])

    def test_it_waits_while_the_old_one_runs(self):
        self.from_the_store()
        self.running = "org.DolphinEmu.dolphin-emu\n"
        self.d.main(["--move"])
        self.assertEqual(self.calls("uninstall"), [])
        self.assertFalse((self.home / ".local/share/dolphin-emu").exists())
        # Started now, it would have no saves: it says what to do instead.
        self.assertEqual(self.calls("notify-send"), [])
        self.assertEqual(self.d.main([]), 1)
        self.assertEqual(self.calls("start"), [])
        self.assertEqual(self.calls("notify-send")[0][-2:], list(self.d.NOTES["runs"]))
        self.file(".config/catostv/ui.conf", "lang = zh-CN\n")
        self.d.main([])
        self.assertEqual(self.calls("notify-send")[1][-2:], list(self.d.NOTES_ZH["runs"]))
        self.assertEqual(self.d.NOTES.keys(), self.d.NOTES_ZH.keys())
        self.running = ""
        self.d.main([])
        self.assertEqual(len(self.calls("start")), 1)

    def test_saves_of_the_new_one_are_never_replaced(self):
        self.from_the_store()
        self.file(".local/share/dolphin-emu/GC/MemoryCardA.USA.raw", "a newer card")
        self.d.main(["--move"])
        self.assertEqual(self.read(".local/share/dolphin-emu/GC/MemoryCardA.USA.raw"), "a newer card")
        self.assertEqual(self.calls("uninstall"), [])

    def test_a_copy_with_a_fault_removes_nothing(self):
        self.from_the_store()
        real = self.d.shutil.copytree

        def bad(old, new, **how):
            real(old, new, **how)
            for card in Path(new).rglob("*.raw"):
                card.write_text("a cArd")
        self.d.shutil = type("Sh", (), {**vars(self.d.shutil), "copytree": bad})
        self.d.main(["--move"])
        self.assertEqual(self.calls("uninstall"), [])
        self.assertFalse((self.home / ".local/share/dolphin-emu").exists())

    def test_a_full_disk_removes_nothing(self):
        self.from_the_store()
        self.d.RESERVE = 1 << 60
        self.d.main(["--move"])
        self.assertEqual(self.calls("uninstall"), [])
        self.assertFalse((self.home / ".local/share/dolphin-emu.moving").exists())

    def test_cut_off_anywhere_it_goes_on_later(self):
        """The power goes at every step in turn: nothing is lost, and the next
        start finishes it."""
        for step in range(1, 60):
            with self.subTest(step=step):
                self.setUp()
                self.from_the_store()
                left = [step]

                def maybe(real, left=left):
                    def call(*a, **k):
                        left[0] -= 1
                        if left[0] == 0:
                            raise Cut
                        return real(*a, **k)
                    return call
                d = self.d
                plain = (d.os, d.write, d.copy, d.subprocess.run)
                d.write, d.copy = maybe(d.write), maybe(d.copy)
                d.subprocess.run = maybe(d.subprocess.run)
                d.os.sync = maybe(d.os.sync)
                rename = Path.rename
                Path.rename = maybe(rename)
                try:
                    with contextlib.suppress(Cut):
                        d.main(["--move"])
                finally:
                    Path.rename = rename
                finished = left[0] > 0
                d.os, d.write, d.copy, d.subprocess.run = plain
                d.os.sync = lambda: None
                d.main(["--move"])
                self.assertEqual(self.read(".local/share/dolphin-emu/GC/MemoryCardA.USA.raw"), "a card")
                ini = d.ini(d.CONFIG / "dolphin-emu/Dolphin.ini")
                self.assertEqual(ini["General"]["ISOPath0"], f"{self.home}/Downloads/Wii games")
                self.assertTrue((self.home / "gone").exists())
                self.assertFalse((d.STATE / "dolphin-copied").exists())
                if finished:
                    return
        self.fail("more steps than expected")


if __name__ == "__main__":
    with contextlib.redirect_stdout(io.StringIO()):
        unittest.main()
