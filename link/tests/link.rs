//! Runs against a private SSH server on this computer, and a stand-in for Valve's pairing service.
#![cfg(unix)]
use frame_link::{
    find_song_folders,
    pair::{create_keys, login_name, request, Approval},
    Link, LinkError, Paired, SftpStore,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};
use sync_core::{
    holding,
    library::{build, Status},
    plan::{plan, Choice},
    prefs::Prefs,
    run::copy_song,
    song::scan,
    store::{read_all, LocalStore, Store},
    Error,
};
use tempfile::TempDir;

struct Server {
    child: Child,
    dir: TempDir,
    paired: Paired,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n);
    let keys = create_keys("test pc").unwrap();
    assert!(keys.public.starts_with("ssh-rsa ") && keys.public.ends_with(" test-pc"));
    fs::write(at("authorized"), &keys.public).unwrap();
    let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(at("host")).status();
    assert!(made.unwrap().success());
    let port = free_port();
    let config = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nSubsystem sftp internal-sftp\n",
        at("host").display(),
        at("authorized").display()
    );
    fs::write(at("config"), config).unwrap();
    let child = Command::new("/usr/bin/sshd")
        .args(["-D", "-e", "-f"])
        .arg(at("config"))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
    let paired = Paired {
        address: "127.0.0.1".into(),
        ssh_port: port,
        user: user.trim().into(),
        private_key: keys.private,
        host_key: None,
    };
    Server { child, dir, paired }
}

fn add(songs: &Path, folder: &str, title: &str, size: usize) {
    let at = songs.join(folder);
    fs::create_dir_all(at.join("extras")).unwrap();
    let info = format!(
        r#"{{"_version":"2.0.0","_songName":"{title}","_songFilename":"song.egg","_difficultyBeatmapSets":[{{"_difficultyBeatmaps":[{{"_beatmapFilename":"Easy.dat"}}]}}]}}"#
    );
    fs::write(at.join("Info.dat"), info).unwrap();
    fs::write(at.join("Easy.dat"), title).unwrap();
    fs::write(at.join("extras/note.txt"), "").unwrap();
    fs::write(at.join("song.egg"), (0..size).map(|i| (i * 31 % 251) as u8).collect::<Vec<_>>()).unwrap();
}

#[test]
fn a_whole_sync_over_ssh() {
    let server = server();
    let link = Arc::new(Link::open(&server.paired).unwrap());
    let frame_songs = server.dir.path().join("frame/shared/CustomLevels");
    let pc_songs = server.dir.path().join("pc/CustomLevels");
    fs::create_dir_all(&frame_songs).unwrap();
    fs::create_dir_all(&pc_songs).unwrap();
    // BSManager links a version's folder to the shared one
    let linked = server.dir.path().join("frame/CustomLevels");
    std::os::unix::fs::symlink(&frame_songs, &linked).unwrap();
    add(&pc_songs, "a1 (Één – M)", "One", 3_000_000);
    add(&frame_songs, "b2 (Two? - M)", "Two", 700_001);

    let frame = SftpStore::new(&link, linked.to_str().unwrap()).unwrap();
    let pc = LocalStore::new(&pc_songs).unwrap();
    let mut prefs = Prefs::default();
    prefs.ask_first = false;
    let rows = || build(scan(&pc).unwrap(), scan(&frame).unwrap(), &prefs);
    let todo = plan(&rows(), &Choice::All);
    assert_eq!(todo.copies.len(), 2);
    for c in &todo.copies {
        let (from, to): (&dyn Store, &dyn Store) =
            if c.to == sync_core::Device::Frame { (&pc, &frame) } else { (&frame, &pc) };
        copy_song(from, to, c).unwrap();
    }
    assert!(rows().iter().all(|r| r.status == Status::Both));
    for (a, b) in [
        (pc_songs.join("a1 (Één – M)/song.egg"), frame_songs.join("a1 (Één – M)/song.egg")),
        (pc_songs.join("b2 (Two_ - M)/song.egg"), frame_songs.join("b2 (Two? - M)/song.egg")),
    ] {
        assert!(fs::read(a).unwrap() == fs::read(b).unwrap());
    }

    // delete and restore on the headset
    let held = holding::delete(&frame, "b2 (Two? - M)", "Two", 5).unwrap();
    assert!(!frame_songs.join("b2 (Two? - M)").exists());
    assert_eq!(holding::list(&frame).unwrap(), [held.clone()]);
    holding::restore(&frame, &held.id).unwrap();
    assert!(frame_songs.join("b2 (Two? - M)/song.egg").exists());

    // the same safety rules as on this computer
    assert!(matches!(frame.rename("CustomLevels/b2 (Two? - M)", "CustomLevels/a1 (Één – M)"), Err(Error::AlreadyExists(_))));
    assert!(frame.create("CustomLevels/a1 (Één – M)/song.egg", &mut &b"x"[..]).is_err());
    assert!(frame.discard("CustomLevels/a1 (Één – M)").is_err());
    assert!(frame.list("../x").is_err());
    frame.make_dirs("MapmuleHolding/incoming/x/y").unwrap();
    frame.create("MapmuleHolding/incoming/x/y/f", &mut &b"x"[..]).unwrap();
    assert_eq!(read_all(&frame, "MapmuleHolding/incoming/x/y/f").unwrap(), b"x");
    // discarding a link removes the link, not what it points to
    std::os::unix::fs::symlink(&frame_songs, server.dir.path().join("frame/shared/MapmuleHolding/incoming/link")).unwrap();
    let held = sync_core::holding::delete(&frame, "b2 (Two? - M)", "Two", 7).unwrap();
    sync_core::holding::erase(&frame, &[held.id]).unwrap();
    assert!(sync_core::holding::list(&frame).unwrap().is_empty() && !frame.exists("CustomLevels/b2 (Two? - M)").unwrap());
    assert!(!frame.exists("MapmuleHolding/emptying").unwrap());
    frame.discard("MapmuleHolding/incoming").unwrap();
    assert!(!frame.exists("MapmuleHolding/incoming").unwrap());
    assert!(frame_songs.join("a1 (Één – M)/song.egg").exists());
    assert!(SftpStore::new(&link, server.dir.path().to_str().unwrap()).is_err());
}

