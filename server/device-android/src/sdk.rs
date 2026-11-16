use std::path::{Path, PathBuf};

/// Android SDK의 `adb`와 `emulator` 위치.
#[derive(Debug, Clone)]
pub struct AndroidSdk {
    pub adb: PathBuf,
    pub emulator: PathBuf,
}

impl AndroidSdk {
    pub fn from_root(root: &Path) -> Self {
        let exe = if cfg!(windows) { ".exe" } else { "" };
        Self {
            adb: root.join("platform-tools").join(format!("adb{exe}")),
            emulator: root.join("emulator").join(format!("emulator{exe}")),
        }
    }

    /// `ANDROID_HOME` → `ANDROID_SDK_ROOT` → 플랫폼 기본 위치 순서로 SDK를 찾는다.
    /// 어디에도 없으면 `PATH`의 `adb`/`emulator`를 쓴다.
    pub fn locate() -> Self {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let root = env("ANDROID_HOME")
            .or_else(|| env("ANDROID_SDK_ROOT"))
            .map(PathBuf::from)
            .or_else(|| default_root(&env));
        match root.filter(|root| root.is_dir()) {
            Some(root) => Self::from_root(&root),
            None => Self {
                adb: PathBuf::from("adb"),
                emulator: PathBuf::from("emulator"),
            },
        }
    }
}

fn default_root(env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if cfg!(windows) {
        env("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Android").join("Sdk"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|dir| PathBuf::from(dir).join("Library/Android/sdk"))
    } else {
        env("HOME").map(|dir| PathBuf::from(dir).join("Android/Sdk"))
    }
}
