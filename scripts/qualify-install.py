#!/usr/bin/env python3
"""Qualify a freshly built SYLA release archive on the current platform.

Usage:
  python scripts/qualify-install.py <incoming-dir> --version v1.0.0-rc.2

Steps:
  1. Locate exactly one canonical syla-<version>-<target> archive in incoming/.
  2. Verify its SHA-256 sidecar independently and inspect archive contents.
  3. Verify the executable format and CPU architecture match this host.
  4. Install with the platform installer (local archive mode) into a clean
     temporary directory, with PATH/profile changes disabled.
  5. Execute the installed compiler without a development checkout on
     representative programs: modules, generics, formatter, bytecode, WASM,
     C emission, C99 native-c, and Rust-mediated native.

Exit status 0 means every check passed.
"""

import argparse
import hashlib
import os
import platform
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

MODULE_HELPERS = """Edition 2026.
Module Helpers.

Define function square_int(n: Integer) returning Integer:
    Return n * n.
End.
"""

MODULE_MAIN = """Edition 2026.
Use module helpers.

Yield square_int(9).
"""

GENERIC_MAIN = """Edition 2026.
trait Container<T> { fn first(self) -> T. }
Define record Box<T> with item: T End.
impl<T> Container<T> for Box<T> {
    fn first(self) -> T { return self.item. }
}
fn get_first<C: Container<Integer>>(b: C) -> Integer {
    return b.first().
}
Let b be Box { item: 42 }.
Yield b.first().
Yield get_first(b).
Let s be Box { item: "text" }.
Yield s.first().
"""


def fail(message):
    print("FAIL: %s" % message, file=sys.stderr)
    sys.exit(1)


