use std::path::{Path, PathBuf};
#[cfg(windows)]
pub const FONTS: &[&str] = &[
    "C:/Windows/Fonts/msyh.ttc",
    "C:/Windows/Fonts/simhei.ttf",
    "C:/Windows/Fonts/simsun.ttc",
];
#[cfg(target_os = "macos")]
pub const FONTS: &[&str] = &[
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Supplemental/Songti.ttc",
];
#[cfg(target_os = "linux")]
pub const FONTS: &[&str] = &[
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
];
pub fn open(path: &Path) -> std::io::Result<()> {
    let cmd = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd)
        .arg(path)
        .spawn()
        .map(|_| ())
}
pub fn dirs(base: &Path) -> (PathBuf, PathBuf) {
    let user = std::env::home_dir().unwrap_or_else(|| base.to_owned());
    let data = if cfg!(windows) {
        base.to_owned()
    } else if cfg!(target_os = "macos") {
        user.join("Library/Application Support/Coursebox")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| user.join(".local/share"))
            .join("coursebox")
    };
    let _ = std::fs::create_dir_all(&data);
    let downloads = if cfg!(windows) && base.join("downloads").is_dir() {
        base.join("downloads")
    } else {
        user.join("Downloads/Coursebox")
    };
    (data, downloads)
}
