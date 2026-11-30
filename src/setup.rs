use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONQUESTION, MB_YESNO, MessageBoxW};

const TERMS: &str = "https://legal.epicgames.com/en-US/epicgames/tos";

pub fn startup_map() -> io::Result<Option<PathBuf>> {
    let executable = env::current_exe()?;
    if let Some(map) = find_map(&executable.with_file_name("Maps")) {
        return Ok(Some(map));
    }
    let app_data = env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::other("LOCALAPPDATA is unavailable"))?;
    let root = PathBuf::from(app_data).join("UT99 Rust");
    let game = root.join("GOTY");
    if game.join(".ready").is_file()
        && let Some(map) = find_map(&game.join("Maps"))
    {
        return Ok(Some(map));
    }
    let message = format!(
        "On first launch, UT99 Rust downloads the original GOTY data from the sources listed by OldUnreal (about 650 MB), plus the music decoder. The files will be stored in:\n{}\n\nFor personal, non-commercial use. Epic Games Terms of Service apply:\n{TERMS}\n\nAccept the terms and install the data now?",
        game.display()
    );
    if dialog(
        &message,
        "UT99 Rust — First launch",
        MB_YESNO | MB_ICONQUESTION,
    ) != IDYES
    {
        return Ok(None);
    }
    let windows = PathBuf::from(
        env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is unavailable"))?,
    );
    let output = Command::new(windows.join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("setup.ps1"),
        ])
        .env("UT99_SETUP_ROOT", &root)
        .status()?;
    if !output.success() || !game.join(".ready").is_file() {
        return Err(io::Error::other(
            "Could not install GOTY data. Check the download output and run the game again.",
        ));
    }
    find_map(&game.join("Maps"))
        .map(Some)
        .ok_or_else(|| io::Error::other("The installed GOTY maps are missing"))
}

fn find_map(maps: &Path) -> Option<PathBuf> {
    let preferred = maps.join("DM-Deck16][.unr");
    if preferred.is_file() {
        return Some(preferred);
    }
    fs::read_dir(maps)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        let name = name.to_ascii_lowercase();
                        name.starts_with("dm-") && name.ends_with(".unr")
                    })
        })
        .min()
}

pub fn dialog(message: &str, title: &str, flags: u32) -> i32 {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide(title).as_ptr(),
            flags,
        )
    }
}
