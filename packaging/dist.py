#!/usr/bin/env python3
"""Makes the store packages of a release from its files and SHA256SUMS. Standard library only."""

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
REPO_URL = "https://github.com/hsrcpay/cli"
DOWNLOAD_URL = REPO_URL + "/releases/download"
HOMEPAGE = "https://hsrcpay.com"
DESCRIPTION = "Command line tool for HSRCPay"
LICENSE_NAME = "HSRCPAY API Client License v1.0"
NAMES = ("hsrcpay", "hpy")
NPM_NAME = "@hsrcpay/cli"
NPM_REGISTRY = "https://registry.npmjs.org"
WINGET_ID = "HSRCPay.CLI"
WINGET_SCHEMA = "1.12.0"
USER_AGENT = "hsrcpay-cli-release (" + REPO_URL + ")"

MAC_ARM = "aarch64-apple-darwin"
MAC_X64 = "x86_64-apple-darwin"
LINUX_ARM = "aarch64-unknown-linux-musl"
LINUX_X64 = "x86_64-unknown-linux-musl"
WIN_ARM = "aarch64-pc-windows-msvc"
WIN_X64 = "x86_64-pc-windows-msvc"

# (npm os, npm cpu, Rust target), in the order they are published.
PLATFORMS = (
    ("darwin", "arm64", MAC_ARM),
    ("darwin", "x64", MAC_X64),
    ("linux", "arm64", LINUX_ARM),
    ("linux", "x64", LINUX_X64),
    ("win32", "arm64", WIN_ARM),
    ("win32", "x64", WIN_X64),
)


class Problem(Exception):
    pass


def check_version(version):
    """Only stable versions go to the stores."""
    if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", version):
        raise Problem(f"{version!r} is not a stable version (X.Y.Z); prereleases go to no store")
    return version


def stem(version, target):
    return f"hsrcpay-v{version}-{target}"


def archive(version, target):
    return stem(version, target) + (".zip" if "windows" in target else ".tar.gz")


def url(version, name, base=DOWNLOAD_URL):
    return f"{base}/v{version}/{name}"


def parse_sums(text):
    """`sha256sum` output as {file name: hash}."""
    sums = {}
    for line in text.splitlines():
        if not line.strip():
            continue
        match = re.fullmatch(r"([0-9a-f]{64}) [ *](\S+)", line)
        if not match:
            raise Problem(f"SHA256SUMS: cannot read the line {line!r}")
        sums[match[2]] = match[1]
    return sums


def checksum(sums, name):
    if name not in sums:
        raise Problem(f"SHA256SUMS has no line for {name}")
    return sums[name]


def verified(folder, sums, name):
    """The path of `name` in `folder`, once its bytes match SHA256SUMS."""
    path = pathlib.Path(folder) / name
    if not path.is_file():
        raise Problem(f"missing release file {path}")
    if hashlib.sha256(path.read_bytes()).hexdigest() != checksum(sums, name):
        raise Problem(f"{name} does not match SHA256SUMS")
    return path


def download(source, target):
    request = urllib.request.Request(source, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=120) as response, open(target, "wb") as out:
            shutil.copyfileobj(response, out)
    except urllib.error.URLError as error:
        raise Problem(f"cannot download {source}: {error}") from error


def fetch(version, folder, base=DOWNLOAD_URL):
    """Downloads SHA256SUMS and the archives of a published release and checks them."""
    folder = pathlib.Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    download(url(version, "SHA256SUMS", base), folder / "SHA256SUMS")
    sums = parse_sums((folder / "SHA256SUMS").read_text())
    for _, _, target in PLATFORMS:
        name = archive(version, target)
        download(url(version, name, base), folder / name)
        verified(folder, sums, name)


# Manifests


def formula(version, sums):
    def block(target, indent):
        name = archive(version, target)
        return f'{indent}url "{url(version, name)}"\n{indent}sha256 "{checksum(sums, name)}"\n'

    def system(label, arm, intel):
        return (
            f"  on_{label} do\n"
            f"    on_arm do\n{block(arm, '      ')}    end\n"
            f"    on_intel do\n{block(intel, '      ')}    end\n"
            f"  end\n"
        )

    return (
        "class Hsrcpay < Formula\n"
        '  desc "Command-line tool for HSRCPay"\n'
        f'  homepage "{HOMEPAGE}"\n'
        f"  # {LICENSE_NAME}: not an open source license, it has no SPDX name.\n"
        "  license :cannot_represent\n"
        "\n"
        + system("macos", MAC_ARM, MAC_X64)
        + "\n"
        + system("linux", LINUX_ARM, LINUX_X64)
        + "\n"
        "  def install\n"
        '    bin.install "hsrcpay", "hpy"\n'
        "  end\n"
        "\n"
        "  test do\n"
        '    assert_match version.to_s, shell_output("#{bin}/hsrcpay --version")\n'
        '    assert_match version.to_s, shell_output("#{bin}/hpy --version")\n'
        "  end\n"
        "end\n"
    )


