use std::path::PathBuf;

pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = std::env::var_os("USERPROFILE") {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(PathBuf::from)
}
