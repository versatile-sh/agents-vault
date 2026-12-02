"""Check the product version, stage the Linux bundle, and render package recipes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
CRATES = {"vvault", "vvault-app", "vvault-core"}


def version():
    value = (ROOT / "version.txt").read_text().strip()
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}(?:-[0-9A-Za-z.-]+)?", value):
        raise ValueError(f"Invalid release version: {value}")
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    tauri = json.loads((ROOT / "app/src-tauri/tauri.conf.json").read_text())["version"]
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
    locked = {item["name"]: item["version"] for item in packages
              if item["name"] in CRATES and "source" not in item}
    if cargo != value or tauri != value or locked != dict.fromkeys(CRATES, value):
        raise ValueError("Version mismatch across version.txt, Cargo.toml, Cargo.lock, and Tauri")
    return value


def linux_name(value):
    return f"agents-vault-{value}-linux-x86_64"


def mac_name(value, arch):
    return f"agents-vault-{value}-macos-{arch}.dmg"


def linux_bundle(value, binaries, output):
    output.mkdir(parents=True, exist_ok=True)
    name = linux_name(value)
    with tempfile.TemporaryDirectory() as tmp:
        bundle = Path(tmp) / name
        bundle.mkdir()
        for binary in ("vvault", "vvault-app"):
            shutil.copy2(binaries / binary, bundle / binary)
        shutil.copy2(ROOT / "LICENSE", bundle / "LICENSE")
        shutil.copy2(ROOT / "packaging/linux/sh.versatile.vault.desktop", bundle)
        shutil.copy2(ROOT / "app/src-tauri/icons/icon.png", bundle / "sh.versatile.vault.png")
        shutil.copytree(ROOT / "integrations/omarchy/versatile.vvault", bundle / "versatile.vvault")
        archive = output / f"{name}.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(bundle, arcname=name)
    return archive


def checksum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checksums(value, directory):
    expected = [f"{linux_name(value)}.tar.gz", *(mac_name(value, arch) for arch in ("arm64", "x86_64"))]
    actual = sorted(p.name for p in directory.iterdir() if p.name != "SHA256SUMS")
    if actual != sorted(expected):
        raise ValueError(f"Unexpected release assets: {actual}")
    (directory / "SHA256SUMS").write_text(
        "".join(f"{checksum(directory / name)}  {name}\n" for name in expected)
    )


def read_checksums(path):
    result = {}
    for line in path.read_text().splitlines():
        digest, name = line.split(maxsplit=1)
        if name in result or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError(f"Invalid or duplicate checksum for {name}")
        result[name] = digest
    return result


def render(template, output, **values):
    text = (ROOT / template).read_text()
    for key, value in values.items():
        text = text.replace(f"@{key}@", value)
    if re.search(r"@[A-Z_0-9]+@", text):
        raise ValueError(f"Unresolved placeholder in {template}")
    output.write_text(text)


def verify_cli(value, executable):
    executable = executable.resolve()
    if subprocess.check_output([executable, "--version"], text=True).strip() != f"vvault {value}":
        raise ValueError("The packaged CLI reports the wrong version")
    with tempfile.TemporaryDirectory() as ledger:
        env = dict(os.environ, VVAULT_HOME=ledger)
        path = Path(ledger) / "ledger.json"
        path.write_text(json.dumps({
            "version": 1,
            "accounts": [{
                "id": "e1a4ea27-5cf7-404d-9976-5f7eda4f8fd7",
                "label": "Release smoke test",
                "harness": "antigravity",
                "auth": {"kind": "login"},
            }],
        }))
        before = path.read_bytes()
        snapshot = json.loads(subprocess.check_output([executable, "usage"], env=env))
        if [account["harness"] for account in snapshot["accounts"]] != ["antigravity"]:
            raise ValueError("The installed CLI could not read an Antigravity ledger")
        if before != path.read_bytes():
            raise ValueError("Reading usage unexpectedly changed the ledger")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("version")
    stage = sub.add_parser("linux")
    stage.add_argument("binaries", type=Path)
    stage.add_argument("output", type=Path)
    manifest = sub.add_parser("checksums")
    manifest.add_argument("directory", type=Path)
    aur = sub.add_parser("aur")
    source = aur.add_mutually_exclusive_group(required=True)
    source.add_argument("--archive", type=Path)
    source.add_argument("--checksums", type=Path)
    aur.add_argument("output", type=Path)
    brew = sub.add_parser("brew")
    brew.add_argument("checksums", type=Path)
    brew.add_argument("output", type=Path)
    verify = sub.add_parser("verify-cli")
    verify.add_argument("executable", type=Path)
    args = parser.parse_args()

    value = version()
    if args.action == "version":
        print(value)
    elif args.action == "linux":
        print(linux_bundle(value, args.binaries, args.output))
    elif args.action == "checksums":
        checksums(value, args.directory)
    elif args.action == "verify-cli":
        verify_cli(value, args.executable)
    elif args.action == "aur":
        digest = (checksum(args.archive) if args.archive
                  else read_checksums(args.checksums)[f"{linux_name(value)}.tar.gz"])
        render("packaging/aur/PKGBUILD.in", args.output,
               PKGVER=value.replace("-", "."), VERSION=value, SHA256=digest)
    elif args.action == "brew":
        digests = read_checksums(args.checksums)
        render("packaging/brew/versatile-vault.rb.in", args.output, VERSION=value,
               ARM_SHA256=digests[mac_name(value, "arm64")],
               INTEL_SHA256=digests[mac_name(value, "x86_64")])


if __name__ == "__main__":
    main()
