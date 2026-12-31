//! First test with a real headset: pair, then count its songs. It never changes a song folder.
//! Usage: `first_contact <data folder> [address]`, or `first_contact --find` to only look for headsets.
use frame_link::{find_song_folders, pair::{discover, Approval}, SftpStore, DEVKIT_PORT, SSH_PORT};
use session::{connect, settings::Settings};
use std::{path::Path, sync::Arc, time::Duration};
use sync_core::{song::{scan, scan_with}, store::Store};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let data = args.next().ok_or("give a data folder")?;
    if data == "--find" {
        println!("found {} headset(s)", discover(Duration::from_secs(5))?.len());
        return Ok(());
    }
    let data = Path::new(&data);
    let mut settings = Settings::load(data)?;
    if settings.paired.is_none() {
        let address = match args.next() {
            Some(address) => address,
            None => {
                let found = discover(Duration::from_secs(5))?;
                println!("found {} headset(s)", found.len());
                match &found[..] {
                    [one] => one.address.clone(),
                    _ => return Err("need exactly one headset, or give its address".into()),
                }
            }
        };
        println!("asking the headset; accept the request there");
        let answer = settings.pair(data, &address, DEVKIT_PORT, SSH_PORT)?;
        println!("answer: {answer:?}");
        if answer != Approval::Approved {
            return Ok(());
        }
    }
    let timings = std::env::var("TIME_READERS").unwrap_or_default(); // such as 1,8,16
    let link = Arc::new(connect(data, &mut settings)?);
    println!("connected; Beat Saber running: {:?}", link.game_running());
    for folder in find_song_folders(&link)? {
        let store = SftpStore::new(&link, &folder.path)?;
        println!("free: {:?} GB", store.free()?.map(|n| n / 1_000_000_000));
        let songs = scan(&store)?;
        for readers in timings.split(',').filter_map(|n| n.parse().ok()) {
            let start = std::time::Instant::now();
            let again = scan_with(&store, readers)?;
            let same = again.iter().map(|s| (&s.folder, &s.fingerprint)).eq(songs.iter().map(|s| (&s.folder, &s.fingerprint)));
            println!("  {readers} at once: {:.1?}, same result: {same}", start.elapsed());
        }
        let bad: Vec<_> = songs.iter().filter_map(|s| s.problem.as_ref()).collect();
        println!("{}: {} folders, {} with a problem", folder.label, songs.len(), bad.len());
        for why in bad {
            println!("  - {why}");
        }
    }
    Ok(())
}
