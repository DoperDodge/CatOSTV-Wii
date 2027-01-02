"""What target-root/usr/local/lib/catostv/system-update does with the boot menu
and the versions on a disk. Needs no root. `cargo test` runs this
(versions.rs); by hand: python3 -I -B crates/catostv-core/tests/system-update.py"""
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import os
import subprocess
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = f"{HERE}/../../../target-root/usr/local/lib/catostv/system-update"
OLD, NEW = "1.0", "1.1-abc"


def load():
    loader = importlib.machinery.SourceFileLoader("system_update", SCRIPT)
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader("system_update", loader))
    loader.exec_module(module)
    return module


class Tv(unittest.TestCase):
    """A disk with version 1.0 from the installation and 1.1 next to it."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix="catostv-test-")
        self.addCleanup(self.dir.cleanup)
        self.u = load()
        self.u.STATE = self.dir.name + "/state"
        self.u.LOCK = self.dir.name + "/lock"
        self.u.WANTED = self.dir.name + "/wanted"
        self.ran = []
        self.u.subprocess = types.SimpleNamespace(run=self.run_command)
        self.disk = self.u.Disk(self.dir.name)
        for path, text in {
            "boot/vmlinuz-linux": "old", "boot/initramfs-linux.img": "old",
            "boot/catostv/1.1-abc/linux": "new", "boot/catostv/1.1-abc/initrd": "new",
            "boot/loader/loader.conf": "timeout 0\n",
            "boot/loader/entries/catostv.conf":
                "title   CatosTV\nlinux   /vmlinuz-linux\ninitrd  /initramfs-linux.img\n"
                "options root=UUID=1 rw splash catostv.version=1.0\nsort-key catostv\nversion 0\n",
            "boot/loader/entries/other.conf": "title Other\nlinux /other/linux\n",
            "boot/other/linux": "other",
            "var/lib/catostv/versions/running": "1.0\n",
            "var/lib/catostv/versions/1.0/version": "1.0\n",
            "var/lib/catostv/versions/1.0/good": "",
            "var/lib/catostv/versions/1.0/settled": "",
            "var/lib/catostv/versions/1.1-abc/version": "1.1\n",
            "var/lib/catostv/versions/1.1-abc/usr/bin/tv": "new",
        }.items():
            self.put(path, text)

    def run_command(self, cmd, **_):
        self.ran.append(cmd[0].rsplit("/", 1)[-1] + "".join(f" {a}" for a in cmd[1:]))
        return types.SimpleNamespace(returncode=0, stdout="")

    def put(self, path, text):
        path = f"{self.dir.name}/{path}"
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)

    def has(self, path):
        return os.path.lexists(f"{self.dir.name}/{path}")

    def new_entry(self, mark):
        self.put(f"boot/loader/entries/catostv-1{mark}.conf",
                 "title CatosTV 1.1\nsort-key catostv\nversion 1\nlinux /catostv/1.1-abc/linux\n"
                 "initrd /catostv/1.1-abc/initrd\noptions root=UUID=1 rw splash catostv.version=1.1-abc\n")

    def menu(self):
        return [os.path.basename(e.path) for e in self.disk.entries()]

    def told(self):
        return dict(line.split(" = ") for line in self.u.read(self.disk.told).splitlines())

    def begin(self, version, interface=True):
        """This version has started, with its program for that."""
        self.put("var/lib/catostv/versions/running", version + "\n")
        self.u.interface_runs = lambda: interface
        with contextlib.redirect_stdout(io.StringIO()):
            self.u.start(self.disk)


class Menu(Tv):
    def test_the_new_one_goes_on_top_with_its_tries(self):
        self.disk.put_on_top(NEW, "/catostv/1.1-abc/linux", "/catostv/1.1-abc/initrd",
                             self.disk.entry_of(OLD).options, 2)
        self.assertEqual(self.menu(), ["catostv.conf", "catostv-1+2.conf"])
        e = self.disk.entry_of(NEW)
        self.assertEqual((e.number, e.tries, e.version), (1, 2, NEW))
        self.assertEqual(e.options, ["root=UUID=1", "rw", "splash"])
        self.assertEqual(e.field("version"), ["1"])
        self.assertEqual(e.field("title"), ["CatosTV 1.1"])

    def test_a_fixed_default_goes(self):
        self.put("boot/loader/loader.conf", "default catostv.conf\ntimeout 0\neditor no\n")
        self.disk.no_fixed_default()
        self.assertEqual(self.u.read(f"{self.dir.name}/boot/loader/loader.conf"), "timeout 0\neditor no")

    def test_a_system_from_before_there_were_versions(self):
        self.put("boot/loader/entries/catostv.conf",
                 "title   CatosTV\nlinux   /vmlinuz-linux\ninitrd  /initramfs-linux.img\n"
                 "options root=UUID=1 rw splash\n")
        self.put("work/boot/before", "knows how to swap")
        self.assertIsNone(self.disk.entry_of(OLD))
        e = self.u.first_entry(self.disk, self.dir.name + "/work", OLD)
        self.assertEqual((e.version, e.number, e.field("version")), (OLD, 0, ["0"]))
        self.assertEqual(e.field("linux"), ["/vmlinuz-linux"])
        self.assertEqual(self.u.read(self.dir.name + "/boot/initramfs-linux.img"), "knows how to swap")

    def test_only_what_nobody_else_needs_is_deleted(self):
        self.new_entry("")
        self.put("boot/loader/entries/other.conf", "title Other\nlinux /vmlinuz-linux\n")
        self.put("var/lib/catostv/versions/running", NEW)
        self.disk.forget(OLD)
        self.assertEqual(self.menu(), ["catostv-1.conf"])
        self.assertTrue(self.has("boot/vmlinuz-linux") and self.has("boot/other/linux"))
        self.assertFalse(self.has("boot/initramfs-linux.img"))
        self.assertFalse(self.has("var/lib/catostv/versions/1.0"))
        self.assertTrue(self.has("boot/catostv/1.1-abc/initrd"))


class Proof(Tv):
    """Whether the interface runs, by a made-up clock."""

    def runs(self, pid, mark=lambda now: False):
        """`pid(now)`: the interface's process; `mark(now)`: drawn without the
        graphics card. What comes out, and after how long."""
        u, now = self.u, [0]
        u.time = type("Time", (), {
            "monotonic": lambda: now[0], "sleep": lambda s: now.__setitem__(0, now[0] + s)})
        u.read = lambda path, default="": "catostv-shell"
        u.glob = type("Glob", (), {"glob": lambda pattern: (
            [f"/proc/{pid(now[0])}/comm"] if pattern.startswith("/proc") and pid(now[0])
            else ["mark"] if pattern.startswith("/run/user") and mark(now[0]) else [])})
        return u.interface_runs(), now[0]

    def test_a_minute_of_the_same_process(self):
        self.assertEqual(self.runs(lambda _: 7), (True, 60))
        self.assertEqual(self.runs(lambda now: now > 99 and 7), (True, 160))
        self.assertEqual(self.runs(lambda _: None)[0], False)
        self.assertEqual(self.runs(lambda now: 7 + now // 20)[0], False, "crashes again and again")

    def test_a_picture_without_the_graphics_card_is_no_proof(self):
        self.assertEqual(self.runs(lambda _: 7, lambda now: now > 20), (False, 300))


class Starting(Tv):
    def test_a_new_version_proves_itself(self):
        self.new_entry("+1-1")
        self.begin(NEW)
        self.assertEqual(self.menu(), ["catostv.conf", "catostv-1.conf"])
        self.assertTrue(self.disk.is_good(NEW))
        self.assertEqual(self.told(), {"running": "1.1", "other": "1.0"})
        self.assertEqual(self.ran, ["post-install"])
        self.assertTrue(self.has("var/lib/catostv/versions/1.0/good"), "the way back is kept")
        # Once in its turn.
        self.ran.clear()
        self.begin(NEW)
        self.assertEqual(self.ran, [])

    def test_without_an_interface_the_tv_goes_back(self):
        self.new_entry("+1-1")
        self.begin(NEW, interface=False)
        self.assertEqual(self.menu(), ["catostv-2.conf"])
        self.assertEqual(self.disk.entry_of(OLD).field("linux"), ["/vmlinuz-linux"])
        self.assertEqual(self.ran, ["post-install", "systemctl reboot"])
        self.begin(OLD)
        self.assertEqual(self.told(), {"running": "1.0", "failed": "1.1"})
        self.assertFalse(self.has("var/lib/catostv/versions/1.1-abc"))
        self.assertFalse(self.has("boot/catostv/1.1-abc"))
        self.assertTrue(self.has("boot/vmlinuz-linux"))

    def test_switched_off_too_early_says_nothing(self):
        self.new_entry("+1-1")
        self.begin(NEW, interface=None)
        self.assertEqual(self.menu(), ["catostv.conf", "catostv-1+1-1.conf"])
        self.assertFalse(self.disk.is_good(NEW))
        self.assertNotIn("systemctl reboot", self.ran)

    def test_the_boot_menu_gave_up_on_it(self):
        self.new_entry("+0-2")
        self.begin(OLD)
        self.assertEqual(self.menu(), ["catostv.conf"])
        self.assertEqual(self.told(), {"running": "1.0", "failed": "1.1"})
        self.assertFalse(self.has("var/lib/catostv/versions/1.1-abc"))
        # Told until something else is said.
        self.begin(OLD)
        self.assertEqual(self.told()["failed"], "1.1")

    def test_one_that_waits_is_left_alone(self):
        self.new_entry("+2")
        self.begin(OLD)
        self.assertEqual(self.told(), {"running": "1.0", "ready": "1.1"})
        self.assertTrue(self.has("var/lib/catostv/versions/1.1-abc/usr/bin/tv"))

    def test_the_one_picked_in_the_boot_menu_stays(self):
        self.new_entry("")
        self.put("var/lib/catostv/versions/1.1-abc/good", "")
        for picked in (OLD, NEW):
            self.begin(picked)
            menu = self.menu()
            self.assertEqual(self.disk.entries()[-1].version, picked)
            self.assertEqual(len(menu), 2)
            self.assertEqual(self.disk.entry_of(picked).options, ["root=UUID=1", "rw", "splash"])
            self.assertEqual(self.told()["other"], "1.1" if picked == OLD else "1.0")
            self.begin(picked)
            self.assertEqual(self.menu(), menu, "once is enough")

    def test_a_new_one_keeps_its_tries_when_the_old_one_is_picked(self):
        self.new_entry("+1-1")
        self.begin(OLD)
        self.assertEqual(self.menu(), ["catostv.conf", "catostv-1+1-1.conf"])

    def test_an_interrupted_update_goes_on(self):
        self.put("wanted", "1")
        self.put("var/lib/catostv/versions/.half/usr/x", "")
        self.begin(OLD)
        self.assertFalse(self.has("var/lib/catostv/versions/.half"))
        self.assertEqual(self.ran, ["systemctl start --no-block catostv-update.service"])

    def test_one_from_before_there_were_versions_is_left_alone(self):
        os.remove(self.dir.name + "/var/lib/catostv/versions/running")
        self.u.start(self.disk)
        self.assertEqual(self.ran, [])
        self.assertFalse(self.has("var/lib/catostv/versions.txt"))


class Back(Tv):
    def test_back_and_forth(self):
        self.new_entry("")
        self.put("var/lib/catostv/versions/1.1-abc/good", "")
        self.put("var/lib/catostv/versions/running", NEW)
        self.u.back(self.disk)
        self.assertEqual(self.menu(), ["catostv-1.conf", "catostv-2.conf"])
        self.assertEqual(self.disk.entry_of(OLD).number, 2)
        self.assertEqual(self.disk.entry_of(OLD).options, ["root=UUID=1", "rw", "splash"])
        self.begin(OLD)
        self.assertEqual(self.told(), {"running": "1.0", "other": "1.1"})
        self.u.back(self.disk)
        self.assertEqual(self.menu(), ["catostv-2.conf", "catostv-3.conf"])
        self.assertEqual(self.disk.entry_of(NEW).number, 3)

    def test_not_to_one_that_never_ran_or_has_no_kernel(self):
        self.new_entry("+2")
        with self.assertRaises(self.u.Failed):
            self.u.back(self.disk)
        self.put("var/lib/catostv/versions/1.1-abc/good", "")
        os.remove(self.dir.name + "/boot/catostv/1.1-abc/linux")
        with self.assertRaises(self.u.Failed):
            self.u.back(self.disk)
        self.assertEqual(self.menu(), ["catostv.conf", "catostv-1+2.conf"])


class Files(Tv):
    def test_the_programs_of_a_version_can_be_run(self):
        self.u.NEW = self.dir.name + "/new"
        programs = ["usr/local/bin/cattube", "usr/local/lib/catostv/post-install",
                    "opt/catostv/dolphin/bin/dolphin-emu"]
        for path in [*programs, "opt/catostv/dolphin/SOURCE", "bin/catostv-shell",
                     "root/usr/share/catostv/files.txt"]:
            inside = path.startswith(("bin/", "root/"))
            self.put(f"stage/{path}" if inside else f"stage/root/{path}", "")
        os.makedirs(f"{self.u.NEW}/usr/local/bin")
        self.u.subprocess, self.u.chroot = subprocess, lambda *_: None
        self.u.files(self.dir.name + "/stage")
        for path in [*programs, "usr/local/bin/catostv-shell"]:
            self.assertTrue(os.access(f"{self.u.NEW}/{path}", os.X_OK), path)
        self.assertFalse(os.access(f"{self.u.NEW}/opt/catostv/dolphin/SOURCE", os.X_OK))

    def test_what_you_changed_in_the_home_stays(self):
        brought = {".config/labwc/rc.xml": "2", ".config/labwc/environment": "2",
                   ".config/mpv/mpv.conf": "2", ".config/mpv/input.conf": "2",
                   ".config/mako/config": "2", ".config/catostv/apps.toml": "2"}
        for path, text in brought.items():
            self.put(f"stage/root/home/catostv/{path}", text)
        for path, text in {".config/labwc/rc.xml": "changed", ".config/labwc/environment": "1",
                           ".config/mpv/mpv.conf": "1", ".config/mpv/input.conf": "changed",
                           ".config/mako/config": "2"}.items():
            self.put(f"home/catostv/{path}", text)
        one = hashlib.sha256(b"1").hexdigest()
        self.put("stage/root/usr/share/catostv/home.sha256",
                 f"{one}  .config/mpv/mpv.conf\n{one}  .config/mako/config\n")
        self.put("etc/passwd", f"root:x:0:0:::\ncatostv:x:{os.getuid()}:{os.getgid()}:::\n")
        with contextlib.redirect_stdout(io.StringIO()) as said:
            self.u.home_files(self.disk, self.dir.name + "/stage", self.dir.name + "/half")
        half = self.dir.name + "/half/home/home/catostv"
        found = {os.path.relpath(f"{d}/{n}", half) for d, _, names in os.walk(half) for n in names}
        # One that goes with the programs, an unchanged one, and one that wasn't there.
        self.assertEqual(found, {".config/labwc/rc.xml", ".config/mpv/mpv.conf",
                                 ".config/catostv/apps.toml"})
        self.assertIn("input.conf was changed here and stays", said.getvalue())


if __name__ == "__main__":
    unittest.main()
