use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/reader_window.m");
    println!("cargo:rerun-if-changed=src/reader_text_style.m");
    println!("cargo:rerun-if-changed=src/reader_text_style.h");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        compile_reader_window();
    }
    tauri_build::build();
}

fn compile_reader_window() {
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("缺少 Cargo 输出目录"));
    let library = output.join("libreader_window.a");
    let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("缺少目标架构");
    let arch = if arch == "aarch64" { "arm64" } else { &arch };
    let target = format!("{arch}-apple-macos13.0");
    let objects = ["reader_window", "reader_text_style"].map(|name| {
        let object = output.join(format!("{name}.o"));
        let status = Command::new("xcrun")
            .args([
                "--sdk",
                "macosx",
                "clang",
                "-target",
                &target,
                "-fobjc-arc",
                "-fblocks",
                "-Os",
                "-Wall",
                "-Wextra",
                "-Werror=unguarded-availability-new",
                "-c",
                &format!("src/{name}.m"),
                "-o",
            ])
            .arg(&object)
            .status()
            .expect("无法启动 macOS 编译工具");
        assert!(status.success(), "无法编译 {name}");
        object
    });
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "ar", "rcs"])
        .arg(library)
        .args(objects)
        .status()
        .expect("无法启动 macOS 归档工具");
    assert!(status.success(), "无法归档阅读窗口");

    println!("cargo:rustc-link-search=native={}", output.display());
    println!("cargo:rustc-link-lib=static=reader_window");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
    println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
    println!("cargo:rustc-link-lib=framework=Vision");
    println!("cargo:rustc-link-lib=objc");
}
