#!/usr/bin/env python3
"""Package a built SYLA compiler binary into a release archive.

Usage:
  python scripts/package-release.py [--binary PATH] [--version v1.0.0-rc.2]
                                    [--target TARGET] [--out DIR]

The archive contains the compiler binary, README.md, LICENSE and CHANGELOG.md.
A SHA-256 sidecar `<archive>.sha256` is written next to the archive, in the
format used by the installers and by `sha256sum -c`.
"""

import argparse
import hashlib
import io
import os
import platform
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def host_target():
    system = platform.system()
    machine = platform.machine().lower()
    if system == "Windows" and machine in ("amd64", "x86_64"):
        return "x86_64-pc-windows-msvc"
    if system == "Linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-gnu"
    if system == "Darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    if system == "Darwin" and machine in ("x86_64", "amd64"):
        return "x86_64-apple-darwin"
    return None


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def add_tar_entry(tar, name, data, mode):
    info = tarfile.TarInfo(name=name)
    info.size = len(data)
    info.mode = mode
    info.mtime = 0
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    tar.addfile(info, io.BytesIO(data))


def write_tar_gz(path, files):
    with tarfile.open(path, "w:gz", format=tarfile.PAX_FORMAT) as tar:
        for name, data, mode in sorted(files, key=lambda entry: entry[0]):
            add_tar_entry(tar, name, data, mode)


def write_zip(path, files):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        for name, data, mode in sorted(files, key=lambda entry: entry[0]):
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (0o100000 | mode) << 16
            zf.writestr(info, data)


def main():
    parser = argparse.ArgumentParser(description="Package a SYLA release archive")
    parser.add_argument("--version", default="v1.0.0-rc.2", help="release version label")
    parser.add_argument("--target", default=None, help="Rust target triple (default: host)")
    parser.add_argument("--binary", default=None, help="compiler binary (default: target/release/syla[.exe])")
    parser.add_argument("--out", default=os.path.join(ROOT, "dist", "release"), help="output directory")
    args = parser.parse_args()

    target = args.target or host_target()
    if not target:
        print("error: cannot detect a supported host target; pass --target", file=sys.stderr)
        return 2
    windows = "windows" in target
    binary = args.binary or os.path.join(
        ROOT, "target", "release", "syla.exe" if windows else "syla"
    )
    if not os.path.isfile(binary):
        print("error: compiler binary not found: %s" % binary, file=sys.stderr)
        print("Build it first: cargo build --release --locked --bin syla", file=sys.stderr)
        return 2
    if os.path.getsize(binary) == 0:
        print("error: compiler binary is empty: %s" % binary, file=sys.stderr)
        return 2

    version = args.version if args.version.startswith("v") else "v" + args.version
    if version == "v1.0.0":
        print(
            "error: v1.0.0 is the historical Syle release tag; choose a SYLA release-candidate version such as v1.0.0-rc.2",
            file=sys.stderr,
        )
        return 2
    if host_target() == target:
        try:
            proc = subprocess.run(
                [os.path.abspath(binary), "--version"],
                capture_output=True,
                text=True,
                timeout=30,
            )
        except (OSError, subprocess.SubprocessError) as exc:
            print("error: could not execute %s to verify identity: %s" % (binary, exc), file=sys.stderr)
            return 2
        line = (proc.stdout or "").strip().splitlines()[0] if (proc.stdout or "").strip() else ""
        if proc.returncode != 0 or not line.startswith("SYLA ") or "syle" in line.lower():
            print(
                "error: binary %s does not identify as SYLA (exit %d, version %r)" % (binary, proc.returncode, line),
                file=sys.stderr,
            )
            return 2
        if version.lstrip("v") not in line:
            print(
                "error: binary reports %r but archive version is %s" % (line, version),
                file=sys.stderr,
            )
            return 2
    else:
        print(
            "warning: cross-target packaging %s on %s; binary identity cannot be executed here" % (target, host_target()),
            file=sys.stderr,
        )

    os.makedirs(args.out, exist_ok=True)
    ext = "zip" if windows else "tar.gz"
    archive_name = "syla-%s-%s.%s" % (version, target, ext)
    archive_path = os.path.join(args.out, archive_name)

    with open(binary, "rb") as f:
        binary_data = f.read()
    files = [
        ("syla.exe" if windows else "syla", binary_data, 0o755),
    ]
    for doc in ("README.md", "LICENSE", "CHANGELOG.md"):
        doc_path = os.path.join(ROOT, doc)
        if not os.path.isfile(doc_path):
            print("error: missing release document: %s" % doc_path, file=sys.stderr)
            return 2
        with open(doc_path, "rb") as f:
            files.append((doc, f.read(), 0o644))

    fd, tmp_path = tempfile.mkstemp(prefix=".syla-package-", dir=args.out)
    os.close(fd)
    try:
        if windows:
            write_zip(tmp_path, files)
        else:
            write_tar_gz(tmp_path, files)
        os.replace(tmp_path, archive_path)
    finally:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)

    digest = sha256_file(archive_path)
    sidecar = archive_path + ".sha256"
    with open(sidecar, "w", encoding="utf-8", newline="\n") as f:
        f.write("%s  %s\n" % (digest, archive_name))

    print("archive:  %s" % archive_path)
    print("size:     %d bytes" % os.path.getsize(archive_path))
    print("sha256:   %s" % digest)
    print("checksum: %s" % sidecar)
    return 0


if __name__ == "__main__":
    sys.exit(main())
