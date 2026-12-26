fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=macos/activity.m");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        cc::Build::new()
            .file("macos/activity.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("mac_activity");
        println!("cargo:rerun-if-changed=macos/codex-writers.c");
        cc::Build::new()
            .file("macos/codex-writers.c")
            .compile("codex_writers");
    }
    tauri_build::build()
}
