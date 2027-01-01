//! Isolated per-source account credentials and QR login session state.

use crate::music_protocol::MusicSourceKind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountProfile {
    pub source: MusicSourceKind,
    pub user_id: String,
    pub nickname: String,
    pub avatar_url: Option<String>,
    pub is_vip: bool,
    pub cookie: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrPollStatus {
    Waiting,
    Scanned,
    Authorized { cookie: String, nickname: String, user_id: String, is_vip: bool },
    Expired,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct QrLoginSession {
    pub source: MusicSourceKind,
    pub key: String,
    pub qr_url: String,
    pub status: QrPollStatus,
}

/// Persisted credential store isolated strictly per music source.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialStore {
    accounts: HashMap<MusicSourceKind, AccountProfile>,
}

impl CredentialStore {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, json)
    }

    pub fn get(&self, source: MusicSourceKind) -> Option<&AccountProfile> {
        self.accounts.get(&source)
    }

    pub fn cookie(&self, source: MusicSourceKind) -> Option<&str> {
        self.accounts.get(&source).map(|a| a.cookie.as_str())
    }

    pub fn set(&mut self, profile: AccountProfile) {
        self.accounts.insert(profile.source, profile);
    }

    pub fn remove(&mut self, source: MusicSourceKind) -> Option<AccountProfile> {
        self.accounts.remove(&source)
    }

    pub fn all(&self) -> Vec<&AccountProfile> {
        self.accounts.values().collect()
    }
}
