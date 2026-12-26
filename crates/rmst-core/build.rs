use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/rmst-core -> repo root");

    let c_src = manifest_dir.join("csrc/ort_bridge.c");
    let ort_include = repo_root.join("runtime/onnxruntime/include");

    println!("cargo:rerun-if-changed={}", c_src.display());
    println!(
        "cargo:rerun-if-changed={}",
        ort_include.join("onnxruntime_c_api.h").display()
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if env::var("RMST_CHECK_ONLY").as_deref() == Ok("1") {
        return;
    }

    if target_os == "windows" {
        build_windows(&c_src, &ort_include, &out_dir, &target, &target_env);
    } else if target_os == "macos" {
        build_macos(&c_src, &ort_include, &out_dir, &target);
    } else {
        build_unix(&c_src, &ort_include, &out_dir);
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=ort_bridge");
}

fn build_macos(c_src: &Path, ort_include: &Path, out_dir: &Path, target: &str) {
    let obj_path = out_dir.join("ort_bridge.o");
    let lib_path = out_dir.join("libort_bridge.a");

    let arch = if target.starts_with("aarch64") {
        "arm64"
    } else {
        "x86_64"
    };

    let clang = if let Ok(dev) = env::var("DEVELOPER_DIR") {
        let p = PathBuf::from(&dev).join("usr/bin/clang");
        if p.exists() {
            p.to_string_lossy().into_owned()
        } else {
            "clang".to_string()
        }
    } else {
        "clang".to_string()
    };

    let mut cmd = Command::new(&clang);
    cmd.arg("-c")
        .arg("-O2")
        .arg("-fPIC")
        .arg("-arch")
        .arg(arch)
        .arg("-mmacosx-version-min=13.0")
        .arg("-I")
        .arg(ort_include)
        .arg(c_src)
        .arg("-o")
        .arg(&obj_path);

    if let Ok(sdk) = env::var("SDKROOT") {
        if !sdk.is_empty() {
            cmd.arg("-isysroot").arg(sdk);
        }
    } else if let Ok(out) = Command::new("xcrun").args(["--show-sdk-path"]).output() {
        if out.status.success() {
            let sdk = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !sdk.is_empty() {
                cmd.arg("-isysroot").arg(sdk);
            }
        }
    } else if PathBuf::from("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk").exists() {
        cmd.arg("-isysroot")
            .arg("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk");
    }

    let status = cmd.status().expect("failed to invoke clang for ort_bridge.c");
    assert!(status.success(), "clang failed compiling ort_bridge.c");

    let ar = if let Ok(dev) = env::var("DEVELOPER_DIR") {
        let p = PathBuf::from(&dev).join("usr/bin/ar");
        if p.exists() {
            p.to_string_lossy().into_owned()
        } else {
            "ar".to_string()
        }
    } else {
        "ar".to_string()
    };
    let ar_status = Command::new(&ar)
        .arg("rcs")
        .arg(&lib_path)
        .arg(&obj_path)
        .status()
        .expect("failed to invoke ar for libort_bridge.a");
    assert!(ar_status.success(), "ar failed archiving libort_bridge.a");
}

fn build_windows(
    c_src: &Path,
    ort_include: &Path,
    out_dir: &Path,
    target: &str,
    target_env: &str,
) {
    if target_env == "msvc" {
        let obj_path = out_dir.join("ort_bridge.obj");
        let lib_path = out_dir.join("ort_bridge.lib");
        let cc = env::var("CC").unwrap_or_else(|_| "cl.exe".to_string());
        let mut cmd = Command::new(&cc);
        if cc.ends_with("clang-cl") || cc.ends_with("clang-cl.exe") || cc.ends_with("cl") || cc.ends_with("cl.exe") {
            cmd.arg("/nologo")
                .arg("/c")
                .arg("/O2")
                .arg("/MD")
                .arg(format!("/I{}", ort_include.display()))
                .arg(format!("/Fo{}", obj_path.display()))
                .arg(c_src);
        } else {
            cmd.arg("-c")
                .arg("-O2")
                .arg("-I")
                .arg(ort_include)
                .arg(c_src)
                .arg("-o")
                .arg(&obj_path);
        }
        let status = cmd
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {cc} for ort_bridge.c: {e}"));
        assert!(status.success(), "{cc} failed compiling ort_bridge.c");

        let lib_tool = env::var("AR").unwrap_or_else(|_| "lib.exe".to_string());
        let lib_status = Command::new(&lib_tool)
            .arg("/nologo")
            .arg(format!("/OUT:{}", lib_path.display()))
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {lib_tool} for ort_bridge.lib: {e}"));
        assert!(lib_status.success(), "{lib_tool} failed archiving ort_bridge.lib");
    } else {
        // MinGW / GNU toolchain (works natively on Windows MSYS2 and cross-compiling from macOS/Linux)
        let obj_path = out_dir.join("ort_bridge.o");
        let lib_path = out_dir.join("libort_bridge.a");
        let prefix = if target.starts_with("aarch64") {
            "aarch64-w64-mingw32"
        } else {
            "x86_64-w64-mingw32"
        };
        let cc = env::var("CC").unwrap_or_else(|_| {
            if cfg!(target_os = "windows") {
                "gcc".to_string()
            } else {
                format!("{prefix}-gcc")
            }
        });
        let ar = env::var("AR").unwrap_or_else(|_| {
            if cfg!(target_os = "windows") {
                "ar".to_string()
            } else {
                format!("{prefix}-ar")
            }
        });

        let status = Command::new(&cc)
            .arg("-c")
            .arg("-O2")
            .arg("-I")
            .arg(ort_include)
            .arg(c_src)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {cc} for ort_bridge.c: {e}"));
        assert!(status.success(), "{cc} failed compiling ort_bridge.c");

        let ar_status = Command::new(&ar)
            .arg("rcs")
            .arg(&lib_path)
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {ar} for libort_bridge.a: {e}"));
        assert!(ar_status.success(), "{ar} failed archiving libort_bridge.a");
    }
}

fn build_unix(c_src: &Path, ort_include: &Path, out_dir: &Path) {
    let obj_path = out_dir.join("ort_bridge.o");
    let lib_path = out_dir.join("libort_bridge.a");
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let ar = env::var("AR").unwrap_or_else(|_| "ar".to_string());

    let status = Command::new(&cc)
        .arg("-c")
        .arg("-O2")
        .arg("-fPIC")
        .arg("-I")
        .arg(ort_include)
        .arg(c_src)
        .arg("-o")
        .arg(&obj_path)
        .status()
        .expect("failed to invoke cc for ort_bridge.c");
    assert!(status.success(), "cc failed compiling ort_bridge.c");

    let ar_status = Command::new(&ar)
        .arg("rcs")
        .arg(&lib_path)
        .arg(&obj_path)
        .status()
        .expect("failed to invoke ar for libort_bridge.a");
    assert!(ar_status.success(), "ar failed archiving libort_bridge.a");
}
