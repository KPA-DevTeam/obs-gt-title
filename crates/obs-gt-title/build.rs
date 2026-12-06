use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(gt_qt_dock)");
    println!("cargo:rerun-if-changed=src/dock/gt_dock.cpp");
    println!("cargo:rerun-if-env-changed=QT6_DIR");
    println!("cargo:rerun-if-env-changed=Qt6_DIR");
    println!("cargo:rerun-if-env-changed=QT_ROOT_DIR");
    println!("cargo:rerun-if-env-changed=Qt6_ROOT");
    println!("cargo:rerun-if-env-changed=QTDIR");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let src = PathBuf::from("src/dock/gt_dock.cpp");

    let ok = match target_os.as_str() {
        "windows" => build_windows(&src, &out_dir),
        "macos" => build_macos(&src, &out_dir),
        "linux" => build_linux(&src, &out_dir),
        _ => false,
    };

    if ok {
        println!("cargo:rustc-cfg=gt_qt_dock");
    } else {
        println!(
            "cargo:warning=Qt6 development headers not found or failed to compile; building obs-gt-title without Native Qt6 GT Controller dock"
        );
    }
}

fn find_qt6_prefix() -> Option<PathBuf> {
    for var in ["QT6_DIR", "Qt6_DIR", "QT_ROOT_DIR", "Qt6_ROOT", "QTDIR"] {
        if let Ok(val) = env::var(var) {
            let p = PathBuf::from(val);
            if p.join("include").exists() {
                return Some(p);
            }
            if let Some(prefix) = p.parent().and_then(Path::parent).and_then(Path::parent)
                && prefix.join("include").exists()
            {
                return Some(prefix.to_path_buf());
            }
        }
    }
    None
}

fn build_windows(src: &Path, out_dir: &Path) -> bool {
    let prefix = find_qt6_prefix().or_else(|| {
        let root = Path::new(r"C:\Qt");
        let entries = std::fs::read_dir(root).ok()?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("6.") {
                for compiler in ["msvc2022_64", "msvc2019_64"] {
                    let cand = entry.path().join(compiler);
                    if cand.join("include").exists() {
                        return Some(cand);
                    }
                }
            }
        }
        None
    });
    let Some(prefix) = prefix else {
        println!("cargo:warning=Qt6 prefix not found in QT6_DIR/Qt6_DIR/QT_ROOT_DIR/C:\\Qt");
        return false;
    };
    let inc = prefix.join("include");
    let lib = prefix.join("lib");
    if !inc.join("QtWidgets").exists() || !lib.exists() {
        println!(
            "cargo:warning=Qt6 prefix '{}' is missing include/QtWidgets or lib",
            prefix.display()
        );
        return false;
    }

    let obj = out_dir.join("gt_dock.obj");
    let archive = out_dir.join("gt_dock.lib");

    let output = Command::new("cl.exe")
        .args([
            "/nologo",
            "/c",
            "/EHsc",
            "/MD",
            "/O2",
            "/std:c++17",
            "/Zc:__cplusplus",
            "/permissive-",
        ])
        .arg(format!("/I{}", inc.display()))
        .arg(format!("/I{}", inc.join("QtCore").display()))
        .arg(format!("/I{}", inc.join("QtGui").display()))
        .arg(format!("/I{}", inc.join("QtWidgets").display()))
        .arg(format!("/Fo{}", obj.display()))
        .arg(src)
        .output();

    match output {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            println!(
                "cargo:warning=cl.exe failed compiling gt_dock.cpp: {} {}",
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
            return false;
        }
        Err(err) => {
            println!("cargo:warning=Failed to invoke cl.exe: {err}");
            return false;
        }
    }

    let lib_output = Command::new("lib.exe")
        .arg("/nologo")
        .arg(format!("/OUT:{}", archive.display()))
        .arg(&obj)
        .output();

    match lib_output {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            println!(
                "cargo:warning=lib.exe failed archiving gt_dock.lib: {} {}",
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
            return false;
        }
        Err(err) => {
            println!("cargo:warning=Failed to invoke lib.exe: {err}");
            return false;
        }
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-lib=static=gt_dock");
    println!("cargo:rustc-link-lib=Qt6Widgets");
    println!("cargo:rustc-link-lib=Qt6Gui");
    println!("cargo:rustc-link-lib=Qt6Core");
    true
}

fn build_macos(src: &Path, out_dir: &Path) -> bool {
    let prefix = find_qt6_prefix().or_else(|| {
        for cand in [
            "/opt/homebrew/opt/qt",
            "/opt/homebrew/opt/qt@6",
            "/usr/local/opt/qt",
            "/usr/local/opt/qt@6",
        ] {
            let p = PathBuf::from(cand);
            if p.join("lib/QtWidgets.framework").exists() {
                return Some(p);
            }
        }
        None
    });
    let Some(prefix) = prefix else {
        return false;
    };
    let lib = prefix.join("lib");
    if !lib.join("QtWidgets.framework").exists() {
        return false;
    }

    let obj = out_dir.join("gt_dock.o");
    let archive = out_dir.join("libgt_dock.a");

    let status = Command::new("clang++")
        .args(["-std=c++17", "-O2", "-fPIC", "-c"])
        .arg(format!("-F{}", lib.display()))
        .arg(format!("-I{}/QtCore.framework/Headers", lib.display()))
        .arg(format!("-I{}/QtGui.framework/Headers", lib.display()))
        .arg(format!("-I{}/QtWidgets.framework/Headers", lib.display()))
        .arg(format!("-I{}", prefix.join("include").display()))
        .arg(src)
        .arg("-o")
        .arg(&obj)
        .status();

    if !status.is_ok_and(|s| s.success()) {
        return false;
    }

    let ar_status = Command::new("ar")
        .args(["rcs"])
        .arg(&archive)
        .arg(&obj)
        .status();

    if !ar_status.is_ok_and(|s| s.success()) {
        return false;
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-search=framework={}", lib.display());
    println!("cargo:rustc-link-lib=static=gt_dock");
    println!("cargo:rustc-link-lib=framework=QtWidgets");
    println!("cargo:rustc-link-lib=framework=QtGui");
    println!("cargo:rustc-link-lib=framework=QtCore");
    println!("cargo:rustc-link-lib=c++");
    true
}

fn build_linux(src: &Path, out_dir: &Path) -> bool {
    let cflags_out = Command::new("pkg-config")
        .args(["--cflags", "Qt6Widgets"])
        .output();
    let Ok(cflags_out) = cflags_out else {
        return false;
    };
    if !cflags_out.status.success() {
        return false;
    }
    let cflags = String::from_utf8_lossy(&cflags_out.stdout);
    let obj = out_dir.join("gt_dock.o");
    let archive = out_dir.join("libgt_dock.a");

    let mut cmd = Command::new("c++");
    cmd.args(["-std=c++17", "-O2", "-fPIC", "-c"]);
    for flag in cflags.split_whitespace() {
        cmd.arg(flag);
    }
    cmd.arg(src).arg("-o").arg(&obj);
    if !cmd.status().is_ok_and(|s| s.success()) {
        return false;
    }

    if !Command::new("ar")
        .args(["rcs"])
        .arg(&archive)
        .arg(&obj)
        .status()
        .is_ok_and(|s| s.success())
    {
        return false;
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=gt_dock");
    println!("cargo:rustc-link-lib=Qt6Widgets");
    println!("cargo:rustc-link-lib=Qt6Gui");
    println!("cargo:rustc-link-lib=Qt6Core");
    println!("cargo:rustc-link-lib=stdc++");
    true
}
