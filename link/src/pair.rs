//! Pairing through Valve's devkit service. The user approves it in the headset, so no password is
//! needed. The behaviour follows OyasumiVR's notes (MIT, github.com/Raphiiko/OyasumiVR).
use mdns_sd::{ServiceDaemon, ServiceEvent};
use russh::keys::{
    ssh_key::{private::KeypairData, private::RsaKeypair, LineEnding},
    PrivateKey,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::ToSocketAddrs,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub name: String,
    pub address: String,
}

/// Looks for headsets in Developer Mode on the local network.
pub fn discover(wait: Duration) -> Result<Vec<Found>, String> {
    let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
    let events = daemon.browse("_steamos-devkit._tcp.local.").map_err(|e| e.to_string())?;
    let end = Instant::now() + wait;
    let mut found = BTreeMap::new();
    let mut announced = BTreeSet::new();
    while let Ok(event) = events.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let ServiceEvent::ServiceFound(_, full) = &event {
            announced.extend(full.split("._steamos-devkit").next().map(str::to_string));
        }
        if let ServiceEvent::ServiceResolved(info) = event {
            let name = info.get_hostname().trim_end_matches('.').trim_end_matches(".local").to_string();
            if let Some(address) = info.get_addresses_v4().into_iter().min() {
                found.insert(address.to_string(), name);
            }
        }
    }
    let _ = daemon.shutdown();
    // On a real network the headset's announcement often got lost, or came without its address, while
    // asking for it by name worked. So also ask for the announced names and the one seen on a headset.
    announced.insert("frame".to_string());
    for name in announced {
        if found.values().any(|n| *n == name) {
            continue;
        }
        let ask = |host: String| (host, crate::DEVKIT_PORT).to_socket_addrs().ok()?.find(|a| a.is_ipv4());
        if let Some(at) = ask(format!("{name}.local")).or_else(|| ask(name.clone())) {
            let address = at.ip().to_string();
            if !found.contains_key(&address) && login_name(&address, crate::DEVKIT_PORT).is_some() {
                found.insert(address, name);
            }
        }
    }
    Ok(found.into_iter().map(|(address, name)| Found { name, address }).collect())
}

pub struct Keys {
    pub private: String,
    pub public: String,
}

/// The devkit service accepts RSA keys only. The headset shows `label` in its prompt.
pub fn create_keys(label: &str) -> Result<Keys, String> {
    let label: String = label.chars().map(|c| if c.is_ascii_graphic() { c } else { '-' }).collect();
    let pair = RsaKeypair::random(&mut rand::rng(), 3072).map_err(|e| e.to_string())?;
    let key = PrivateKey::new(KeypairData::from(pair), label.clone()).map_err(|e| e.to_string())?;
    let mut public = key.public_key().clone();
    public.set_comment("");
    let public = public.to_openssh().map_err(|e| e.to_string())?;
    Ok(Keys {
        private: key.to_openssh(LineEnding::LF).map_err(|e| e.to_string())?.to_string(),
        public: format!("{} {label}", public.trim()),
    })
}

fn url(address: &str, port: u16, path: &str) -> String {
    let host = if address.contains(':') { format!("[{address}]") } else { address.to_string() };
    format!("http://{host}:{port}{path}")
}

fn agent(wait: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(wait))
        .build()
        .into()
}

/// The account to log in as. `None` means no headset in Developer Mode answers here.
pub fn login_name(address: &str, port: u16) -> Option<String> {
    let mut answer = agent(Duration::from_secs(5)).get(url(address, port, "/login-name")).call().ok()?;
    if answer.status() != 200 {
        return None;
    }
    let name = answer.body_mut().read_to_string().ok()?.trim().to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    (!name.is_empty() && name.len() <= 32 && name.chars().all(plain)).then_some(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Approval {
    Approved,
    Declined,
    /// Nobody answered the prompt in time.
    TimedOut,
    /// "Pair new host" is not open on the headset.
    NotReady,
    Unreachable,
    /// No clear answer. The headset may still have approved, so try to log in.
    Unknown,
}

/// Sends this PC's key and waits up to a minute for the user to answer in the headset.
pub fn request(address: &str, port: u16, public_key: &str) -> Approval {
    match agent(Duration::from_secs(65)).post(url(address, port, "/register")).send(public_key) {
        Ok(mut answer) => {
            let status = answer.status().as_u16();
            answer.body_mut().read_to_string().map_or(Approval::Unknown, |body| classify(status, &body))
        }
        Err(ureq::Error::ConnectionFailed | ureq::Error::HostNotFound) => Approval::Unreachable,
        Err(ureq::Error::Timeout(ureq::Timeout::Connect)) => Approval::Unreachable,
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Approval::Unreachable,
        Err(_) => Approval::Unknown,
    }
}

fn classify(status: u16, body: &str) -> Approval {
    match status {
        200 if body.trim() == "Registered" => Approval::Approved,
        403 if body.contains("timeout") => Approval::TimedOut,
        403 if body.contains("pairing mode") => Approval::NotReady,
        403 if !body.contains("Failed to") => Approval::Declined,
        _ => Approval::Unknown,
    }
}
