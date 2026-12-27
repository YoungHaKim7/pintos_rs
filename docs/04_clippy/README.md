- Fixed all Clippy and compiler lint errors across the build script and both `aarch64` and `x86_64` kernel targets.

### Summary of Changes
- **Build & Cargo configuration**
  - [build.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/build.rs): Collapsed the 4 nested `if` / `if let` blocks (`clippy::collapsible_if`).
  - [Cargo.toml](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/Cargo.toml): Added `[[bin]]` with `test = false` and `bench = false` so `--all-targets` does not attempt to link the `test` crate on bare-metal `#![no_std]` targets.
- **Core kernel & `lib/`**
  - [src/main.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/main.rs): Added `#![allow(special_module_name)]` for `mod lib;`, replaced deprecated `info.payload()` with `info.message().as_str()`, and used `core::hint::spin_loop()` in the panic halt loop.
  - [src/lib/debug.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/lib/debug.rs): Removed `extern "C"` from Rust-only `debug_panic` (`improper_ctypes_definitions`) and replaced `loop {}` with `core::hint::spin_loop()`.
  - [src/lib/string.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/lib/string.rs): Added `#[allow(suspicious_runtime_symbol_definitions)]` on the exported `memcpy`, `memcmp`, and `memset` symbols.
  - [src/lib/kernel/list.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/lib/kernel/list.rs), [src/lib/random.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/lib/random.rs): Replaced manual swaps with `core::ptr::swap` (also safe when pointers alias).
  - [src/lib/kernel/bitmap.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/lib/kernel/bitmap.rs), [src/filesys/inode.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/filesys/inode.rs), [src/threads/malloc.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/threads/malloc.rs), [src/threads/palloc.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/threads/palloc.rs): Replaced manual ceiling division with `.div_ceil()`.
- **Devices, filesys, threads, userprog, and tests**
  - Replaced `b"...\0".as_ptr()` with `c"...".as_ptr().cast()` across `devices/`, `filesys/`, `tests/`, `threads/`, and `userprog/`.
  - Fixed overflow check in [src/userprog/process.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/userprog/process.rs) using `checked_add` (`clippy::panicking_overflow_checks`).
  - Fixed unreachable spin loop in `power_off` on `aarch64` ([src/threads/init.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/threads/init.rs)), function-to-integer casts ([src/threads/thread.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/threads/thread.rs), [src/userprog/syscall.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/userprog/syscall.rs)), null pointer comparisons in [src/threads/synch.rs](file:///Users/gy/my_projects/Rust_lang/9999/pintos_rs/src/threads/synch.rs), unnecessary casts/unsafe/imports/assignments, range checks, `is_multiple_of`, `saturating_sub`, operator precedence, and collapsible `if`s across the remaining files.

### Verification
- `cargo clippy --all-features --all-targets -- -D warnings` (default `aarch64-unknown-none`): passed cleanly.
- `RUSTC_BOOTSTRAP=1 cargo clippy --all-features --all-targets --target targets/x86_64-pintos.json -Z build-std=core -Z json-target-spec -- -D warnings`: passed cleanly.
- `cargo build` for both `aarch64-unknown-none` and `targets/x86_64-pintos.json`: passed cleanly.
