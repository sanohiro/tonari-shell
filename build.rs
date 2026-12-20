use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(tonari_static_unwind)");
    if env::var("HOST") != env::var("TARGET")
        || env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
        || env::var("PROFILE").as_deref() != Ok("release")
    {
        return;
    }

    // Resolve libstd's unwind references before its -lgcc_s. The system
    // linker can then omit a shared object on every shell launch. Keep the
    // normal Rust link on systems without the compiler's static archive.
    println!("cargo:rerun-if-env-changed=RUSTC_LINKER");
    let driver = env::var_os("RUSTC_LINKER").unwrap_or_else(|| "cc".into());
    if let Ok(output) = Command::new(driver)
        .arg("-print-file-name=libgcc_eh.a")
        .output()
        && output.status.success()
        && let Ok(name) = std::str::from_utf8(&output.stdout)
        && let path = Path::new(name.trim_end())
        && path.is_absolute()
        && path.is_file()
    {
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rustc-cfg=tonari_static_unwind");
    }
}