def scoop(version, sums):
    targets = (("64bit", WIN_X64), ("arm64", WIN_ARM))
    manifest = {
        "version": version,
        "description": DESCRIPTION,
        "homepage": HOMEPAGE,
        "license": {"identifier": "Freeware", "url": f"{REPO_URL}/blob/main/LICENSE"},
        "architecture": {
            arch: {
                "url": url(version, archive(version, target)),
                "hash": checksum(sums, archive(version, target)),
                "extract_dir": stem(version, target),
            }
            for arch, target in targets
        },
        "bin": [f"{name}.exe" for name in NAMES],
        "checkver": {"github": REPO_URL},
        "autoupdate": {
            "architecture": {
                arch: {
                    "url": url("$version", archive("$version", target)),
                    "extract_dir": stem("$version", target),
                }
                for arch, target in targets
            },
            "hash": {"url": "$baseurl/SHA256SUMS"},
        },
    }
    return json.dumps(manifest, indent=4) + "\n"


def winget_folder(version):
    return pathlib.PurePosixPath("manifests", "h", "HSRCPay", "CLI", version)


def winget(version, sums):
    """The three manifest files as {file name: text}."""

    def document(kind, lines):
        head = [
            f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{WINGET_SCHEMA}.schema.json",
            "",
            f"PackageIdentifier: {WINGET_ID}",
            f'PackageVersion: "{version}"',
        ]
        return "\n".join(head + lines + [f"ManifestType: {kind}", f"ManifestVersion: {WINGET_SCHEMA}", ""])

    installers = ["Installers:"]
    for arch, target in (("x64", WIN_X64), ("arm64", WIN_ARM)):
        name = archive(version, target)
        installers += [
            f"- Architecture: {arch}",
            f"  InstallerUrl: {url(version, name)}",
            f"  InstallerSha256: {checksum(sums, name).upper()}",
            "  NestedInstallerFiles:",
        ]
        for command in NAMES:
            installers += [
                f"  - RelativeFilePath: {stem(version, target)}\\{command}.exe",
                f"    PortableCommandAlias: {command}",
            ]
    commands = ["Commands:"] + [f"- {name}" for name in NAMES]
    return {
        f"{WINGET_ID}.yaml": document("version", ["DefaultLocale: en-US"]),
        f"{WINGET_ID}.installer.yaml": document(
            "installer", ["InstallerType: zip", "NestedInstallerType: portable"] + commands + installers
        ),
        f"{WINGET_ID}.locale.en-US.yaml": document(
            "defaultLocale",
            [
                "PackageLocale: en-US",
                "Publisher: HSRCPay",
                f"PublisherUrl: {HOMEPAGE}",
                f"PublisherSupportUrl: {REPO_URL}/issues",
                "PackageName: HSRCPay CLI",
                f"PackageUrl: {REPO_URL}",
                f"License: {LICENSE_NAME}",
                f"LicenseUrl: {REPO_URL}/blob/v{version}/LICENSE",
                "Copyright: Copyright (c) Phine Up LLC",
                f"ShortDescription: {DESCRIPTION}",
                "Moniker: hsrcpay",
                f"ReleaseNotesUrl: {REPO_URL}/releases/tag/v{version}",
            ],
        ),
    }


def render(version, sums, out):
    """Writes every manifest below `out`."""
    out = pathlib.Path(out)
    files = {"homebrew/hsrcpay.rb": formula(version, sums), "scoop/hsrcpay.json": scoop(version, sums)}
    for name, text in winget(version, sums).items():
        files[f"winget/{winget_folder(version)}/{name}"] = text
    for name, text in files.items():
        path = out / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text.encode())


def version_of(text):
    """The version a formula or a Scoop manifest is for."""
    # A formula has no version line: Homebrew and this read it from the URL.
    match = re.search(r'(?:"version": "|/download/v)(\d+\.\d+\.\d+)["/]', text)
    return tuple(int(part) for part in match[1].split(".")) if match else None


def place(source, target):
    """Copies a manifest into a tap or bucket, but never over a newer version."""
    source, target = pathlib.Path(source), pathlib.Path(target)
    new = source.read_text()
    if target.is_file():
        old = version_of(target.read_text())
        if old and old > version_of(new):
            print(f"{target.name} is already at a newer version; left as it is")
            return False
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(new.encode())
    return True


# npm


def member(path, name):
    """The bytes of the file `name` inside a release archive."""
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as packed:
            return packed.read(name)
    with tarfile.open(path) as packed:
        entry = packed.extractfile(name)
        if entry is None:
            raise Problem(f"{path.name}: {name} is not a file")
        return entry.read()


