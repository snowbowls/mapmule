<p align="center"><img src="docs/mule.svg" width="140" alt=""></p>

# Mapmule

Carries your Beat Saber maps between your Windows PC and your Steam Frame, both ways.

> **Beta.** So far it has been used on one PC with one Steam Frame. It never overwrites a song, and deleted songs can be put back, but keep a backup of maps you can't replace.

![The song list, with made-up songs](docs/screenshot.png)

## What it does

- Shows the songs of both devices in one list, and where each one is.
- Syncs everything with **Sync all**, or only the songs you select. You see how many songs go each way before anything is copied.
- Remembers the songs you don't want on both: choose **Don't sync** and they stay where they are.
- Can wait for your approval of each new song: turn on **Ask before syncing new songs** in the **•••** menu.
- Copies over Wi-Fi, in both directions, and checks every file after copying.
- Points out damaged songs, and songs with a different version on each device. It leaves both alone until you decide.
- Moves deleted songs to the Trash, so you can put them back.

It doesn't install mods or download songs. [BSManager](https://github.com/Zagrios/bs-manager) does that well, and Mapmule works with its folders.

## What you need

- A Windows PC with custom songs for Beat Saber
- A Steam Frame with a modded Beat Saber that has a `CustomLevels` folder
- Both on the same network

Nothing has to be installed on the headset.

## Set it up

1. Download the zip from [Releases](https://github.com/snowbowls/mapmule/releases), unzip it and start `mapmule.exe`. Keep `WebView2Loader.dll` in the same folder. Windows may warn that the publisher is unknown, because the app isn't signed.
2. Choose your PC's song folder.
3. In the headset's settings, turn on **Developer Mode** under System. Then, under Developer, choose **Pair new host** and leave it open.
4. In Mapmule, choose **Find my headset**, then confirm in the headset.
5. Choose the headset's song folder.

Just looking? **Try it with made-up songs** needs no headset and doesn't touch your songs.

## Good to know

- Keep Beat Saber closed on both devices while you sync, delete or put back songs. Mapmule checks for this where it can.
- Deleted songs take up space until you empty the **Trash** in the **•••** menu. Emptying can't be undone.
- Pairing gives this PC access to the headset with its own key. The key is stored in your Windows user folder and isn't encrypted.
- Mapmule talks only to your headset. It has no accounts and collects nothing.
- Playlists and scores aren't synced.

## Update or remove it

**Updating:** close Mapmule and replace its files with the ones from the new download. Your pairing and choices are kept.

**Removing:** empty the Trash if you don't need those songs, then delete the app's folder. Its settings and headset key are in `%LOCALAPPDATA%\app.mapmule.desktop`. Deleted songs are kept in `MapmuleHolding`, next to `CustomLevels` on each device. Deleting that folder erases them for good.

## Something not working?

Choose **Save a log** in the **•••** menu and attach it to an issue. Keys, account names, network addresses and your song folder's path are removed from it. Song titles are kept, so look it over first.

## Build it

You need Rust. Run the tests with `cargo test --workspace`, and the app with `cargo run -p mapmule`. `tools/build-windows.sh` builds the Windows app on Linux, and `tools/notices.py` collects the licences of the libraries it uses.

## Licence

[MIT](LICENSE). The libraries inside the app have their own licences, listed in `THIRD-PARTY.txt` in the download.

---

Made by snowbowls, with a lot of help from Claude.

An unofficial fan project, not made or endorsed by Beat Games, Meta or Valve. No game files, maps or songs are included.
