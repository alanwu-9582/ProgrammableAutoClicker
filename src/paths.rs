//! Where the app keeps its files: next to the .exe, or the project folder
//! while developing (an .exe under `target/` would otherwise lose its data).

use std::path::PathBuf;
use std::sync::OnceLock;

pub fn root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|dir| dir.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let in_target = exe_dir.components().any(|part| part.as_os_str() == "target");
        if in_target {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        } else {
            exe_dir
        }
    })
}

pub fn assets() -> PathBuf {
    root().join("assets")
}
pub fn captures() -> PathBuf {
    assets().join("images").join("captures")
}
pub fn screenshots() -> PathBuf {
    root().join("screenshots")
}
pub fn config() -> PathBuf {
    root().join("config.json")
}
pub fn session() -> PathBuf {
    assets().join("tmp_script.atc")
}
pub fn logs() -> PathBuf {
    root().join("logs")
}
pub fn imports() -> PathBuf {
    root().join("imports")
}

pub fn ensure_dirs() {
    for dir in [assets(), captures(), logs()] {
        let _ = std::fs::create_dir_all(dir);
    }
}
