"""target-root/usr/local/lib/catostv/wii-lend with a pretend kernel. Needs no
root. `cargo test` runs this (lib.rs); by hand:
python3 -I -B crates/catostv-core/tests/wii-lend.py"""
import contextlib
import importlib.machinery
import importlib.util
import io
import os
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = f"{HERE}/../../../target-root/usr/local/lib/catostv/wii-lend"
A, B, KEYS = "0005:057E:0306.0004", "0005:057E:0330.000A", "0003:046D:C31C.0001"


class Lending(unittest.TestCase):
    def setUp(self):
        loader = importlib.machinery.SourceFileLoader("wii_lend", SCRIPT)
        spec = importlib.util.spec_from_loader("wii_lend", loader)
        self.w = importlib.util.module_from_spec(spec)
        loader.exec_module(self.w)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.w.HID = f"{self.tmp.name}/hid"
        self.w.SPECIAL = f"{self.tmp.name}/special"
        self.w.LOCK = f"{self.tmp.name}/lock"
        self.w.LOOK = 0.05
        self.w.signal = type("None", (), {"signal": lambda *_: None, "SIGTERM": 0, "SIG_IGN": 0})
        self.w.subprocess = type("None", (), {"run": lambda *_: None})
        self.plain(self.w.SPECIAL, "0\n")
        for name, driver in ((A, "wiimote"), (B, "wiimote"), (KEYS, "hid-generic")):
            os.makedirs(f"{self.w.HID}/devices/{name}")
            self.give(name, driver)
        self.refuses = set()
        self.plain, self.w.put = self.w.put, self.put

    @staticmethod
    def plain(path, text):
        with open(path, "w") as f:
            f.write(text)

    def give(self, name, driver):
        os.symlink(f"../../drivers/{driver}", f"{self.w.HID}/devices/{name}/driver")

    def put(self, path, text):
        """What the kernel does with it."""
        if path == self.w.SPECIAL:
            self.plain(path, text)
            return
        driver, what = path.split("/")[-2:]
        link = f"{self.w.HID}/devices/{text}/driver"
        if what == "unbind":
            self.assertEqual(self.w.driver(text), driver)
            os.unlink(link)
            return
        # The general driver leaves it to the special one, unless it may not.
        with open(self.w.SPECIAL) as f:
            special = f.read().strip() == "0"
        if (driver == "hid-generic") == special or driver in self.refuses:
            raise OSError(19, "No such device")
        self.give(text, driver)

    def run_with(self, lines, meanwhile=lambda: None):
        """Everything it says, and who has each remote before it ends."""
        r, w = os.pipe()
        os.write(w, lines.encode())
        seen = {}
        names = self.w.names

        def until_done(connection):
            got = names(connection)
            for n in lines.splitlines():
                if n:
                    yield next(got)
            yield next(got)
            meanwhile()
            yield next(got)
            seen.update({n: self.w.driver(n) for n in (A, B, KEYS)})
            os.close(w)
            yield from got

        self.w.names = until_done
        self.w.sys = type("Sys", (), {"stdin": open(r, "rb"), "stderr": io.StringIO(), "exit": None})
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            self.w.main()
        self.w.sys.stdin.close()
        with open(self.w.SPECIAL) as f:
            self.assertEqual(f.read().strip(), "0")
        return said.getvalue(), seen

    def drivers(self):
        return [self.w.driver(n) for n in (A, B, KEYS)]

    def test_lent_and_back(self):
        said, seen = self.run_with(f"{A}\n{B}\n")
        self.assertEqual((said, seen[A], seen[B]), ("", "hid-generic", "hid-generic"))
        self.assertEqual(self.drivers(), ["wiimote", "wiimote", "hid-generic"])

    def test_nothing_but_remotes(self):
        said, seen = self.run_with(f"{KEYS}\n../../{A}\n{A}/..\n0005:057E:0306.00FF\n")
        self.assertEqual((said, seen[A], seen[KEYS]), ("", "wiimote", "hid-generic"))
        self.assertEqual(self.drivers(), ["wiimote", "wiimote", "hid-generic"])

    def test_handed_out_anew(self):
        def anew():
            os.unlink(f"{self.w.HID}/devices/{A}/driver")
            self.give(A, "wiimote")
        _, seen = self.run_with(f"{A}\n", anew)
        self.assertEqual(seen[A], "hid-generic")

    def test_gone_meanwhile(self):
        def gone():
            os.unlink(f"{self.w.HID}/devices/{A}/driver")
            os.rmdir(f"{self.w.HID}/devices/{A}")
        said, _ = self.run_with(f"{A}\n", gone)
        self.assertEqual((said, self.w.sys.stderr.getvalue()), ("", ""))

    def test_refused(self):
        self.refuses = {"hid-generic"}
        said, seen = self.run_with(f"{A}\n")
        self.assertIn("can't be lent", said)
        self.assertEqual(seen[A], "wiimote")


if __name__ == "__main__":
    unittest.main()
