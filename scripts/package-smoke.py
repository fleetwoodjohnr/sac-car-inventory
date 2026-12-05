#!/usr/bin/env python3
"""Install every package the way a person would, run the installed program's --self-test
(database, both Buyer's Guide forms, the built-in web app, OCR models), then uninstall.

    python scripts/package-smoke.py target/release/bundle

Linux: the AppImage runs directly; the RPM is installed with dnf in a Fedora container.
Windows: the NSIS installer (per user) and the MSI (per machine) are installed silently.
"""

import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

PRODUCT = "Surratt Auto Inventory Manager"
EXE = "sac-inventory"


def run(cmd, **kw):
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(cmd, check=True, timeout=900, **kw)


def check(result_file):
    with open(result_file) as f:
        r = json.load(f)
    print("  self-test:", r, flush=True)
    assert r["integrity"] == "ok" and r["server"] == "ok", r
    assert r["ocr"] is True, "the OCR models aren't in the package"


def self_test(exe):
    data = tempfile.mkdtemp(prefix="sac-smoke-")
    try:
        run([exe, "--self-test"], env={**os.environ, "SAC_DATA_DIR": data, "APPIMAGE_EXTRACT_AND_RUN": "1"})
        check(os.path.join(data, "self-test.json"))
    finally:
        shutil.rmtree(data, ignore_errors=True)


def one(pattern):
    # Tauri keeps its own helper AppImages in bundle/appimage/tools/.
    found = [f for f in glob.glob(pattern, recursive=True) if f"{os.sep}tools{os.sep}" not in f and "/tools/" not in f]
    assert len(found) == 1, f"expected one {pattern}, found {found}"
    return os.path.abspath(found[0])


def linux(bundle):
    appimage = one(f"{bundle}/**/*.AppImage")
    os.chmod(appimage, 0o755)
    self_test(appimage)

    rpm = one(f"{bundle}/**/*.rpm")
    script = (
        "set -e; P=\"/pkg/$(basename \"$RPM\")\"; dnf install -y \"$P\" >/dev/null; "
        # A new install gets an install id (fresh start after a reinstall); removing forgets it.
        "test -s /var/lib/com.surrattauto.inventory/install-id; "
        f"command -v {EXE}; d=$(mktemp -d); SAC_DATA_DIR=$d {EXE} --self-test; cp $d/self-test.json /out/; "
        "dnf remove -y \"$(rpm -qp --qf '%{NAME}' \"$P\")\" >/dev/null; "
        f"hash -r; test ! -e /var/lib/com.surrattauto.inventory; ! command -v {EXE}"
    )
    out = tempfile.mkdtemp(prefix="sac-rpm-")
    engine = shutil.which("docker") or shutil.which("podman")
    assert engine, "the RPM test needs Docker or Podman"
    run([engine, "run", "--rm", "--security-opt", "label=disable", "-e", f"RPM={rpm}", "-v", f"{os.path.dirname(rpm)}:/pkg:ro", "-v", f"{out}:/out", "docker.io/library/fedora:latest", "bash", "-c", script])
    check(os.path.join(out, "self-test.json"))


def find_exe(roots):
    for root in roots:
        hits = glob.glob(os.path.join(root, "**", f"{EXE}.exe"), recursive=True)
        if hits:
            return hits[0]
    raise AssertionError(f"{EXE}.exe not found under {roots}")


def windows(bundle):
    local = os.environ["LOCALAPPDATA"]
    pf = os.environ.get("ProgramFiles", r"C:\Program Files")

    nsis = one(f"{bundle}/**/*-setup.exe")
    run([nsis, "/S"])
    exe = find_exe([os.path.join(local, PRODUCT), os.path.join(local, "Programs", PRODUCT)])
    self_test(exe)
    # Uninstalling from Settings > Apps pre-ticks "Delete the application data".
    key = rf"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{PRODUCT}"
    reg = subprocess.run(["reg", "query", key, "/v", "UninstallString"], capture_output=True, text=True, check=True).stdout
    assert "/DELETEAPPDATA" in reg, reg
    run([os.path.join(os.path.dirname(exe), "uninstall.exe"), "/S"])
    # The NSIS uninstaller relaunches itself from a temp copy and returns at once: wait for it.
    for _ in range(120):
        if not os.path.exists(exe):
            break
        time.sleep(1)
    assert not os.path.exists(exe), "the NSIS uninstaller didn't remove the app"

    msi = one(f"{bundle}/**/*.msi")
    log = os.path.abspath("msi-install.log")
    run(["msiexec", "/i", msi, "/qn", "/norestart", "/l*v", log])
    with open(log, "rb") as f:
        raw = f.read()
    lines = raw.decode("utf-16" if raw[:2] == b"\xff\xfe" else "latin-1", errors="replace").splitlines()
    # The MSI reuses a previous install folder if the registry remembers one: ask the log.
    dirs = [l.split(" = ", 1)[1].strip() for l in lines if "Property(S): INSTALLDIR = " in l]
    try:
        exe = find_exe(dirs[-1:] + [os.path.join(pf, PRODUCT)])
    except AssertionError:
        print("\n".join(l for l in lines if "INSTALLDIR" in l or "Return value 3" in l or "Error" in l)[-4000:])
        raise
    print("  MSI installed to", os.path.dirname(exe), flush=True)
    self_test(exe)
    run(["msiexec", "/x", msi, "/qn", "/norestart"])


if __name__ == "__main__":
    bundle = sys.argv[1] if len(sys.argv) > 1 else "target/release/bundle"
    (windows if os.name == "nt" else linux)(bundle)
    print("package smoke test passed")
