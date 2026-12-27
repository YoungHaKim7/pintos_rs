// Build script for the pintos_rs kernel (x86_64 & aarch64).
//
// Responsibilities:
//  1. Detect target architecture (CARGO_CFG_TARGET_ARCH) and locate a
//     cross-capable C preprocessor + assembler (clang or gcc) that works on
//     both macOS (Apple Silicon / Intel) and Linux.
//  2. Preprocess the architecture's linker script (`kernel.lds.S`) into
//     `$OUT_DIR/kernel.lds`.
//  3. Assemble the architecture's `.S` files into ELF objects and pass them
//     directly to the linker so `_start` is always retained.
//  4. Emit linker arguments (`-T`, `-nostdlib`, etc.).

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("failed to spawn command");
    if !status.success() {
        panic!("command failed: {:?}", cmd);
    }
}

/// Find a C compiler/assembler that can target bare-metal ELF for `arch`.
/// Returns `(program_path, extra_target_args)`.
fn find_cc(arch: &str) -> (PathBuf, Vec<String>) {
    // Allow explicit override via environment variable.
    let env_key = match arch {
        "x86_64" => "PINTOS_X86_64_CC",
        "aarch64" => "PINTOS_AARCH64_CC",
        _ => "CC",
    };
    if let Ok(val) = env::var(env_key) {
        return (PathBuf::from(val), Vec::new());
    }

    let clang_target = match arch {
        "x86_64" => "x86_64-unknown-none-elf",
        "aarch64" => "aarch64-unknown-none-elf",
        other => panic!("unsupported target arch: {}", other),
    };

    // On Linux with matching host arch, system `gcc` works natively.
    let host_os = env::consts::OS;
    let host_arch = env::consts::ARCH;
    if host_os == "linux" && host_arch == arch {
        if Command::new("gcc").arg("--version").output().is_ok() {
            return (PathBuf::from("gcc"), Vec::new());
        }
    }

    // Prefer cross-capable LLVM clang (works on macOS and Linux for both arches).
    let clang_candidates = [
        "/opt/homebrew/opt/llvm/bin/clang",
        "/usr/local/opt/llvm/bin/clang",
        "clang",
    ];
    for cand in clang_candidates {
        if let Ok(out) = Command::new(cand).arg("--version").output() {
            if out.status.success() {
                // Verify it's not Apple clang failing on ELF targets, or test `--target=...`.
                let probe = Command::new(cand)
                    .arg(format!("--target={clang_target}"))
                    .arg("-x")
                    .arg("assembler")
                    .arg("-c")
                    .arg("-o")
                    .arg("/dev/null")
                    .arg("/dev/null")
                    .output();
                if let Ok(p) = probe {
                    if p.status.success() {
                        return (
                            PathBuf::from(cand),
                            vec![format!("--target={clang_target}")],
                        );
                    }
                }
            }
        }
    }

    // Fallback to GNU cross compilers.
    let gcc_candidates: &[&str] = match arch {
        "x86_64" => &["x86_64-elf-gcc", "x86_64-linux-gnu-gcc", "gcc"],
        "aarch64" => &["aarch64-elf-gcc", "aarch64-linux-gnu-gcc", "gcc"],
        _ => &["gcc"],
    };
    for cand in gcc_candidates {
        if let Ok(out) = Command::new(cand).arg("--version").output() {
            if out.status.success() {
                return (PathBuf::from(cand), Vec::new());
            }
        }
    }

    panic!(
        "No suitable ELF assembler/compiler found for {arch}. \
         Install Homebrew LLVM (`brew install llvm`) on macOS or gcc on Linux, \
         or set {env_key}."
    );
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let asm = manifest.join("asm");
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=asm/");
    println!("cargo:rerun-if-env-changed=PINTOS_X86_64_CC");
    println!("cargo:rerun-if-env-changed=PINTOS_AARCH64_CC");

    let (cc, target_args) = find_cc(&target_arch);

    match target_arch.as_str() {
        "x86_64" => {
            println!("cargo:rerun-if-changed=asm/include/threads/loader.h");
            println!("cargo:rerun-if-changed=asm/kernel.lds.S");
            println!("cargo:rerun-if-changed=asm/start.S");
            println!("cargo:rerun-if-changed=asm/intr-stubs.S");
            println!("cargo:rerun-if-changed=asm/syscall-entry.S");

            // 1. Linker script: asm/kernel.lds.S -> kernel.lds
            let lds = out_dir.join("kernel.lds");
            let mut cmd = Command::new(&cc);
            cmd.args(&target_args)
                .arg("-P")
                .arg("-E")
                .arg("-x")
                .arg("c")
                .arg("-I")
                .arg(asm.join("include"))
                .arg("-o")
                .arg(&lds)
                .arg(asm.join("kernel.lds.S"));
            run(&mut cmd);

            // 2. Assemble x86_64 kernel .S files
            let asm_sources = ["start.S", "intr-stubs.S", "syscall-entry.S"];
            for src in asm_sources {
                let obj = out_dir.join(src.replace(".S", ".o"));
                let mut cmd = Command::new(&cc);
                cmd.args(&target_args)
                    .arg("-c")
                    .arg("-mcmodel=large")
                    .arg("-mno-red-zone")
                    .arg("-mno-sse")
                    .arg("-I")
                    .arg(asm.join("include"))
                    .arg("-o")
                    .arg(&obj)
                    .arg(asm.join(src));
                run(&mut cmd);
                println!("cargo:rustc-link-arg={}", obj.display());
            }

            // 3. Link args
            println!("cargo:rustc-link-arg=-T{}", lds.display());
            println!("cargo:rustc-link-arg=--no-relax");
            println!("cargo:rustc-link-arg=-nostdlib");
        }
        "aarch64" => {
            let asm_arm = asm.join("aarch64");
            println!("cargo:rerun-if-changed=asm/aarch64/kernel.lds.S");
            println!("cargo:rerun-if-changed=asm/aarch64/start.S");
            println!("cargo:rerun-if-changed=asm/aarch64/vectors.S");

            // 1. Linker script: asm/aarch64/kernel.lds.S -> kernel.lds
            let lds = out_dir.join("kernel.lds");
            let mut cmd = Command::new(&cc);
            cmd.args(&target_args)
                .arg("-P")
                .arg("-E")
                .arg("-x")
                .arg("c")
                .arg("-o")
                .arg(&lds)
                .arg(asm_arm.join("kernel.lds.S"));
            run(&mut cmd);

            // 2. Assemble aarch64 kernel .S files
            let asm_sources = ["start.S", "vectors.S"];
            for src in asm_sources {
                let obj = out_dir.join(src.replace(".S", ".o"));
                let mut cmd = Command::new(&cc);
                cmd.args(&target_args)
                    .arg("-c")
                    .arg("-o")
                    .arg(&obj)
                    .arg(asm_arm.join(src));
                run(&mut cmd);
                println!("cargo:rustc-link-arg={}", obj.display());
            }

            // 3. Link args
            println!("cargo:rustc-link-arg=-T{}", lds.display());
            println!("cargo:rustc-link-arg=-nostdlib");
        }
        other => panic!("unsupported target_arch: {}", other),
    }

    let _ = Path::new("build").metadata();
}
