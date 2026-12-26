fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=macos/codex-writers.c");
        cc::Build::new()
            .file("macos/codex-writers.c")
            .compile("codex_writers");
    }
    tauri_build::build()
}