#[test]
fn tells_free_space_and_whether_the_game_runs() {
    use std::os::unix::process::CommandExt;
    let server = server();
    let link = Arc::new(Link::open(&server.paired).unwrap());
    let songs = server.dir.path().join("CustomLevels");
    fs::create_dir(&songs).unwrap();
    let here = LocalStore::new(&songs).unwrap().free().unwrap().unwrap();
    let there = SftpStore::new(&link, songs.to_str().unwrap()).unwrap().free().unwrap().unwrap();
    assert!(here > 0 && here.abs_diff(there) < 2_000_000_000, "{here} and {there}");

    // a command that only mentions the game does not count
    let mut other = Command::new("sleep").arg0("/usr/bin/edit /games/Beat Saber.exe").arg("30").spawn().unwrap();
    let seen = link.game_running();
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(seen, Some(false));
    let mut game = Command::new("sleep").arg0("Z:\\games\\Beat Saber.exe").arg("30").spawn().unwrap();
    let seen = link.game_running();
    game.kill().unwrap();
    game.wait().unwrap();
    assert_eq!(seen, Some(true));
}

#[test]
fn refuses_a_changed_headset_and_a_removed_pairing() {
    let server = server();
    let mut paired = server.paired.clone();
    let first = Link::open(&paired).unwrap().host_key;
    paired.host_key = Some(first);
    assert!(Link::open(&paired).is_ok());
    paired.host_key = Some("SHA256:something-else".into());
    assert_eq!(Link::open(&paired).err(), Some(LinkError::HostKeyChanged));
    paired.host_key = None;
    fs::write(server.dir.path().join("authorized"), "").unwrap();
    assert_eq!(Link::open(&paired).err(), Some(LinkError::Rejected));
    paired.ssh_port = free_port();
    assert_eq!(Link::open(&paired).err(), Some(LinkError::Unreachable));
}

#[test]
fn a_dropped_connection_is_an_error_not_a_hang() {
    let server = server();
    let link = Arc::new(Link::open(&server.paired).unwrap());
    let songs = server.dir.path().join("frame/CustomLevels");
    fs::create_dir_all(&songs).unwrap();
    let frame = SftpStore::new(&link, songs.to_str().unwrap()).unwrap();
    // ends the session processes that belong to this private server
    fn children(pid: u32) -> Vec<u32> {
        let out = Command::new("pgrep").args(["-P", &pid.to_string()]).output().unwrap().stdout;
        let direct: Vec<u32> = String::from_utf8(out).unwrap().lines().map(|l| l.parse().unwrap()).collect();
        direct.iter().flat_map(|&p| children(p).into_iter().chain([p])).collect()
    }
    let sessions = children(server.child.id());
    assert!(!sessions.is_empty());
    for pid in sessions {
        let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
    }
    let start = std::time::Instant::now();
    assert!(frame.list("CustomLevels").is_err());
    assert!(start.elapsed() < Duration::from_secs(35));
}

#[test]
fn looking_for_song_folders_reads_without_failing() {
    // The home folder is the real one here, so only check that every answer is a song folder.
    let server = server();
    let link = Arc::new(Link::open(&server.paired).unwrap());
    assert!(find_song_folders(&link).unwrap().iter().all(|f| f.path.ends_with("/CustomLevels")));
}

/// Answers one request, and returns its body.
fn devkit(status: &'static str, answer: &'static str) -> (u16, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let job = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
        String::from_utf8(body).unwrap()
    });
    (port, job)
}

#[test]
fn pairing_answers() {
    let cases = [
        ("200 OK", "Registered\n", Approval::Approved),
        ("403 Forbidden", r#"{"error": "timeout - Steam did not respond"}"#, Approval::TimedOut),
        ("403 Forbidden", r#"{"error": "please put the Steam client in pairing mode"}"#, Approval::NotReady),
        ("403 Forbidden", r#"{"error": "denied"}"#, Approval::Declined),
        ("403 Forbidden", r#"{"error": "Failed to write the ssh key"}"#, Approval::Unknown),
        ("500 Oops", "", Approval::Unknown),
    ];
    for (status, answer, expected) in cases {
        let (port, job) = devkit(status, answer);
        assert_eq!(request("127.0.0.1", port, "ssh-rsa AAAA pc"), expected, "{answer}");
        assert_eq!(job.join().unwrap(), "ssh-rsa AAAA pc");
    }
    assert_eq!(request("127.0.0.1", free_port(), "x"), Approval::Unreachable);

    let (port, _job) = devkit("200 OK", "steamos\n");
    assert_eq!(login_name("127.0.0.1", port), Some("steamos".into()));
    let (port, _job) = devkit("200 OK", "<html> not a headset");
    assert_eq!(login_name("127.0.0.1", port), None);
}
