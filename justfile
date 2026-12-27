# pintos_rs — multi-arch build & QEMU runner (arm64 + x86_64, macOS + Linux)
#
# Quick start:
#   just build-arm64            # build ARM64 kernel (build/arm64/kernel.elf)
#   just build-x86_64           # build x86_64 kernel + MBR disk (build/x86_64/os.dsk)
#   just build-all              # build both ARM64 and x86_64 OSes
#   just run-arm64 ARGS...      # run ARM64 OS in QEMU
#   just run-x86_64 ARGS...     # run x86_64 OS in QEMU
#   just runt-arm64 TEST        # run a threads test on ARM64
#   just runt-x86_64 TEST       # run a threads test on x86_64
#   just test-arm64             # run all 18 threads tests + FAT check on ARM64
#   just test-x86_64            # run all 18 threads tests + FAT check on x86_64
#   just test-all               # run full test suite on BOTH ARM64 and x86_64
#   just gdb-arm64 / gdb-x86_64 # boot QEMU paused for GDB on :1234
#   just clean

pintos_util := "tools/pintos.py"

# Default build: builds both compatible OSes (arm64 + x86_64).
build: build-all

# Build BOTH ARM64 and x86_64 operating systems.
build-all: build-arm64 build-x86_64

# ---------------------------------------------------------------------------
# ARM64 (aarch64-unknown-none, QEMU virt)
# ---------------------------------------------------------------------------
build-arm64:
    #!/bin/sh
    set -e
    mkdir -p build/arm64
    cargo build --target aarch64-unknown-none
    cp target/aarch64-unknown-none/debug/pintos_rs build/arm64/kernel.elf
    echo "arm64 kernel built: build/arm64/kernel.elf"

build-arm64-release:
    #!/bin/sh
    set -e
    mkdir -p build/arm64
    cargo build --release --target aarch64-unknown-none
    cp target/aarch64-unknown-none/release/pintos_rs build/arm64/kernel.elf
    echo "arm64 release kernel built: build/arm64/kernel.elf"

run-arm64 *ARGS: build-arm64
    exec python3 {{pintos_util}} --arch arm64 --kernel build/arm64/kernel.elf --fs-disk=4 --swap-disk=4 -- {{ARGS}}

runt-arm64 TEST: build-arm64
    exec python3 {{pintos_util}} --arch arm64 --kernel build/arm64/kernel.elf --fs-disk=4 --swap-disk=4 -- -q -threads-tests run {{TEST}}

test-arm64: build-arm64
    python3 tools/check.py --arch arm64 --fs-smoke --all

gdb-arm64: build-arm64
    exec python3 {{pintos_util}} --arch arm64 --kernel build/arm64/kernel.elf --gdb --fs-disk=4 --swap-disk=4 -- -q

