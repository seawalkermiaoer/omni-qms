//! Local build fix for the bundled `x86_64-pc-windows-gnu` toolchain.
//!
//! The vendored `link!` macro emits plain `#[link(name = "kernel32.dll")]`
//! attributes instead of `raw-dylib` ones, because the bundled toolchain has
//! `dlltool` but no GNU assembler and therefore cannot synthesise `raw-dylib`
//! import libraries.
//!
//! `ld` resolves `-lkernel32.dll` by looking for `libkernel32.dll.a`, but the
//! toolchain only ships `libkernel32.a`. This script publishes an alias for
//! every import library that ships with the toolchain so the `.dll`-suffixed
//! names resolve against the same archives.

use std::path::PathBuf;
use std::process::Command;

fn sysroot() -> Option<PathBuf> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let output = Command::new(rustc)
        .arg("--print")
        .arg("sysroot")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");

    if !cfg!(target_os = "windows") {
        return;
    }

    let Some(sysroot) = sysroot() else {
        println!("cargo:warning=could not determine the rustc sysroot; .dll import aliases were not published");
        return;
    };

    let source = sysroot.join("lib/rustlib/x86_64-pc-windows-gnu/lib/self-contained");
    let Ok(entries) = std::fs::read_dir(&source) else {
        println!(
            "cargo:warning={} is not readable; .dll import aliases were not published",
            source.display()
        );
        return;
    };

    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let out = PathBuf::from(out_dir);

    let mut published = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(stem) = file_name
            .strip_prefix("lib")
            .and_then(|rest| rest.strip_suffix(".a"))
        else {
            continue;
        };
        let target = out.join(format!("lib{stem}.dll.a"));
        if !target.exists() && std::fs::copy(&path, &target).is_err() {
            continue;
        }
        published += 1;
    }

    if published == 0 {
        println!("cargo:warning=no import library aliases were published");
        return;
    }

    println!("cargo:rustc-link-search=native={}", out.display());
}
