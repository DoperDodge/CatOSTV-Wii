"""What target-root/usr/local/lib/catostv/update does with what the network
gives it. Needs no root. `cargo test` runs this (updates.rs); by hand:
python3 -I -B crates/catostv-core/tests/update.py"""
import contextlib
import hashlib
import http.server
import importlib.machinery
import importlib.util
import io
import json
import os
import subprocess
import tarfile
import tempfile
import threading
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = f"{HERE}/../../../target-root/usr/local/lib/catostv/update"
# In the place of system-update: says what it was given.
PROGRAM = """
import os, sys
stage = sys.argv[2]
with open(os.environ["TRIED"], "w") as f:
    f.write(f"{sys.argv[1]} {open(stage + '/root/about').read()}")
sys.exit(int(os.environ["ENDS"]))
"""


def package(about):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as tar:
        for name, text in {"root/about": about,
                           "root/usr/local/lib/catostv/system-update": PROGRAM}.items():
            info = tarfile.TarInfo(name)
            info.size = len(text)
            tar.addfile(info, io.BytesIO(text.encode()))
    return subprocess.run(["zstd", "-qc"], input=out.getvalue(), stdout=subprocess.PIPE, check=True).stdout


class Update(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix="catostv-test-")
        self.addCleanup(self.dir.cleanup)
        self.pages, self.asked, self.cut = {}, [], set()
        test = self

        class Server(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                test.asked.append(self.path + (" " + self.headers["Range"] if self.headers["Range"] else ""))
                body = test.pages.get(self.path)
                if body is None:
                    self.send_error(404)
                    return
                begin = int((self.headers["Range"] or "bytes=0-")[6:-1])
                if begin >= len(body) > 0:
                    self.send_error(416)
                    return
                self.send_response(206 if begin else 200)
                self.send_header("Content-Length", str(len(body) - begin))
                self.end_headers()
                end = len(body)
                if self.path in test.cut:
                    test.cut.remove(self.path)
                    end //= 2
                self.wfile.write(body[begin:end])

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
        threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.at = f"http://127.0.0.1:{server.server_port}"

        loader = importlib.machinery.SourceFileLoader("update", SCRIPT)
        self.u = importlib.util.module_from_spec(importlib.util.spec_from_loader("update", loader))
        loader.exec_module(self.u)
        for name, file in {"CONFIG": "conf", "KEYRING": "key", "STATE": "state", "WORK": "work",
                           "TOLD": "told", "WANTED": "work/wanted"}.items():
            setattr(self.u, name, f"{self.dir.name}/{file}")
        self.u.time = types.SimpleNamespace(sleep=lambda _: None)
        self.signed, self.runs, self.ends = True, "1.0", 0
        self.u.subprocess = types.SimpleNamespace(run=self.run_command)
        self.put("conf", f"# url = no\nurl = {self.at}/releases\nedition = wii\n")
        self.put("key", "")

    def put(self, name, text):
        with open(f"{self.dir.name}/{name}", "w") as f:
            f.write(text)

    def has(self, name):
        return self.u.read(f"{self.dir.name}/{name}")

    def run_command(self, cmd, **kw):
        if cmd[0] == "gpgv":
            return types.SimpleNamespace(returncode=0 if self.signed else 1)
        if cmd[0].endswith("catostv-diag"):
            return types.SimpleNamespace(returncode=0, stdout=f"CatosTV {self.runs}\n")
        env = {"PATH": os.environ["PATH"], "TRIED": self.dir.name + "/tried", "ENDS": str(self.ends)}
        return subprocess.run(cmd, env=env, check=False, **kw)

    def release(self, version, edition="wii", **assets):
        """One entry of GitHub's list, and what it links to."""
        data = package(version)
        manifest = {"version": version, "edition": edition, "archive_date": "2027/01/01", "notes": [],
                    "package": {"url": f"{self.at}/{version}.tar.zst", "sha256": hashlib.sha256(data).hexdigest()}}
        self.pages[f"/{version}.tar.zst"] = data
        self.pages[f"/{version}.json"] = json.dumps(manifest).encode()
        self.pages[f"/{version}.json.sig"] = b"signature"
        assets = assets or {"manifest.json": ".json", "manifest.json.sig": ".json.sig"}
        return {"tag_name": f"v{version}", "assets": [
            {"name": "catostv.iso", "browser_download_url": f"{self.at}/iso"},
            *({"name": name, "browser_download_url": f"{self.at}/{version}{end}"} for name, end in assets.items())]}

    def update(self, *releases):
        """How it ends: the state's words."""
        if releases:
            self.pages["/releases"] = json.dumps(list(releases)).encode()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.suppress(SystemExit):
            self.u.main()
        self.assertFalse(os.path.exists(self.u.WANTED))
        return self.has("state").split("\t")[:2]

    def test_the_newest_one_is_taken(self):
        only_iso = {"tag_name": "v9.0", "assets": [{"name": "catostv.iso", "browser_download_url": self.at}]}
        self.update(only_iso, self.release("1.1-wii.2"), self.release("1.1-wii.10"), self.release("1.1"))
        self.assertEqual(self.has("tried"), "install 1.1-wii.10")
        self.assertEqual(sorted(os.listdir(self.u.WORK)), ["answer.json", "manifest.json", "manifest.json.sig"])

    def test_versions_in_order(self):
        # As in updates.rs.
        order = ["0.9.9", "1.0.3.21-dev", "1.0.3.21", "1.0.3.21-wii.1", "1.0.3.21-wii.2",
                 "1.0.3.21-wii.10", "1.0.3.22-rc.9", "1.0.3.22", "1.1"]
        self.assertEqual(sorted(reversed(order), key=self.u.version_key), order)
        self.assertEqual(self.u.version_key("1.1"), self.u.version_key("1.1.0"))

    def test_a_manifest_without_github(self):
        self.release("1.1")
        self.pages["/m.json"], self.pages["/m.json.sig"] = self.pages["/1.1.json"], b""
        self.put("conf", f"url = {self.at}/m.json\nedition = wii\n")
        self.update()
        self.assertEqual(self.has("tried"), "install 1.1")

    def test_nothing_to_do(self):
        for runs in ("1.1", "1.1.0", "1.2-dev", "1.1-wii.1"):
            self.runs = runs
            self.assertEqual(self.update(self.release("1.1")), ["done", runs])
        self.runs = "1.0"
        self.put("told", "running = 1.0\nready = 1.1\n")
        self.assertEqual(self.update(), ["ready", "1.1"])
        self.assertEqual(self.update({"tag_name": "v2", "assets": []}), ["failed", "There is no update yet"])
        self.assertEqual(self.has("tried"), "")

    def test_what_is_refused(self):
        def refuses(why, *releases):
            self.assertEqual(self.update(*releases), ["failed", why])
            self.assertEqual(self.has("tried"), "")

        refuses("This release is for another edition of CatosTV", self.release("1.1", edition=""))
        ours = self.release("1.1")
        self.pages["/1.1.tar.zst"] = package("1.1 and something else")
        refuses("The download is damaged", ours)
        self.assertFalse([n for n in os.listdir(self.u.WORK) if "zst" in n])
        self.pages["/1.1.json"] = self.pages["/1.1.json"].replace(b"http", b"file")
        refuses("The update information is damaged")
        self.signed = False
        refuses("The update isn't signed by this CatosTV's maker")
        del self.pages["/1.1.json.sig"]
        refuses("Can't reach the update server")
        self.pages["/releases"] = b'[{"assets": 1}]'
        refuses("Can't reach the update server")
        self.put("conf", "url = ftp://x\n")
        refuses("Updates aren't set up yet")

    def test_a_download_that_is_cut_off_goes_on(self):
        self.cut = {"/1.1.tar.zst"}
        self.update(self.release("1.1"))
        self.assertEqual(self.has("tried"), "install 1.1")
        half = len(self.pages["/1.1.tar.zst"]) // 2
        self.assertEqual(self.asked[-2:], ["/1.1.tar.zst", f"/1.1.tar.zst bytes={half}-"])

    def test_it_says_why_when_putting_it_together_broke(self):
        self.ends = 1
        said = self.update(self.release("1.1"))
        self.assertEqual(said, ["failed", "Something went wrong. The log has the details"])
        # The download is kept for the next try.
        self.assertTrue([n for n in os.listdir(self.u.WORK) if n.endswith(".zst")])

    def test_not_again_and_again(self):
        os.makedirs(self.u.WORK)
        self.put("work/wanted", "4\n")
        said = self.update(self.release("1.1"))
        self.assertEqual(said, ["failed", "The update was interrupted again and again"])
        self.assertEqual(self.has("tried"), "")


if __name__ == "__main__":
    unittest.main()
