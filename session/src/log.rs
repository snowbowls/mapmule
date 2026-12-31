//! A plain text log for bug reports. Every line is cleaned before it is written, so the file on disk
//! is as safe to share as the saved copy. Logging never gets in the way: if it fails, it is skipped.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const FULL: u64 = 1_000_000;

/// Cheap to clone. The default one writes nothing.
#[derive(Clone, Default)]
pub struct Log(Option<Arc<Inner>>);

struct Inner {
    now: PathBuf,
    older: PathBuf,
    writing: Mutex<()>,
    hidden: Mutex<Option<String>>,
}

impl Log {
    pub fn in_folder(data: &Path) -> Self {
        Self(Some(Arc::new(Inner { now: data.join("log.txt"), older: data.join("log-older.txt"), writing: Mutex::new(()), hidden: Mutex::default() })))
    }

    /// Keeps the user's own song folder out of the log, wherever they put it.
    pub fn hide(&self, folder: &Path) {
        if let Some(log) = &self.0 {
            *log.hidden.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder.display().to_string());
        }
    }

    pub fn add(&self, line: impl AsRef<str>) {
        let Some(log) = &self.0 else { return };
        let _guard = log.writing.lock().unwrap_or_else(|e| e.into_inner());
        if fs::metadata(&log.now).is_ok_and(|m| m.len() > FULL) {
            let _ = fs::rename(&log.now, &log.older);
        }
        let line = match &*log.hidden.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(folder) => line.as_ref().replace(folder, "(PC songs)"),
            None => line.as_ref().to_string(),
        };
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log.now) {
            let _ = file.write_all(format!("{}  {}\n", stamp(secs), clean(&line)).as_bytes());
        }
    }

    /// Writes everything logged so far to one file.
    pub fn save_to(&self, to: &Path) -> io::Result<()> {
        let mut all = Vec::new();
        if let Some(log) = &self.0 {
            let _guard = log.writing.lock().unwrap_or_else(|e| e.into_inner());
            for part in [&log.older, &log.now] {
                match fs::read(part) {
                    Ok(bytes) => all.extend(bytes),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        fs::write(to, all)
    }
}

/// `2026-12-27 23:04:58 UTC`
fn stamp(secs: u64) -> String {
    let (days, s) = (secs / 86400, secs % 86400);
    // Days to a date, from Howard Hinnant's "civil_from_days".
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60)
}

/// One line, without keys, account names or network addresses.
fn clean(line: &str) -> String {
    if line.contains("PRIVATE KEY") {
        return "(left out: it held a key)".into();
    }
    hide_addresses(&hide_accounts(&line.replace(['\r', '\n'], " ")))
}

/// Hides the folder name after `Users` or `home`, which is the account name.
fn hide_accounts(line: &str) -> String {
    let lower = line.to_ascii_lowercase(); // same length, so positions match
    let (mut out, mut at) = (String::new(), 0);
    while at < line.len() {
        let rest = &lower[at..];
        let next = ["\\users\\", "/users/", "/home/"].iter().filter_map(|m| rest.find(m).map(|i| i + m.len())).min();
        let Some(mut end) = next else { break };
        end += rest[end..].len() - rest[end..].trim_start_matches(['\\', '/']).len(); // slashes may be doubled
        out.push_str(&line[at..at + end]);
        at += end;
        let name = &line[at..];
        out.push_str("(name)");
        at += name.find(['\\', '/', '"', ':']).unwrap_or(name.len());
    }
    out.push_str(&line[at..]);
    out
}

/// Hides IPv4 and IPv6 addresses.
fn hide_addresses(line: &str) -> String {
    let part = |c: char| c.is_ascii_hexdigit() || c == '.' || c == ':';
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find(part) {
        out.push_str(&rest[..start]);
        let len = rest[start..].find(|c| !part(c)).unwrap_or(rest.len() - start);
        let word = &rest[start..start + len];
        let bare = word.trim_end_matches([':', '.']);
        let address = bare.parse::<std::net::IpAddr>().is_ok() || bare.parse::<std::net::SocketAddr>().is_ok();
        if address && bare != "::" {
            out.push_str("(address)");
            out.push_str(&word[bare.len()..]);
        } else {
            out.push_str(word);
        }
        rest = &rest[start + len..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_private_things_out() {
        for (line, want) in [
            (r"C:\Users\Jo Doe\BSManager\x: denied", r"C:\Users\(name)\BSManager\x: denied"),
            (r#""C:\\Users\\jo\\a" and /home/jo/b"#, r#""C:\\Users\\(name)\\a" and /home/(name)/b"#),
            ("no answer from 192.168.7.20:22.", "no answer from (address)."),
            ("fe80::1 and 10.0.0.4: gone", "(address) and (address): gone"),
            ("Beat Saber 1.44.1, 12:30 – Één: a\nb", "Beat Saber 1.44.1, 12:30 – Één: a b"),
            ("-----BEGIN OPENSSH PRIVATE KEY-----\nabc", "(left out: it held a key)"),
        ] {
            assert_eq!(clean(line), want);
        }
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(stamp(1_798_412_721), "2026-12-27 23:05:21 UTC");
        assert_eq!(stamp(951_782_399), "2000-02-28 23:59:59 UTC");
        assert_eq!(stamp(951_782_400), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn a_full_log_starts_over_and_both_parts_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::in_folder(dir.path());
        log.add("first");
        log.add("x".repeat(FULL as usize));
        log.add("last");
        assert!(fs::metadata(dir.path().join("log.txt")).unwrap().len() < 100);
        let out = dir.path().join("saved.txt");
        log.save_to(&out).unwrap();
        let saved = fs::read_to_string(out).unwrap();
        assert!(saved.contains("first") && saved.ends_with("last\n"));
        Log::default().add("nowhere");
    }
}
