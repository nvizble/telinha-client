use std::path::PathBuf;

pub fn directory() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let directory = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Telinha");
    #[cfg(target_os = "macos")]
    let directory =
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/tech.telinha");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let directory = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?
        .join("telinha");
    Some(directory)
}
