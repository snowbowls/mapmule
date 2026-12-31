//! One SSH connection, used from ordinary blocking code.
use crate::{LinkError, Paired};
use russh::{
    client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
    ChannelMsg,
};
use russh_sftp::client::SftpSession;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::runtime::Runtime;

struct Check {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Check {
    type Error = russh::Error;
    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        let print = key.fingerprint(HashAlg::Sha256).to_string();
        let trusted = self.expected.as_ref().is_none_or(|e| *e == print);
        *self.seen.lock().unwrap() = Some(print);
        Ok(trusted)
    }
}

pub struct Link {
    // Fields drop in order: the session has to go before the runtime.
    pub(crate) sftp: SftpSession,
    ssh: client::Handle<Check>,
    pub(crate) runtime: Runtime,
    /// Save this after the first login, and pass it in every time after that.
    pub host_key: String,
}

impl Link {
    /// Do not call this from async code.
    pub fn open(to: &Paired) -> Result<Link, LinkError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| LinkError::Failed(e.to_string()))?;
        let (ssh, sftp, host_key) = runtime.block_on(connect(to))?;
        Ok(Link { sftp, ssh, runtime, host_key })
    }

    /// Whether Beat Saber is running on the headset, or `None` when that cannot be told.
    pub fn game_running(&self) -> Option<bool> {
        let ask = async {
            let mut channel = self.ssh.channel_open_session().await.ok()?;
            // A Windows game is named after its file, or its command starts with a drive letter.
            // Other commands may mention the game too, and those do not count.
            channel.exec(true, r"pgrep -x 'Beat Saber[.]exe' || pgrep -f '^[A-Za-z]:.*Beat Saber[.]exe'").await.ok()?;
            while let Some(message) = channel.wait().await {
                if let ChannelMsg::ExitStatus { exit_status } = message {
                    return match exit_status {
                        0 => Some(true),
                        1 => Some(false),
                        _ => None,
                    };
                }
            }
            None
        };
        self.runtime.block_on(async { tokio::time::timeout(Duration::from_secs(5), ask).await.ok().flatten() })
    }
}

async fn connect(to: &Paired) -> Result<(client::Handle<Check>, SftpSession, String), LinkError> {
    let failed = |e: &dyn std::fmt::Display| LinkError::Failed(e.to_string());
    let key = russh::keys::decode_secret_key(&to.private_key, None).map_err(|e| failed(&e))?;
    let seen = Arc::new(Mutex::new(None));
    let check = Check { expected: to.host_key.clone(), seen: seen.clone() };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(10));
    config.keepalive_max = 3;
    let config = Arc::new(config);
    let dial = client::connect(config, (to.address.as_str(), to.ssh_port), check);
    let mut ssh = match tokio::time::timeout(Duration::from_secs(10), dial).await {
        Err(_) | Ok(Err(russh::Error::IO(_) | russh::Error::Disconnect)) => return Err(LinkError::Unreachable),
        Ok(Err(russh::Error::UnknownKey)) => return Err(LinkError::HostKeyChanged),
        Ok(Err(e)) => return Err(failed(&e)),
        Ok(Ok(ssh)) => ssh,
    };
    let hash = ssh.best_supported_rsa_hash().await.map_err(|e| failed(&e))?.flatten();
    let login = ssh
        .authenticate_publickey(to.user.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), hash))
        .await
        .map_err(|e| failed(&e))?;
    if !login.success() {
        return Err(LinkError::Rejected);
    }
    let channel = ssh.channel_open_session().await.map_err(|e| failed(&e))?;
    channel.request_subsystem(true, "sftp").await.map_err(|e| failed(&e))?;
    let sftp = SftpSession::new(channel.into_stream()).await.map_err(|e| failed(&e))?;
    sftp.set_timeout(30);
    let host_key = seen.lock().unwrap().clone().ok_or_else(|| failed(&"no host key"))?;
    Ok((ssh, sftp, host_key))
}