def run(args, cwd=None, env=None, timeout=180):
    proc = subprocess.run(
        args,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if proc.returncode != 0:
        fail(
            "command failed (%d): %s\nstdout:\n%s\nstderr:\n%s"
            % (proc.returncode, " ".join(args), proc.stdout, proc.stderr)
        )
    return proc


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def host_machine():
    m = platform.machine().lower()
    if m in ("amd64", "x86_64"):
        return "x86_64"
    if m in ("arm64", "aarch64"):
        return "aarch64"
    return m


def binary_arch(data):
    """Return (format, arch) from ELF/PE/Mach-O executable headers."""
    if data[:2] == b"MZ" and len(data) >= 0x40:
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        if data[pe:pe + 4] == b"PE\0\0":
            machine = struct.unpack_from("<H", data, pe + 4)[0]
            return "pe", {0x8664: "x86_64", 0xAA64: "aarch64"}.get(machine, "unknown:%#x" % machine)
    if data[:4] == b"\x7fELF" and len(data) >= 20:
        machine = struct.unpack_from("<H", data, 18)[0]
        return "elf", {0x3E: "x86_64", 0xB7: "aarch64"}.get(machine, "unknown:%#x" % machine)
    if len(data) >= 8:
        magic = struct.unpack_from("<I", data, 0)[0]
        if magic in (0xFEEDFACF, 0xFEEDFACE):
            cpu = struct.unpack_from("<I", data, 4)[0]
            return "macho", {0x01000007: "x86_64", 0x0100000C: "aarch64"}.get(cpu, "unknown:%#x" % cpu)
        if magic in (0xCFFAEDFE, 0xCEFAEDFE):
            cpu = struct.unpack_from(">I", data, 4)[0]
            return "macho", {0x01000007: "x86_64", 0x0100000C: "aarch64"}.get(cpu, "unknown:%#x" % cpu)
    return "unknown", "unknown"


def inspect_archive(archive, windows):
    names = {}
    if windows:
        with zipfile.ZipFile(archive) as zf:
            for info in zf.infolist():
                names[info.filename] = (zf.read(info.filename), (info.external_attr >> 16) & 0o777)
    else:
        with tarfile.open(archive, "r:gz") as tf:
            for member in tf.getmembers():
                if member.isfile():
                    names[member.name.lstrip("./")] = (tf.extractfile(member).read(), member.mode)
    required = ["syla.exe" if windows else "syla", "README.md", "LICENSE", "CHANGELOG.md"]
    for req in required:
        if req not in names:
            fail("archive %s is missing %s (contents: %s)" % (os.path.basename(archive), req, sorted(names)))
    exe_name = "syla.exe" if windows else "syla"
    data, mode = names[exe_name]
    if len(data) == 0:
        fail("archive executable is empty")
    if not windows and (mode & 0o111) == 0:
        fail("archive executable is not marked executable (mode %o)" % mode)
    fmt, arch = binary_arch(data)
    expected_fmt = "pe" if windows else ("elf" if platform.system() == "Linux" else "macho")
    if fmt != expected_fmt:
        fail("executable format %s does not match host (expected %s)" % (fmt, expected_fmt))
    if arch != host_machine():
        fail("executable architecture %s does not match host %s" % (arch, host_machine()))
    print("archive contents OK: %s, format=%s arch=%s, size=%d" % (", ".join(required), fmt, arch, len(data)))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("incoming", help="directory containing the downloaded archive and .sha256")
    parser.add_argument("--version", required=True, help="release tag, e.g. v1.0.0-rc.2")
    args = parser.parse_args()

    version = args.version if args.version.startswith("v") else "v" + args.version
    windows = platform.system() == "Windows"
    ext = ".zip" if windows else ".tar.gz"
    prefix = "syla-%s-" % version
    archives = sorted(
        os.path.join(args.incoming, name)
        for name in os.listdir(args.incoming)
        if name.startswith(prefix) and name.endswith(ext)
    )
    if len(archives) != 1:
        fail("expected one archive named %s*%s in %s, found: %s" % (prefix, ext, args.incoming, archives))
    archive = archives[0]
    sidecar = archive + ".sha256"
    if not os.path.isfile(sidecar):
        fail("missing SHA-256 sidecar: %s" % sidecar)
    sidecar_parts = open(sidecar, encoding="utf-8").read().strip().split()
    if len(sidecar_parts) < 2 or not sidecar_parts[0].isalnum() or len(sidecar_parts[0]) != 64:
        fail("malformed SHA-256 sidecar: %s" % sidecar)
    expected = sidecar_parts[0].lower()
    actual = sha256_file(archive)
    if expected != actual:
        fail("SHA-256 mismatch for %s: sidecar %s, actual %s" % (archive, expected, actual))
    if os.path.basename(archive) not in " ".join(sidecar_parts[1:]):
        fail("sidecar does not name archive %s" % os.path.basename(archive))
    print("checksum OK: %s %s" % (os.path.basename(archive), actual))

    inspect_archive(archive, windows)

    work = tempfile.mkdtemp(prefix="syla_qualify_")
    install_dir = os.path.join(work, "install")
    project = os.path.join(work, "project")
    os.makedirs(install_dir)
    os.makedirs(project)
    try:
        if windows:
            run(
                [
                    "powershell.exe",
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    os.path.join(ROOT, "scripts", "install.ps1"),
                    "-ArchivePath",
                    archive,
                    "-InstallDir",
                    install_dir,
                    "-NoPathUpdate",
                ],
                cwd=ROOT,
            )
        else:
            env = dict(os.environ)
            env["SYLA_ARCHIVE"] = archive
            env["SYLA_INSTALL_DIR"] = install_dir
            env["SYLA_NO_PROFILE_UPDATE"] = "1"
            run(["sh", os.path.join(ROOT, "scripts", "install.sh")], cwd=ROOT, env=env)

        exe = os.path.join(install_dir, "syla.exe" if windows else "syla")
        if not os.path.isfile(exe):
            fail("installer did not create %s" % exe)
        expected_version = "SYLA %s (Edition 2026)" % version.lstrip("v")
        got = run([exe, "--version"]).stdout.strip()
        if got != expected_version:
            fail("installed version %r != %r" % (got, expected_version))
        print("installed compiler OK: %s" % got)

        def write(name, text):
            with open(os.path.join(project, name), "w", encoding="utf-8", newline="\n") as f:
                f.write(text)

        def lines(out):
            return [line.strip() for line in out.splitlines() if line.strip()]

        write("helpers.syla", MODULE_HELPERS)
        write("main.syla", MODULE_MAIN)
        got = run([exe, "run", "main.syla"], cwd=project).stdout
        if lines(got) != ["81"]:
            fail("module VM program printed %r, expected ['81']" % lines(got))
        print("VM + module OK: 81")

        run([exe, "fmt", "main.syla", "--write"], cwd=project)
        first = open(os.path.join(project, "main.syla"), "rb").read()
        run([exe, "fmt", "main.syla", "--write"], cwd=project)
        second = open(os.path.join(project, "main.syla"), "rb").read()
        if first != second:
            fail("formatter is not idempotent")
        if b"Use module helpers" not in second:
            fail("formatter lost the module import")
        print("formatter OK (idempotent)")

        bytecode = "app.sylabc"
        run([exe, "build", "main.syla", "--target", "bytecode", "-o", bytecode], cwd=project)
        got = run([exe, "run", bytecode], cwd=project).stdout
        if lines(got) != ["81"]:
            fail("bytecode program printed %r, expected ['81']" % lines(got))
        print("bytecode OK: 81")

        wasm = "app.wasm"
        run([exe, "build", "main.syla", "--target", "wasm", "-o", wasm], cwd=project)
        wasm_bytes = open(os.path.join(project, wasm), "rb").read()
        if not wasm_bytes.startswith(b"\0asm"):
            fail("WASM artifact has no \\0asm header")
        print("WASM generation OK: %d bytes" % len(wasm_bytes))

        c_out = "app.c"
        run([exe, "build", "main.syla", "--target", "c", "-o", c_out], cwd=project)
        c_bytes = open(os.path.join(project, c_out), "rb").read()
        if len(c_bytes) == 0:
            fail("C emission produced an empty file")
        print("C emission OK: %d bytes" % len(c_bytes))

        c_exe = "app_c.exe" if windows else "app_c"
        run([exe, "build", "main.syla", "--target", "native-c", "-o", c_exe], cwd=project)
        got = run([os.path.join(project, c_exe)], cwd=project).stdout
        if lines(got) != ["81"]:
            fail("native-c program printed %r, expected ['81']" % lines(got))
        print("C99 native-c build+run OK: 81")

        write("generic.syla", GENERIC_MAIN)
        got = run([exe, "run", "generic.syla"], cwd=project).stdout
        if lines(got) != ["42", "42", "text"]:
            fail("generic impl program printed %r, expected ['42','42','text']" % lines(got))
        print("generic impl OK: 42, 42, text")

        native_exe = "app_native.exe" if windows else "app_native"
        run([exe, "build", "main.syla", "--target", "native", "-o", native_exe], cwd=project, timeout=300)
        got = run([os.path.join(project, native_exe)], cwd=project).stdout
        if lines(got) != ["81"]:
            fail("native program printed %r, expected ['81']" % lines(got))
        print("Rust-mediated native build+run OK: 81")
        print("QUALIFICATION_PASS version=%s platform=%s arch=%s" % (version, platform.system(), host_machine()))
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
