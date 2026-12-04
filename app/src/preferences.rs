use std::path::{Path, PathBuf};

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

pub struct FarewellNotice {
    marker: Option<PathBuf>,
    pub pending: bool,
}

impl FarewellNotice {
    pub fn load(directory: Option<PathBuf>) -> Self {
        let marker = directory.map(|dir| dir.join("server-farewell.seen"));
        let pending = !marker.as_deref().is_some_and(Path::is_file);
        Self { marker, pending }
    }

    pub fn dismiss(&mut self) {
        self.pending = false;
        if let Some(marker) = &self.marker {
            let result = std::fs::create_dir_all(marker.parent().expect("marker has parent"))
                .and_then(|()| std::fs::write(marker, b""));
            if let Err(error) = result {
                tracing::warn!(%error, "Não foi possível lembrar que o aviso foi lido");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn farewell_stays_pending_until_acknowledged_and_survives_relaunch() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Some(dir.path().join("Telinha"));
        assert!(FarewellNotice::load(profile.clone()).pending);
        let mut notice = FarewellNotice::load(profile.clone());
        assert!(notice.pending);
        notice.dismiss();
        assert!(!notice.pending);
        assert!(!FarewellNotice::load(profile).pending);
    }

    #[test]
    fn dismissal_still_works_when_the_directory_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"").unwrap();
        for path in [None, Some(file)] {
            let mut notice = FarewellNotice::load(path);
            assert!(notice.pending);
            notice.dismiss();
            assert!(!notice.pending);
        }
    }
}
