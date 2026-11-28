use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn find_resource_compiler() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("RC") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }

    for directory in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        for executable in ["llvm-rc.exe", "rc.exe", "llvm-rc", "rc"] {
            let candidate = directory.join(executable);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/windows/RustEngineFNF.ico");

    // Android gets its launcher icon from android/res and does not need a PE resource.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("assets/icons/windows/RustEngineFNF.ico");
    if !icon.is_file() {
        println!(
            "cargo:warning=Windows application icon is missing; building without an embedded icon."
        );
        return;
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc_file = out_dir.join("rust_engine_icon.rc");
    let res_file = out_dir.join("rust_engine_icon.res");
    let icon_path = icon.to_string_lossy().replace('\\', "\\\\");
    let rc_contents = format!("RUST_ENGINE_ICON ICON \"{}\"\n", icon_path);
    fs::write(&rc_file, rc_contents).expect("could not write Windows icon resource script");

    let Some(compiler) = find_resource_compiler() else {
        println!(
            "cargo:warning=llvm-rc.exe or rc.exe was not found; building without an embedded icon."
        );
        return;
    };

    let status = Command::new(&compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .unwrap_or_else(|error| panic!("failed to launch {}: {error}", compiler.display()));

    if !status.success() || !res_file.is_file() {
        panic!("Windows icon resource compilation failed with {status}");
    }

    // The MSVC linker accepts the .res input alongside the Rust object files.
    println!(
        "cargo:rustc-link-arg-bin=rust-engine-fnf={}",
        res_file.display()
    );

    println!("cargo:rerun-if-changed={}", icon.display());
}
