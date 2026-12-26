use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let assets_dir = manifest_dir.join("assets");
    let rc_path = assets_dir.join("rmst.rc");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed={}", rc_path.display());
    println!("cargo:rerun-if-changed={}", assets_dir.join("rmst.manifest").display());
    println!("cargo:rerun-if-changed={}", assets_dir.join("AppIcon.ico").display());
    println!("cargo:rerun-if-changed={}", assets_dir.join("TrayIcon.ico").display());

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();

    if target_env == "msvc" {
        let res_path = out_dir.join("rmst.res");
        if let Ok(status) = Command::new("rc.exe")
            .arg("/nologo")
            .arg(format!("/fo{}", res_path.display()))
            .arg(&rc_path)
            .current_dir(&assets_dir)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bin=RMST={}", res_path.display());
            }
        }
    } else {
        let prefix = if target.starts_with("aarch64") {
            "aarch64-w64-mingw32"
        } else {
            "x86_64-w64-mingw32"
        };
        let windres = env::var("WINDRES").unwrap_or_else(|_| {
            if cfg!(target_os = "windows") {
                "windres".to_string()
            } else {
                format!("{prefix}-windres")
            }
        });
        let obj_path = out_dir.join("rmst_res.o");
        if let Ok(status) = Command::new(&windres)
            .arg("-i")
            .arg(&rc_path)
            .arg("-o")
            .arg(&obj_path)
            .arg("-O")
            .arg("coff")
            .current_dir(&assets_dir)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bin=RMST={}", obj_path.display());
            }
        }
    }
}
