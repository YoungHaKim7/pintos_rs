#!/usr/bin/env python3
"""Self-contained QEMU runner for pintos_rs (both arm64 and x86_64).

x86_64 mode:
  Patches the kernel command line into the BIOS boot sector of os.dsk
  (4-byte little-endian argc at 0x17a, NUL-separated args in 128 bytes
  at 0x17e, 0xaa55 signature at 0x1fe) and boots it with qemu-system-x86_64.

arm64 mode:
  Writes the same 512-byte boot-args block to a temporary file loaded at
  physical 0x4007f000 via `-device loader`, boots build/arm64/kernel.elf
  on qemu-system-aarch64 (`-machine virt,gic-version=2 -cpu cortex-a53`),
  and attaches filesys/scratch/swap disks as VirtIO-MMIO block devices.

Usage:
  tools/pintos.py [--arch arm64|x86_64] [--kernel ELF] [--disk OS.DSK]
                  [--fs-disk MB] [--swap-disk MB] [-p HOST[:GUEST]]...
                  [--timeout SEC] [--gdb] [-- KERNEL-ARGS...]
"""

import argparse
import os
import platform
import signal
import struct
import subprocess
import sys
import tempfile

# Boot-args block offsets (shared between x86_64 MBR and aarch64 loader blob).
LOADER_ARG_CNT_OFF = 0x17A
LOADER_ARGS_OFF = 0x17E
LOADER_ARGS_LEN = 128
LOADER_SIG_OFF = 0x1FE

ARM64_BOOT_ARGS_ADDR = 0x4007F000

QEMU_X86_64 = "qemu-system-x86_64"
QEMU_AARCH64 = "qemu-system-aarch64"


def align512(data: bytes) -> bytes:
    if len(data) % 512:
        data += b"\0" * (512 - len(data) % 512)
    return data


def build_args_block(args: list[str], base: bytes | None = None) -> bytes:
    blob = b"".join(a.encode() + b"\0" for a in args)
    if len(blob) > LOADER_ARGS_LEN:
        sys.exit(f"pintos: kernel arguments exceed {LOADER_ARGS_LEN} bytes")
    if base is not None:
        data = bytearray(base)
        assert data[LOADER_SIG_OFF : LOADER_SIG_OFF + 2] == b"\x55\xaa", (
            "missing boot signature: not a loader disk image"
        )
    else:
        data = bytearray(512)
        data[LOADER_SIG_OFF : LOADER_SIG_OFF + 2] = b"\x55\xaa"
    data[LOADER_ARGS_OFF : LOADER_ARGS_OFF + LOADER_ARGS_LEN] = blob.ljust(
        LOADER_ARGS_LEN, b"\0"
    )
    struct.pack_into("<I", data, LOADER_ARG_CNT_OFF, len(args))
    return bytes(data)


def ensure_sparse_disk(path: str, mb: int) -> str:
    if not os.path.exists(path):
        with open(path, "wb") as f:
            f.truncate(mb * 1024 * 1024)
    return path


def attach_drives_x86_64(build: str, fs_mb: int, swap_mb: int, scratch: str | None) -> list[str]:
    """Creates sparse fs/swap images on demand; returns IDE -drive flags.
    Pintos IDE layout: index 0=OS, 1=filesys (0:1), 2=scratch (1:0), 3=swap (1:1).
    """
    drives = []
    if fs_mb > 0:
        path = ensure_sparse_disk(os.path.join(build, "filesys.dsk"), fs_mb)
        drives += ["-drive", f"file={path},format=raw,index=1,media=disk"]
    if scratch:
        drives += ["-drive", f"file={scratch},format=raw,index=2,media=disk"]
    if swap_mb > 0:
        path = ensure_sparse_disk(os.path.join(build, "swap.dsk"), swap_mb)
        drives += ["-drive", f"file={path},format=raw,index=3,media=disk"]
    return drives


def attach_drives_arm64(build: str, fs_mb: int, swap_mb: int, scratch: str | None) -> list[str]:
    """Attaches filesys/scratch/swap as VirtIO-MMIO v2 block devices tagged
    with their Pintos slot name (`hd0:1`, `hd1:0`, `hd1:1`) in `serial`."""
    drives = []
    if fs_mb > 0:
        path = ensure_sparse_disk(os.path.join(build, "filesys.dsk"), fs_mb)
        drives += [
            "-drive", f"if=none,id=hd01,file={path},format=raw",
            "-device", "virtio-blk-device,drive=hd01,serial=hd0:1",
        ]
    if scratch:
        drives += [
            "-drive", f"if=none,id=hd10,file={scratch},format=raw",
            "-device", "virtio-blk-device,drive=hd10,serial=hd1:0",
        ]
    if swap_mb > 0:
        path = ensure_sparse_disk(os.path.join(build, "swap.dsk"), swap_mb)
        drives += [
            "-drive", f"if=none,id=hd11,file={path},format=raw",
            "-device", "virtio-blk-device,drive=hd11,serial=hd1:1",
        ]
    return drives


