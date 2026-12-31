//! Serves the app's screens to a browser with made-up songs, for `app/ui-check/check.mjs`.
//! Usage: `ui_server <folder> [port]`. Local only, and no headset or real song is involved.
use serde_json::{json, Value};
use session::{demo, Session};
use sync_core::Device;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
};

const BRIDGE: &str = r#"window.__TAURI__ = {
  core: { invoke: async (cmd, args = {}) => {
    const r = await fetch("/invoke", { method: "POST", body: JSON.stringify({ cmd, args }) });
    const v = await r.json(); if ("error" in v) throw v.error; return v.ok; } },
  event: { listen: async () => () => {} } };"#;

fn main() {
    let data = std::env::args().nth(1).expect("give a folder for the made-up songs");
    let port: u16 = std::env::args().nth(2).map_or(0, |p| p.parse().expect("the port is a number"));
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/ui");
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    println!("http://{}", listener.local_addr().unwrap());
    let mut session = None;
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (mut first, mut length) = (String::new(), 0);
        let _ = reader.read_line(&mut first);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                break;
            }
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            continue;
        }
        let path = first.split(' ').nth(1).unwrap_or("/");
        let (kind, out) = match path {
            "/invoke" => {
                let call: Value = serde_json::from_slice(&body).unwrap();
                let answer = invoke(&mut session, Path::new(&data), &call, port != 0);
                ("application/json", answer.map_or_else(|e| json!({ "error": e }), |v| json!({ "ok": v })).to_string().into_bytes())
            }
            // By hand this page is only the demo, so start in it and offer no way to a setup that cannot work here.
            "/bridge.js" if port != 0 => (
                "text/javascript",
                format!("{BRIDGE}\naddEventListener('load', () => {{ for (const id of ['leave-demo', 'to-setup']) document.getElementById(id).hidden = true; document.getElementById('try-demo').click(); }});").into_bytes(),
            ),
            "/bridge.js" => ("text/javascript", BRIDGE.into()),
            "/" => {
                let page = fs::read_to_string(ui.join("index.html")).unwrap();
                ("text/html", page.replace("<script src", "<script src=\"bridge.js\"></script><script src").into_bytes())
            }
            "/style.css" => ("text/css", fs::read(ui.join("style.css")).unwrap()),
            "/app.js" => ("text/javascript", fs::read(ui.join("app.js")).unwrap()),
            _ => ("text/plain", vec![]),
        };
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nContent-Security-Policy: default-src 'self'\r\n\r\n", out.len());
        let _ = stream.write_all(&out);
    }
}

fn invoke(session: &mut Option<Session>, data: &Path, call: &Value, by_hand: bool) -> Result<Value, String> {
    let args = &call["args"];
    let text = |e: session::Error| e.to_string();
    let parse = |v: &Value| serde_json::from_value(v.clone()).map_err(|e| e.to_string());
    match call["cmd"].as_str().unwrap_or_default() {
        "setup" => return Ok(json!({ "pc_folder": null, "frame_folder": null, "headset": null })),
        "pc_folders" => return Ok(json!([{ "label": "BSManager, 1.44.1", "path": "C:\\Example\\CustomLevels", "songs": 41 }])),
        // The stand-in headset is for the automatic check. A person would take it for a real one.
        "discover" | "pair_headset" if by_hand => {
            return Err("This browser preview cannot reach a real headset. Use “Try it with made-up songs”.".into())
        }
        "discover" => return Ok(json!([{ "name": "frame", "address": "192.0.2.7" }])),
        "save_log" => return Ok(json!(true)),
        "pair_headset" => return Ok(json!("notReady")),
        "open_songs" => *session = Some(demo::open(data).map_err(text)?),
        _ => {}
    }
    let s = session.as_mut().ok_or("No songs are open.")?;
    match call["cmd"].as_str().unwrap_or_default() {
        "preview" => return Ok(json!(s.preview_and_check(serde_json::from_value(args["ids"].clone()).map_err(|e| e.to_string())?).map_err(text)?)),
        "run" => return Ok(json!(s.run(|_, _| true).map_err(text)?)),
        "cover" => return Ok(json!(s.cover(args["id"].as_str().unwrap_or_default()).map_err(text)?)),
        "rescan" => s.scan().map_err(text)?,
        "decide" => {
            let songs: Vec<(String, Device, Option<bool>)> = serde_json::from_value(args["songs"].clone()).map_err(|e| e.to_string())?;
            s.decide(&songs).map_err(text)?
        }
        "ask_first" => s.ask_first(args["on"] == true).map_err(text)?,
        "delete" => {
            let devices = serde_json::from_value(args["devices"].clone()).map_err(|e| e.to_string())?;
            let ids: Vec<String> = serde_json::from_value(args["ids"].clone()).map_err(|e| e.to_string())?;
            s.delete(&ids, &devices).map_err(text)?
        }
        "erase" => {
            let songs: Vec<(Device, String)> = serde_json::from_value(args["songs"].clone()).map_err(|e| e.to_string())?;
            s.erase(&songs).map_err(text)?
        }
        "restore" => s.restore(parse(&args["device"])?, args["held"].as_str().unwrap_or_default()).map_err(text)?,
        _ => {}
    }
    Ok(json!(s.snapshot().map_err(text)?))
}
