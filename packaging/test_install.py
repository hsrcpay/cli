import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

import dist
from test_dist import VERSION, fake_release

SCRIPT = pathlib.Path(__file__).resolve().parent.parent / "install.sh"


@unittest.skipUnless(os.name == "posix" and shutil.which("curl"), "needs sh and curl")
class Install(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.dir = pathlib.Path(temporary.name)
        self.releases = self.dir / "releases"
        self.files = self.releases / "download" / f"v{VERSION}"
        self.files.mkdir(parents=True)
        fake_release(self.files)
        (self.releases / "latest").mkdir()
        (self.releases / "latest" / "download").symlink_to(self.files)
        self.bin = self.dir / "bin"

    def install(self, *command, **options):
        return subprocess.run(
            ["sh", *(command or [str(SCRIPT), "--dir", str(self.bin)])],
            env={**os.environ, "HSRCPAY_INSTALL_BASE_URL": self.releases.as_uri()},
            capture_output=True,
            text=True,
            check=False,
            **options,
        )

    def test_latest_gives_both_names(self):
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr)
        binary = (self.bin / "hsrcpay").read_bytes().decode()
        self.assertIn(binary, [target for _, _, target in dist.PLATFORMS])
        self.assertEqual(os.readlink(self.bin / "hpy"), "hsrcpay")

    def test_a_changed_archive_installs_nothing(self):
        for path in self.files.glob("*.tar.gz"):
            path.write_bytes(b"other")
        done = self.install()
        self.assertEqual(done.returncode, 1)
        self.assertIn("does not match", done.stderr)
        self.assertFalse(self.bin.exists())

    def test_a_foreign_hpy_stays(self):
        self.bin.mkdir()
        (self.bin / "hpy").write_text("somebody else's\n")
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((self.bin / "hpy").read_text(), "somebody else's\n")
        self.assertFalse((self.bin / "hpy").is_symlink())
        self.assertTrue((self.bin / "hsrcpay").is_file())

    def test_a_relative_folder_is_named_in_full(self):
        done = self.install(str(SCRIPT), "--dir", "bin", cwd=self.dir)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(f'export PATH="{self.bin.resolve()}:$PATH"', done.stdout)

    def test_a_cut_script_does_nothing(self):
        whole = SCRIPT.read_text().rstrip("\n")
        cut, last = whole.rsplit("\n", 1)
        self.assertEqual(last, '{ main "$@"; }')
        done = self.install("-s", "--", "--dir", str(self.bin), input=cut + "\n")
        self.assertEqual((done.stdout, done.stderr), ("", ""))
        self.assertFalse(self.bin.exists())


if __name__ == "__main__":
    unittest.main()
