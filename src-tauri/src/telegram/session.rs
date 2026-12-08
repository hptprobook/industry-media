//! Encrypted persistent Telegram session (`grammers_session::Session` implementation).
//!
//! State lives in memory ([`SessionData`]) and is persisted as an AEAD-encrypted file.
//! Auth-critical changes (home DC, datacenter auth keys) are written immediately; high-frequency
//! changes (peer cache, update state) are throttled and flushed by [`EncryptedSession::flush`].
//! A missing, corrupt or wrongly-keyed file yields a fresh empty session — never a crash.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use grammers_session::types::{
    ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState,
};
use grammers_session::{BoxFuture, Session, SessionData};
use serde::{Deserialize, Serialize};

use super::crypto::SessionCipher;
use super::error::{TelegramError, TelegramResult};

const FORMAT_VERSION: u32 = 1;
const PERSIST_THROTTLE: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
struct Persisted {
    version: u32,
    home_dc: i32,
    dc_options: Vec<DcOption>,
    peers: Vec<PeerInfo>,
    updates_state: UpdatesState,
}

#[derive(Debug)]
pub enum SessionError {
    Poisoned,
    Storage(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Poisoned => write!(f, "session lock is poisoned"),
            Self::Storage(m) => write!(f, "session storage: {m}"),
        }
    }
}
impl std::error::Error for SessionError {}

struct Inner {
    data: SessionData,
    dirty: bool,
    last_write: Option<Instant>,
}

pub struct EncryptedSession {
    path: PathBuf,
    cipher: SessionCipher,
    inner: Mutex<Inner>,
}

impl EncryptedSession {
    /// Open the session at `path`. Returns the session and whether an unreadable file was discarded.
    pub fn open(path: &Path, cipher: SessionCipher) -> (Self, bool) {
        let mut discarded = false;
        let data = match std::fs::read(path) {
            Ok(blob) => match decode(&cipher, &blob) {
                Ok(d) => d,
                Err(_) => {
                    tracing::warn!("telegram session file unreadable; starting a new session");
                    discarded = true;
                    SessionData::default()
                }
            },
            Err(_) => SessionData::default(),
        };
        let session = Self {
            path: path.to_path_buf(),
            cipher,
            inner: Mutex::new(Inner {
                data,
                dirty: false,
                last_write: None,
            }),
        };
        (session, discarded)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, SessionError> {
        self.inner.lock().map_err(|_| SessionError::Poisoned)
    }

    /// True when the home datacenter holds a permanent authorization key (i.e. a login may exist).
    pub fn has_auth_key(&self) -> bool {
        self.lock()
            .map(|i| {
                i.data
                    .dc_options
                    .get(&i.data.home_dc)
                    .is_some_and(|dc| dc.auth_key.is_some())
            })
            .unwrap_or(false)
    }

    /// Write the session now if there is unsaved state.
    pub fn flush(&self) -> TelegramResult<()> {
        let mut inner = self
            .lock()
            .map_err(|e| TelegramError::SessionStorage(e.to_string()))?;
        if inner.dirty {
            self.persist(&mut inner)
                .map_err(|e| TelegramError::SessionStorage(e.to_string()))?;
        }
        Ok(())
    }

    fn persist(&self, inner: &mut Inner) -> Result<(), SessionError> {
        let blob =
            encode(&self.cipher, &inner.data).map_err(|e| SessionError::Storage(e.to_string()))?;
        write_private(&self.path, &blob).map_err(|e| SessionError::Storage(e.to_string()))?;
        inner.dirty = false;
        inner.last_write = Some(Instant::now());
        Ok(())
    }

    fn mutate(&self, urgent: bool, f: impl FnOnce(&mut SessionData)) -> Result<(), SessionError> {
        let mut inner = self.lock()?;
        f(&mut inner.data);
        inner.dirty = true;
        let due = inner
            .last_write
            .is_none_or(|t| t.elapsed() >= PERSIST_THROTTLE);
        if urgent || due {
            self.persist(&mut inner)?;
        }
        Ok(())
    }
}

fn encode(cipher: &SessionCipher, d: &SessionData) -> TelegramResult<Vec<u8>> {
    let p = Persisted {
        version: FORMAT_VERSION,
        home_dc: d.home_dc,
        dc_options: d.dc_options.values().cloned().collect(),
        peers: d.peer_infos.values().cloned().collect(),
        updates_state: d.updates_state.clone(),
    };
    let json =
        serde_json::to_vec(&p).map_err(|_| TelegramError::SessionStorage("serialize".into()))?;
    cipher.encrypt(&json)
}

fn decode(cipher: &SessionCipher, blob: &[u8]) -> TelegramResult<SessionData> {
    let json = cipher.decrypt(blob)?;
    let p: Persisted =
        serde_json::from_slice(&json).map_err(|_| TelegramError::SessionStorage("parse".into()))?;
    if p.version != FORMAT_VERSION {
        return Err(TelegramError::SessionStorage(
            "phiên bản file phiên không hỗ trợ".into(),
        ));
    }
    // `..Default` keeps the statically-known DCs.
    let mut data = SessionData {
        home_dc: p.home_dc,
        ..SessionData::default()
    };
    for dc in p.dc_options {
        data.dc_options.insert(dc.id, dc);
    }
    for peer in p.peers {
        data.peer_infos.insert(peer.id(), peer);
    }
    data.updates_state = p.updates_state;
    Ok(data)
}

/// Atomic write (temp file + rename), `0600` on Unix.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

impl Session for EncryptedSession {
    type Error = SessionError;

