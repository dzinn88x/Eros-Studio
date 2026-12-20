// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Sets `cfg(plugin_guard)`, the crash guard around calls into plugins. On Windows MSVC targets it compiles
//! `src/guard.c` (structured exception handling). On unix targets with x86-64 or AArch64 processors (macOS, Linux)
//! the guard is `src/guard_unix.rs`, pure Rust, and nothing is compiled. Elsewhere, or without a C compiler on
//! Windows, plugin calls are made directly and crashes are not contained.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(plugin_guard)");
    println!("cargo:rerun-if-changed=src/guard.c");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let unix = std::env::var_os("CARGO_CFG_UNIX").is_some();
    if unix && (arch == "x86_64" || arch == "aarch64") {
        println!("cargo::rustc-cfg=plugin_guard");
        return;
    }
    if os == "windows" && env == "msvc" {
        match cc::Build::new().file("src/guard.c").try_compile("os_host_guard") {
            Ok(()) => println!("cargo::rustc-cfg=plugin_guard"),
            Err(e) => println!("cargo:warning=no C compiler for src/guard.c ({e}); plugin crashes will not be contained"),
        }
    }
}
