//! Zero-dependency Windows build script that embeds `assets/app_icon.ico`
//! and version metadata (`Cargo.toml` version) directly into `FirmX.exe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if !kits_root.exists() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir(kits_root) {
        for entry in entries.flatten() {
            let ver_dir = entry.path();
            if ver_dir.is_dir() {
                for arch in ["x64", "x86"] {
                    let rc = ver_dir.join(arch).join("rc.exe");
                    if rc.exists() {
                        candidates.push(rc);
                    }
                }
            }
        }
    }
    candidates.sort();
    candidates.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc_exe) = find_rc_exe() else {
        return;
    };

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico_path = manifest_dir.join("assets").join("app_icon.ico");
    if !ico_path.exists() {
        return;
    }

    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.1.2".to_string());
    let parts: Vec<u32> = ver
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    let v0 = parts.first().copied().unwrap_or(1);
    let v1 = parts.get(1).copied().unwrap_or(0);
    let v2 = parts.get(2).copied().unwrap_or(0);

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_file = out_dir.join("firmx_resources.rc");
    let res_file = out_dir.join("firmx_resources.res");
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "/");

    let rc_text = format!(
        r#"1 ICON "{ico_escaped}"
1 VERSIONINFO
FILEVERSION {v0},{v1},{v2},0
PRODUCTVERSION {v0},{v1},{v2},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "robroid"
      VALUE "FileDescription", "FirmX"
      VALUE "FileVersion", "{ver}"
      VALUE "InternalName", "FirmX"
      VALUE "LegalCopyright", "robroid"
      VALUE "OriginalFilename", "FirmX.exe"
      VALUE "ProductName", "FirmX"
      VALUE "ProductVersion", "{ver}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );

    if fs::write(&rc_file, rc_text).is_ok() {
        let status = Command::new(rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg(&rc_file)
            .status();
        if status.is_ok_and(|s| s.success()) && res_file.exists() {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
    }
}