    fn home_dc_id(&self) -> Result<i32, SessionError> {
        Ok(self.lock()?.data.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move { self.mutate(true, |d| d.home_dc = dc_id) })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, SessionError> {
        Ok(self.lock()?.data.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), SessionError>> {
        let dc = dc_option.clone();
        Box::pin(async move {
            self.mutate(true, |d| {
                d.dc_options.insert(dc.id, dc);
            })
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, SessionError>> {
        Box::pin(async move { Ok(self.lock()?.data.peer_infos.get(&peer).cloned()) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move {
            self.mutate(false, |d| {
                d.peer_infos
                    .entry(peer.id())
                    .or_insert_with(|| peer.clone())
                    .extend_info(&peer);
            })
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, SessionError>> {
        Box::pin(async move { Ok(self.lock()?.data.updates_state.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move {
            self.mutate(false, |d| match update {
                UpdateState::All(s) => d.updates_state = s,
                UpdateState::Primary { pts, date, seq } => {
                    d.updates_state.pts = pts;
                    d.updates_state.date = date;
                    d.updates_state.seq = seq;
                }
                UpdateState::Secondary { qts } => d.updates_state.qts = qts,
                UpdateState::Channel { id, pts } => {
                    d.updates_state.channels.retain(|c| c.id != id);
                    d.updates_state.channels.push(ChannelState { id, pts });
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};

    fn dc(id: i32) -> DcOption {
        DcOption {
            id,
            ipv4: SocketAddrV4::new(Ipv4Addr::new(149, 154, 167, 51), 443),
            ipv6: SocketAddrV6::new(Ipv6Addr::LOCALHOST, 443, 0, 0),
            auth_key: Some([0xAB; 256]),
        }
    }

    #[tokio::test]
    async fn persists_encrypted_and_restores() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("s.bin");
        let key = [9u8; 32];
        let (s, discarded) = EncryptedSession::open(&path, SessionCipher::new(&key));
        assert!(!discarded);
        assert!(!s.has_auth_key());
        s.set_home_dc_id(4).await.unwrap();
        s.set_dc_option(&dc(4)).await.unwrap();
        assert!(s.has_auth_key());

        let raw = std::fs::read(&path).unwrap();
        let hex_key = "ab".repeat(8);
        assert!(
            !String::from_utf8_lossy(&raw).contains(&hex_key),
            "auth key must not be plaintext"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let (again, discarded) = EncryptedSession::open(&path, SessionCipher::new(&key));
        assert!(!discarded);
        assert_eq!(again.home_dc_id().unwrap(), 4);
        assert!(again.has_auth_key());
        assert_eq!(
            again.dc_option(4).unwrap().unwrap().auth_key,
            Some([0xAB; 256])
        );
    }

    #[tokio::test]
    async fn wrong_key_or_garbage_yields_fresh_session() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("s.bin");
        let (s, _) = EncryptedSession::open(&path, SessionCipher::new(&[1u8; 32]));
        s.set_dc_option(&dc(2)).await.unwrap();

        let (other, discarded) = EncryptedSession::open(&path, SessionCipher::new(&[2u8; 32]));
        assert!(discarded);
        assert!(!other.has_auth_key());

        std::fs::write(&path, b"garbage").unwrap();
        let (g, discarded) = EncryptedSession::open(&path, SessionCipher::new(&[1u8; 32]));
        assert!(discarded);
        assert!(!g.has_auth_key());
    }

    #[tokio::test]
    async fn throttled_state_is_saved_by_flush() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("s.bin");
        let key = [3u8; 32];
        let (s, _) = EncryptedSession::open(&path, SessionCipher::new(&key));
        s.set_dc_option(&dc(2)).await.unwrap(); // urgent write sets last_write
        s.set_update_state(UpdateState::Secondary { qts: 77 })
            .await
            .unwrap(); // throttled
        s.flush().unwrap();
        let (r, _) = EncryptedSession::open(&path, SessionCipher::new(&key));
        assert_eq!(r.updates_state().await.unwrap().qts, 77);
    }
}