def stage_scratch(puts: list[str]) -> tuple[str | None, list[str]]:
    """Writes the -p files into a scratch disk image (hd1:0)."""
    if not puts:
        return None, []
    staged: list[str] = []
    fd, path = tempfile.mkstemp(suffix=".dsk", prefix="scratch-")
    with os.fdopen(fd, "wb") as disk:
        for spec in puts:
            host, _, guest = spec.partition(":")
            guest = guest or os.path.basename(host)
            with open(host, "rb") as hf:
                data = hf.read()
            disk.write(b"PUT\0" + struct.pack("<I", len(data)) + b"\0" * 504)
            disk.write(align512(data))
            staged.append(guest)
    return path, staged


def default_arch() -> str:
    m = platform.machine().lower()
    if m in ("arm64", "aarch64"):
        return "arm64"
    return "x86_64"


def main() -> None:
    ap = argparse.ArgumentParser(add_help=False)
    ap.add_argument("--arch", choices=("arm64", "aarch64", "x86_64"), default=None)
    ap.add_argument("--kernel", default=None, help="ELF kernel path (arm64)")
    ap.add_argument("--disk", default=None, help="BIOS disk image path (x86_64)")
    ap.add_argument("--fs-disk", type=int, default=0, metavar="MB")
    ap.add_argument("--swap-disk", type=int, default=0, metavar="MB")
    ap.add_argument("--timeout", type=float, default=60.0, metavar="SEC")
    ap.add_argument("--gdb", action="store_true", help="wait for gdb on :1234")
    ap.add_argument(
        "-p", "--put-file", dest="puts", action="append", default=[],
        metavar="HOST[:GUEST]",
    )
    ap.add_argument("kernel_args", nargs="*", default=[])
    opts, passthrough = ap.parse_known_args()
    if passthrough:
        opts.kernel_args += [a for a in passthrough if a != "--"]

    # Determine architecture.
    arch = opts.arch
    if arch == "aarch64":
        arch = "arm64"
    if arch is None:
        if opts.kernel is not None:
            arch = "arm64"
        elif opts.disk is not None:
            arch = "x86_64"
        else:
            arch = default_arch()

    scratch, staged_guests = stage_scratch(opts.puts)

    # Kernel arguments: options first, then `put' actions, then remaining actions.
    kernel_args = list(opts.kernel_args)
    puts_at = len(kernel_args)
    for i, a in enumerate(kernel_args):
        if not a.startswith("-"):
            puts_at = i
            break
    put_actions = [x for g in staged_guests for x in ("put", g)]
    kernel_args[puts_at:puts_at] = put_actions

    temp_files: list[str] = []
    if scratch:
        temp_files.append(scratch)

    if arch == "x86_64":
        disk_path = os.path.abspath(opts.disk or "os.dsk")
        with open(disk_path, "rb") as f:
            image = f.read()
        run_path = disk_path + ".run"
        with open(run_path, "wb") as f:
            f.write(build_args_block(kernel_args, base=image))

        build = os.path.dirname(disk_path)
        cmd = [
            QEMU_X86_64,
            "-drive", f"file={run_path},format=raw,index=0,media=disk",
            *attach_drives_x86_64(build, opts.fs_disk, opts.swap_disk, scratch),
            "-display", "none",
            "-serial", "stdio",
            "-monitor", "none",
            "-no-reboot",
            "-m", "128M",
        ]
    else:
        kernel_path = os.path.abspath(opts.kernel or "kernel.elf")
        build = os.path.dirname(kernel_path)
        fd, args_path = tempfile.mkstemp(suffix=".bin", prefix="pintos-args-")
        with os.fdopen(fd, "wb") as f:
            f.write(build_args_block(kernel_args))
        temp_files.append(args_path)

        cmd = [
            QEMU_AARCH64,
            "-machine", "virt,gic-version=2",
            "-cpu", "cortex-a53",
            "-m", "128M",
            "-global", "virtio-mmio.force-legacy=false",
            "-kernel", kernel_path,
            "-device", f"loader,file={args_path},addr=0x{ARM64_BOOT_ARGS_ADDR:x}",
            *attach_drives_arm64(build, opts.fs_disk, opts.swap_disk, scratch),
            "-display", "none",
            "-serial", "stdio",
            "-monitor", "none",
            "-no-reboot",
        ]

    if opts.gdb:
        cmd += ["-S", "-gdb", "tcp::1234"]

    try:
        proc = subprocess.Popen(cmd, start_new_session=True)
        try:
            rc = proc.wait(timeout=opts.timeout)
        except subprocess.TimeoutExpired:
            print(
                f"\npintos: timeout after {opts.timeout:g}s, killing QEMU",
                file=sys.stderr,
            )
            try:
                os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
            sys.exit(1)
        sys.exit(rc)
    finally:
        for p in temp_files:
            try:
                os.unlink(p)
            except OSError:
                pass


if __name__ == "__main__":
    main()
