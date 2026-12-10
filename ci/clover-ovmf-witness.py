"""Prove the Clover menu rendered in OVMF; all writable media is disposable."""
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import time

scratch = Path(sys.argv[1]).resolve()
code = Path(sys.argv[2]).resolve()
assert scratch.is_dir()
for rel in ("vars.fd", "boot.img"):
    f = scratch / rel
    assert f.is_file() and not f.is_symlink()
screen = scratch / "screen.ppm"
sock = scratch / "qmp.sock"
with (scratch / "qemu.log").open("wb") as log:
    vm = subprocess.Popen(
        [
            "qemu-system-x86_64", "-machine", "q35,accel=tcg", "-m", "384",
            "-display", "none", "-vga", "std", "-nic", "none", "-serial", "none",
            "-monitor", "none", "-no-reboot",
            "-drive", "if=pflash,format=raw,unit=0,readonly=on,file=" + str(code),
            "-drive", "if=pflash,format=raw,unit=1,file=" + str(scratch / "vars.fd"),
            "-drive", "if=none,id=media,format=raw,file=" + str(scratch / "boot.img"),
            "-device", "qemu-xhci,id=xhci",
            "-device", "usb-storage,bus=xhci.0,drive=media,bootindex=1",
            "-qmp", "unix:" + str(sock) + ",server=on,wait=off",
        ],
        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
    )
    try:
        deadline = time.monotonic() + 105
        while not sock.exists() and time.monotonic() < deadline and vm.poll() is None:
            time.sleep(0.25)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
            conn.settimeout(5)
            conn.connect(str(sock))
            with conn.makefile("rwb", buffering=0) as handle:
                assert "QMP" in json.loads(handle.readline())

                def qmp(command, args=None):
                    request = {"execute": command, "id": 1}
                    if args is not None:
                        request["arguments"] = args
                    handle.write(json.dumps(request).encode() + b"\n")
                    while True:
                        line = handle.readline()
                        if not line:
                            raise RuntimeError("QMP connection closed")
                        value = json.loads(line)
                        if value.get("id") == 1:
                            return value

                assert "return" in qmp("qmp_capabilities")
                seen = set()
                while time.monotonic() < deadline and vm.poll() is None:
                    shot = qmp("screendump", {"filename": str(screen)})
                    if "return" in shot and screen.exists():
                        out = subprocess.run(
                            ["tesseract", str(screen), "stdout", "--psm", "11"],
                            capture_output=True, text=True, timeout=6, check=False,
                        ).stdout
                        if out.strip() and out not in seen:
                            seen.add(out)
                            print("Guest screen:", out.strip(), flush=True)
                        if re.search(r"\bClover\b", out, re.I) and re.search(
                            r"5176|\boptions\b|\bboot manager\b|\bexit\b|\breboot\b|\brestart\b",
                            out, re.I
                        ):
                            print("Clover menu rendered in isolated OVMF.")
                            break
                    time.sleep(4)
                else:
                    raise RuntimeError("Clover menu was not observed in this VM.")
    except BaseException:
        print((scratch / "qemu.log").read_text(errors="replace")[-5000:], file=sys.stderr)
        if screen.is_file() and "RUNNER_TEMP" in os.environ:
            target = Path(os.environ["RUNNER_TEMP"]) / "clover-ovmf-last-screen.ppm"
            target.write_bytes(screen.read_bytes())
        raise
    finally:
        if vm.poll() is None:
            vm.terminate()
            try:
                vm.wait(4)
            except subprocess.TimeoutExpired:
                vm.kill()
                vm.wait()