# ---------------------------------------------------------------------------
# x86_64 (targets/x86_64-pintos.json, QEMU PC BIOS + MBR loader)
# Works on macOS (Homebrew LLVM clang + rust-lld + llvm-objcopy) and Linux.
# ---------------------------------------------------------------------------
build-x86_64:
    #!/bin/sh
    set -e
    mkdir -p build/x86_64
    RUSTC_BOOTSTRAP=1 cargo build --target targets/x86_64-pintos.json -Z build-std=core -Z json-target-spec
    cp target/x86_64-pintos/debug/pintos_rs build/x86_64/kernel.elf

    # Locate cross-capable tools (macOS Homebrew LLVM or Linux GNU binutils).
    if [ -x /opt/homebrew/opt/llvm/bin/llvm-objcopy ]; then
        OBJCOPY=/opt/homebrew/opt/llvm/bin/llvm-objcopy
    elif [ -x /usr/local/opt/llvm/bin/llvm-objcopy ]; then
        OBJCOPY=/usr/local/opt/llvm/bin/llvm-objcopy
    elif command -v llvm-objcopy >/dev/null 2>&1; then
        OBJCOPY=llvm-objcopy
    else
        OBJCOPY=objcopy
    fi

    if [ "$(uname -s)" = "Linux" ] && [ "$(uname -m)" = "x86_64" ]; then
        CC_CMD="gcc"
        LD_CMD="ld -N -e start -Ttext 0x7c00"
    elif [ -x /opt/homebrew/opt/llvm/bin/clang ]; then
        CC_CMD="/opt/homebrew/opt/llvm/bin/clang --target=x86_64-unknown-none-elf"
        LD_CMD="rust-lld -flavor gnu -N -e start --image-base=0x7c00 -Ttext=0x7c00"
    elif [ -x /usr/local/opt/llvm/bin/clang ]; then
        CC_CMD="/usr/local/opt/llvm/bin/clang --target=x86_64-unknown-none-elf"
        LD_CMD="rust-lld -flavor gnu -N -e start --image-base=0x7c00 -Ttext=0x7c00"
    else
        CC_CMD="clang --target=x86_64-unknown-none-elf"
        LD_CMD="rust-lld -flavor gnu -N -e start --image-base=0x7c00 -Ttext=0x7c00"
    fi

    $OBJCOPY -O binary -R .note -R .comment -S build/x86_64/kernel.elf build/x86_64/kernel.bin
    SIZE=$(wc -c < build/x86_64/kernel.bin | tr -d ' ')
    PAGES=$(( (SIZE + 4095) / 4096 ))
    PAD=$(( PAGES * 4096 - SIZE ))
    [ "$PAD" -ne 0 ] && dd if=/dev/zero bs=1 count=$PAD >> build/x86_64/kernel.bin 2>/dev/null
    echo "x86_64 kernel.bin: $SIZE bytes, KERNEL_LOAD_PAGES=$PAGES"

    $CC_CMD -c -DKERNEL_LOAD_PAGES=$PAGES -I asm/include -o build/x86_64/loader.o asm/loader.S
    $LD_CMD -o build/x86_64/loader.elf build/x86_64/loader.o
    $OBJCOPY -O binary -R .note.gnu.property build/x86_64/loader.elf build/x86_64/loader.bin
    python3 -c 'import sys; f=open(sys.argv[1],"r+b"); f.truncate(512)' build/x86_64/loader.bin
    cat build/x86_64/loader.bin build/x86_64/kernel.bin > build/x86_64/os.dsk
    cp build/x86_64/os.dsk build/os.dsk
    echo "x86_64 image built: build/x86_64/os.dsk"

run-x86_64 *ARGS: build-x86_64
    exec python3 {{pintos_util}} --arch x86_64 --disk build/x86_64/os.dsk --fs-disk=4 --swap-disk=4 -- {{ARGS}}

runt-x86_64 TEST: build-x86_64
    exec python3 {{pintos_util}} --arch x86_64 --disk build/x86_64/os.dsk --fs-disk=4 --swap-disk=4 -- -q -threads-tests run {{TEST}}

test-x86_64: build-x86_64
    python3 tools/check.py --arch x86_64 --fs-smoke --all

gdb-x86_64: build-x86_64
    exec python3 {{pintos_util}} --arch x86_64 --disk build/x86_64/os.dsk --gdb --fs-disk=4 --swap-disk=4 -- -q

# ---------------------------------------------------------------------------
# Convenience host-default aliases & full cross-arch verification
# ---------------------------------------------------------------------------
run *ARGS: build-arm64
    exec python3 {{pintos_util}} --arch arm64 --kernel build/arm64/kernel.elf --fs-disk=4 --swap-disk=4 -- {{ARGS}}

runt TEST: build-arm64
    exec python3 {{pintos_util}} --arch arm64 --kernel build/arm64/kernel.elf --fs-disk=4 --swap-disk=4 -- -q -threads-tests run {{TEST}}

test-all: build-all
    python3 tools/check.py --arch both --fs-smoke --all

clean:
    cargo clean
    rm -rf build
