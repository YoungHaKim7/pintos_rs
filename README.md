# pintos_rs

A multi-architecture Rust port of the KAIST Pintos teaching operating system, supporting **both ARM64 (`aarch64`) and x86_64** from a single shared kernel codebase and building/running natively on **macOS (Apple Silicon / Intel)** and **Linux**.

## Supported Targets

| Target | Architecture | QEMU Machine | Boot / Loader | Disk Driver | UART / Timer / IRQ / Poweroff |
| --- | --- | --- | --- | --- | --- |
| **ARM64** | `aarch64-unknown-none` | `qemu-system-aarch64 -machine virt,gic-version=2 -cpu cortex-a53` | ELF (`build/arm64/kernel.elf`) + boot-args loader | VirtIO-MMIO v2 Block | PL011 / ARM Generic Timer / GICv2 / PSCI |
| **x86_64** | `targets/x86_64-pintos.json` | `qemu-system-x86_64` | BIOS MBR (`asm/loader.S`) + `build/x86_64/os.dsk` | ATA (IDE) PIO | 16550A / 8254 PIT / 8259A PIC / ACPI `0x604` |

Both OSes share the same kernel core: preemptive thread scheduler with priority scheduling & priority donation, MLFQS, semaphores/locks/condvars, buddy/bitmap page & slab allocators, FAT filesystem, ELF64 user-process loader (`EM_AARCH64` & `EM_X86_64`), syscall interface (`svc #0` on ARM64, `syscall` on x86_64), and the 18-test threads suite.

## Prerequisites (macOS)

```bash
brew install llvm qemu just
rustup target add aarch64-unknown-none
rustup component add rust-src
```

## Build & Run

```bash
# Build both compatible OSes (arm64 + x86_64)
just build-all

# Build individually
just build-arm64          # -> build/arm64/kernel.elf
just build-x86_64         # -> build/x86_64/os.dsk (and build/os.dsk)

# Run a threads test in QEMU
just runt-arm64 alarm-single
just runt-x86_64 alarm-single

# Run arbitrary kernel command-line arguments
just run-arm64 "-q -f ls"
just run-x86_64 "-q -f ls"

# Run the full 18-test threads suite + FAT filesystem check
just test-arm64
just test-x86_64
just test-all             # verifies BOTH arm64 and x86_64

# Debug with GDB on :1234
just gdb-arm64
just gdb-x86_64
```
