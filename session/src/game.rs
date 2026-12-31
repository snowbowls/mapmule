//! Whether Beat Saber is running on this PC.

/// `None` when that cannot be told.
#[cfg(windows)]
pub fn running() -> Option<bool> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq Beat Saber.exe", "/FO", "CSV", "/NH"])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).contains("Beat Saber.exe"))
}

/// `None` when that cannot be told.
#[cfg(not(windows))]
pub fn running() -> Option<bool> {
    let processes = std::fs::read_dir("/proc").ok()?;
    Some(processes.flatten().any(|p| {
        let read = |file| std::fs::read(p.path().join(file)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let line = read("cmdline");
        read("comm").trim() == "Beat Saber.exe" || (line.get(1..2) == Some(":") && line.contains("Beat Saber.exe"))
    }))
}