def npm_common(version, name, description):
    return {
        "name": name,
        "version": version,
        "description": description,
        "homepage": HOMEPAGE,
        "repository": {"type": "git", "url": f"git+{REPO_URL}.git"},
        "license": "SEE LICENSE IN LICENSE",
        "publishConfig": {"access": "public"},
    }


def write_package(folder, manifest, files):
    for name, (data, mode) in files.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        path.chmod(mode)
    (folder / "package.json").write_bytes((json.dumps(manifest, indent=2) + "\n").encode())


def build_npm(version, files, out):
    """Builds the package folders from the checked archives. Returns them in publish order."""
    files, out = pathlib.Path(files), pathlib.Path(out)
    sums = parse_sums((files / "SHA256SUMS").read_text())
    folders, optional, documents = [], {}, {}
    for system, cpu, target in PLATFORMS:
        packed = verified(files, sums, archive(version, target))
        top = stem(version, target)
        binary = "hsrcpay.exe" if system == "win32" else "hsrcpay"
        documents = {name: (member(packed, f"{top}/{name}"), 0o644) for name in ("LICENSE", "README.md")}
        name = f"{NPM_NAME}-{system}-{cpu}"
        manifest = npm_common(version, name, f"{DESCRIPTION} ({system} {cpu})")
        manifest.update({"os": [system], "cpu": [cpu], "preferUnplugged": True, "files": ["bin/"]})
        folder = out / f"cli-{system}-{cpu}"
        write_package(folder, manifest, {**documents, f"bin/{binary}": (member(packed, f"{top}/{binary}"), 0o755)})
        folders.append(folder)
        optional[name] = version
    manifest = npm_common(version, NPM_NAME, DESCRIPTION)
    manifest.update(
        {
            "bin": {name: f"bin/{name}.js" for name in NAMES},
            "files": ["bin/", "run.js"],
            "engines": {"node": ">=14"},
            "optionalDependencies": optional,
        }
    )
    launcher = {f"bin/{name}.js": ((HERE / "npm" / "bin" / f"{name}.js").read_bytes(), 0o755) for name in NAMES}
    launcher["run.js"] = ((HERE / "npm" / "run.js").read_bytes(), 0o644)
    folder = out / "cli"
    write_package(folder, manifest, {**documents, **launcher})
    return folders + [folder]


def is_published(registry, name, version):
    source = f"{registry.rstrip('/')}/{name.replace('/', '%2f')}/{version}"
    request = urllib.request.Request(source, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=60):
            return True
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return False
        raise Problem(f"{source}: {error}") from error
    except urllib.error.URLError as error:
        raise Problem(f"{source}: {error}") from error


def publish_npm(version, folders, registry, publish):
    """Platform packages first, so the main one never points at a missing package."""
    for folder in folders:
        name = json.loads((folder / "package.json").read_text())["name"]
        if publish and is_published(registry, name, version):
            print(f"{name}@{version} is already published", flush=True)
            continue
        command = ["npm", "publish", str(folder.resolve()), "--access", "public", "--registry", registry]
        if not publish:
            command.append("--dry-run")
        if subprocess.run(command, check=False).returncode != 0:
            raise Problem(f"npm publish failed for {name}@{version}")


def npm(args):
    with tempfile.TemporaryDirectory() as temporary:
        files = args.files or pathlib.Path(temporary) / "release"
        if not args.files:
            fetch(args.version, files)
        out = args.out or pathlib.Path(temporary) / "npm"
        publish_npm(args.version, build_npm(args.version, files, out), args.registry, args.publish)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)

    one = commands.add_parser("fetch", help="download the files of a published release and check them")
    one.add_argument("--version", required=True)
    one.add_argument("--out", required=True)

    one = commands.add_parser("render", help="write the Homebrew, Scoop and winget manifests")
    one.add_argument("--version", required=True)
    one.add_argument("--sums", required=True, help="the SHA256SUMS of the release")
    one.add_argument("--out", required=True)

    one = commands.add_parser("place", help="copy a manifest into a tap or bucket unless a newer one is there")
    one.add_argument("source")
    one.add_argument("target")

    one = commands.add_parser("npm", help="build the npm packages and publish them (a dry run without --publish)")
    one.add_argument("--version", required=True)
    one.add_argument("--files", help="folder with the release files; downloaded when left out")
    one.add_argument("--out", help="keep the package folders here")
    one.add_argument("--registry", default=NPM_REGISTRY)
    one.add_argument("--publish", action="store_true")

    args = parser.parse_args(argv)
    try:
        if args.command == "place":
            place(args.source, args.target)
            return 0
        check_version(args.version)
        if args.command == "fetch":
            fetch(args.version, args.out)
        elif args.command == "render":
            render(args.version, parse_sums(pathlib.Path(args.sums).read_text()), args.out)
        else:
            npm(args)
    except (Problem, OSError, KeyError, tarfile.TarError, zipfile.BadZipFile) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
