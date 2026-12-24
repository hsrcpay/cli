import contextlib
import hashlib
import io
import json
import pathlib
import tarfile
import tempfile
import unittest
import zipfile

import dist

VERSION = "1.2.3"


def fake_release(folder, version=VERSION):
    """A release as release.yml packs it, with a few bytes for each binary."""
    folder = pathlib.Path(folder)
    lines = []
    for system, _, target in dist.PLATFORMS:
        top = dist.stem(version, target)
        files = {"LICENSE": b"license\n", "README.md": b"readme\n"}
        if system == "win32":
            files.update({"hsrcpay.exe": target.encode(), "hpy.exe": target.encode()})
        else:
            files["hsrcpay"] = target.encode()
        path = folder / dist.archive(version, target)
        if system == "win32":
            with zipfile.ZipFile(path, "w") as packed:
                for name, data in files.items():
                    packed.writestr(f"{top}/{name}", data)
        else:
            with tarfile.open(path, "w:gz") as packed:
                for name, data in files.items():
                    entry = tarfile.TarInfo(f"{top}/{name}")
                    entry.size = len(data)
                    packed.addfile(entry, io.BytesIO(data))
        lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")
    (folder / "SHA256SUMS").write_text("".join(lines))
    return dist.parse_sums("".join(lines))


class Release(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.dir = pathlib.Path(temporary.name)
        self.files = self.dir / "release"
        self.files.mkdir()
        self.sums = fake_release(self.files)

    def sum_of(self, target):
        return self.sums[dist.archive(VERSION, target)]

    def test_only_stable_versions(self):
        self.assertEqual(dist.check_version("0.10.0"), "0.10.0")
        for version in ("1.2.3-rc.1", "v1.2.3", "1.2", "01.2.3", "1.2.3+build"):
            with self.assertRaises(dist.Problem, msg=version):
                dist.check_version(version)

    def test_checksums_are_enforced(self):
        name = dist.archive(VERSION, dist.LINUX_X64)
        dist.verified(self.files, self.sums, name)
        (self.files / name).write_bytes(b"other")
        with self.assertRaisesRegex(dist.Problem, "does not match"):
            dist.verified(self.files, self.sums, name)
        with self.assertRaisesRegex(dist.Problem, "no line"):
            dist.verified(self.files, {}, name)
        with self.assertRaisesRegex(dist.Problem, "cannot read"):
            dist.parse_sums("abc  file\n")

    def test_fetch_downloads_and_checks(self):
        served = self.dir / "served" / f"v{VERSION}"
        served.parent.mkdir()
        self.files.rename(served)
        out = self.dir / "fetched"
        dist.fetch(VERSION, out, (self.dir / "served").as_uri())
        self.assertEqual(len(list(out.iterdir())), 7)

    def test_output_is_deterministic(self):
        for out in ("a", "b"):
            dist.render(VERSION, self.sums, self.dir / out)
        first = {p.relative_to(self.dir / "a"): p.read_bytes() for p in (self.dir / "a").rglob("*") if p.is_file()}
        second = {p.relative_to(self.dir / "b"): p.read_bytes() for p in (self.dir / "b").rglob("*") if p.is_file()}
        self.assertEqual(first, second)
        self.assertEqual(len(first), 5)

    def test_formula(self):
        text = dist.formula(VERSION, self.sums)
        self.assertIn('bin.install "hsrcpay", "hpy"', text)
        self.assertIn("license :cannot_represent", text)
        for target in (dist.MAC_ARM, dist.MAC_X64, dist.LINUX_ARM, dist.LINUX_X64):
            self.assertIn(f'sha256 "{self.sum_of(target)}"', text)
            self.assertIn(f"/v{VERSION}/hsrcpay-v{VERSION}-{target}.tar.gz", text)

    def test_scoop(self):
        manifest = json.loads(dist.scoop(VERSION, self.sums))
        self.assertEqual(manifest["bin"], ["hsrcpay.exe", "hpy.exe"])
        self.assertEqual(manifest["architecture"]["64bit"]["hash"], self.sum_of(dist.WIN_X64))
        self.assertEqual(manifest["architecture"]["arm64"]["hash"], self.sum_of(dist.WIN_ARM))
        update = manifest["autoupdate"]["architecture"]["arm64"]
        self.assertEqual(update["url"].replace("$version", VERSION), manifest["architecture"]["arm64"]["url"])
        self.assertEqual(set(manifest["license"]), {"identifier", "url"})

    def test_winget(self):
        files = dist.winget(VERSION, self.sums)
        installer = files["HSRCPay.CLI.installer.yaml"]
        self.assertIn(f"InstallerSha256: {self.sum_of(dist.WIN_X64).upper()}", installer)
        for command in ("hsrcpay", "hpy"):
            self.assertIn(f"\\{command}.exe\n    PortableCommandAlias: {command}\n", installer)
        # winget refuses one file under two aliases.
        paths = [line for line in installer.splitlines() if "RelativeFilePath" in line]
        self.assertEqual(len(set(paths)), 4)
        self.assertEqual(len(files), 3)

    def test_place_never_goes_back(self):
        for render in (dist.formula, dist.scoop):
            old, new = self.dir / "old", self.dir / "new"
            old.write_text(render(VERSION, self.sums))
            new.write_text(render(VERSION, self.sums).replace("1.2.3", "1.10.0"))
            target = self.dir / "repo" / render.__name__
            self.assertTrue(dist.place(old, target))
            self.assertTrue(dist.place(new, target))
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertFalse(dist.place(old, target))
            self.assertEqual(dist.version_of(target.read_text()), (1, 10, 0))

    def test_npm_packages(self):
        folders = dist.build_npm(VERSION, self.files, self.dir / "npm")
        manifests = [json.loads((folder / "package.json").read_text()) for folder in folders]
        self.assertEqual(manifests[-1]["name"], "@hsrcpay/cli")
        self.assertEqual(
            manifests[-1]["optionalDependencies"], {manifest["name"]: VERSION for manifest in manifests[:-1]}
        )
        self.assertEqual(manifests[-1]["bin"], {"hsrcpay": "bin/hsrcpay.js", "hpy": "bin/hpy.js"})
        self.assertEqual(len(manifests), 7)
        for folder, manifest in zip(folders, manifests):
            self.assertEqual(manifest["repository"]["url"], "git+https://github.com/hsrcpay/cli.git")
            self.assertEqual(manifest["license"], "SEE LICENSE IN LICENSE")
            self.assertTrue((folder / "LICENSE").is_file())
            self.assertNotIn("scripts", manifest)
        windows = self.dir / "npm" / "cli-win32-x64" / "bin" / "hsrcpay.exe"
        self.assertEqual(windows.read_bytes(), dist.WIN_X64.encode())

    def test_a_bad_archive_stops_the_npm_build(self):
        (self.files / dist.archive(VERSION, dist.WIN_X64)).write_bytes(b"other")
        with self.assertRaises(dist.Problem):
            dist.build_npm(VERSION, self.files, self.dir / "npm")


if __name__ == "__main__":
    unittest.main()
