//! Typed JSON envelope and all 17 C2S / 12 S2C messages for `dangomusic:channel`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::song_ref::{MusicSourceKind, SongRef};

/// Top-level JSON envelope sent over `dangomusic:channel`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default)]
    pub body: Value,
}

impl Envelope {
    pub fn new(msg_type: impl Into<String>, body: Value) -> Self {
        Self {
            msg_type: msg_type.into(),
            request_id: Some(Uuid::new_v4().to_string()),
            body,
        }
    }

    pub fn from_c2s(msg: &C2SMessage) -> Result<Self, serde_json::Error> {
        let (msg_type, body) = match msg {
            C2SMessage::Hello {
                protocol_version,
                client_version,
                compact_snapshots,
                supported_sources,
            } => (
                "hello",
                serde_json::json!({
                    "protocolVersion": protocol_version,
                    "clientVersion": client_version,
                    "compactSnapshots": compact_snapshots,
                    "supportedSources": supported_sources,
                }),
            ),
            C2SMessage::Ping { sent_nanos } => ("ping", serde_json::json!({ "sentNanos": sent_nanos })),
            C2SMessage::Subscribe { channel_id } => (
                "subscribe",
                serde_json::json!({ "channelId": channel_id }),
            ),
            C2SMessage::Unsubscribe => ("unsubscribe", serde_json::json!({})),
            C2SMessage::Queue { page, page_size } => (
                "queue",
                serde_json::json!({ "page": page, "pageSize": page_size }),
            ),
            C2SMessage::History { page, page_size } => (
                "history",
                serde_json::json!({ "page": page, "pageSize": page_size }),
            ),
            C2SMessage::Search {
                query,
                source,
                page,
                page_size,
            } => (
                "search",
                serde_json::json!({
                    "query": query,
                    "source": source,
                    "page": page,
                    "pageSize": page_size,
                }),
            ),
            C2SMessage::QuoteRequest { song } => (
                "quoteRequest",
                serde_json::json!({ "song": song }),
            ),
            C2SMessage::ConfirmRequest { quote_id } => (
                "confirmRequest",
                serde_json::json!({ "quoteId": quote_id }),
            ),
            C2SMessage::Request { song } => ("request", serde_json::json!({ "song": song })),
            C2SMessage::CancelRequest { quote_id } => (
                "cancelRequest",
                serde_json::json!({ "quoteId": quote_id }),
            ),
            C2SMessage::Withdraw { entry_id } => (
                "withdraw",
                serde_json::json!({ "entryId": entry_id }),
            ),
            C2SMessage::Vote { action } => ("vote", serde_json::json!({ "action": action })),
            C2SMessage::RefreshAudio { entry_id } => (
                "refreshAudio",
                serde_json::json!({ "entryId": entry_id }),
            ),
            C2SMessage::CancelLogin { session_id } => (
                "cancelLogin",
                serde_json::json!({ "sessionId": session_id }),
            ),
            C2SMessage::ContributeAccount { source, cookie } => (
                "contributeAccount",
                serde_json::json!({ "source": source, "cookie": cookie }),
            ),
            C2SMessage::WithdrawAccount { source } => (
                "withdrawAccount",
                serde_json::json!({ "source": source }),
            ),
        };
        Ok(Self::new(msg_type, body))
    }

    pub fn into_s2c(self) -> Result<S2CMessage, serde_json::Error> {
        let req_id = self.request_id.clone();
        match self.msg_type.as_str() {
            "welcome" => Ok(S2CMessage::Welcome(serde_json::from_value(self.body)?)),
            "serverLogin" => Ok(S2CMessage::ServerLogin {
                session_id: self
                    .body
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                source: self
                    .body
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("netease")
                    .to_owned(),
                qr_url: self
                    .body
                    .get("qrUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                status: self
                    .body
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_owned(),
                message: self
                    .body
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "openMenu" => Ok(S2CMessage::OpenMenu {
                tab: self
                    .body
                    .get("tab")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
            "joinChannel" => Ok(S2CMessage::JoinChannel {
                channel_id: self
                    .body
                    .get("channelId")
                    .and_then(Value::as_str)
                    .unwrap_or("global")
                    .to_owned(),
                auto_open: self
                    .body
                    .get("autoOpen")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
            "snapshot" => Ok(S2CMessage::Snapshot(serde_json::from_value(self.body)?)),
            "audio" => Ok(S2CMessage::Audio(serde_json::from_value(self.body)?)),
            "prefetchAudio" => Ok(S2CMessage::PrefetchAudio(serde_json::from_value(self.body)?)),
            "queuePage" => Ok(S2CMessage::QueuePage {
                page: self.body.get("page").and_then(Value::as_u64).unwrap_or(0) as u32,
                total_pages: self
                    .body
                    .get("totalPages")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32,
                total_items: self
                    .body
                    .get("totalItems")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32,
                items: self
                    .body
                    .get("items")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
            }),
            "historyPage" => Ok(S2CMessage::HistoryPage {
                page: self.body.get("page").and_then(Value::as_u64).unwrap_or(0) as u32,
                total_pages: self
                    .body
                    .get("totalPages")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32,
                total_items: self
                    .body
                    .get("totalItems")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32,
                items: self
                    .body
                    .get("items")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
            }),
            "searchResults" => Ok(S2CMessage::SearchResults {
                request_id: req_id,
                query: self
                    .body
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                source: self
                    .body
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("netease")
                    .to_owned(),
                page: self.body.get("page").and_then(Value::as_u64).unwrap_or(0) as u32,
                has_more: self
                    .body
                    .get("hasMore")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                items: self
                    .body
                    .get("items")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default(),
            }),
            "requestQuote" => Ok(S2CMessage::RequestQuote(serde_json::from_value(self.body)?)),
            "result" => Ok(S2CMessage::Result {
                request_id: req_id,
                ok: self
                    .body
                    .get("ok")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                code: self
                    .body
                    .get("code")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                message: self
                    .body
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                sent_nanos: self.body.get("sentNanos").and_then(Value::as_i64),
                server_time_ms: self.body.get("serverTimeMs").and_then(Value::as_i64),
            }),
            other => Ok(S2CMessage::Unknown {
                msg_type: other.to_owned(),
                body: self.body,
            }),
        }
    }
}

/// All 17 Client-to-Server protocol messages.
#[derive(Debug, Clone)]
pub enum C2SMessage {
    Hello {
        protocol_version: u8,
        client_version: String,
        compact_snapshots: bool,
        supported_sources: Vec<String>,
    },
    Ping {
        sent_nanos: i64,
    },
    Subscribe {
        channel_id: String,
    },
    Unsubscribe,
    Queue {
        page: u32,
        page_size: u32,
    },
    History {
        page: u32,
        page_size: u32,
    },
    Search {
        query: String,
        source: String,
        page: u32,
        page_size: u32,
    },
    QuoteRequest {
        song: SongRef,
    },
    ConfirmRequest {
        quote_id: String,
    },
    Request {
        song: SongRef,
    },
    CancelRequest {
        quote_id: String,
    },
    Withdraw {
        entry_id: String,
    },
    Vote {
        action: String,
    },
    RefreshAudio {
        entry_id: String,
    },
    CancelLogin {
        session_id: String,
    },
    ContributeAccount {
        source: String,
        cookie: String,
    },
    WithdrawAccount {
        source: String,
    },
}

/// All 12 Server-to-Client protocol messages.
#[derive(Debug, Clone)]
pub enum S2CMessage {
    Welcome(WelcomeInfo),
    ServerLogin {
        session_id: String,
        source: String,
        qr_url: Option<String>,
        status: String,
        message: Option<String>,
    },
    OpenMenu {
        tab: Option<String>,
    },
    JoinChannel {
        channel_id: String,
        auto_open: bool,
    },
    Snapshot(ServerSnapshot),
    Audio(AudioDelivery),
    PrefetchAudio(AudioDelivery),
    QueuePage {
        page: u32,
        total_pages: u32,
        total_items: u32,
        items: Vec<QueueEntry>,
    },
    HistoryPage {
        page: u32,
        total_pages: u32,
        total_items: u32,
        items: Vec<HistoryEntry>,
    },
    SearchResults {
        request_id: Option<String>,
        query: String,
        source: String,
        page: u32,
        has_more: bool,
        items: Vec<SearchResultItem>,
    },
    RequestQuote(FeeQuote),
    Result {
        request_id: Option<String>,
        ok: bool,
        code: Option<String>,
        message: String,
        sent_nanos: Option<i64>,
        server_time_ms: Option<i64>,
    },
    Unknown {
        msg_type: String,
        body: Value,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    #[serde(default)]
    pub compact_snapshots: bool,
    #[serde(default)]
    pub vote_skip: bool,
    #[serde(default)]
    pub fee_confirmation: bool,
    #[serde(default)]
    pub shared_accounts: bool,
    #[serde(default)]
    pub prefetch_audio: bool,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WelcomeInfo {
    #[serde(default)]
    pub protocol_version: u8,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub capabilities: ServerCapabilities,
    #[serde(default)]
    pub server_time_ms: i64,
    #[serde(default)]
    pub accounts: Vec<AccountSlotInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicTrackMeta {
    pub song: Option<SongRef>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub source: Option<MusicSourceKind>,
    #[serde(default)]
    pub vip: bool,
    #[serde(default)]
    pub lyrics: Option<String>,
    #[serde(default)]
    pub translated_lyrics: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub track: MusicTrackMeta,
    #[serde(default)]
    pub requester_name: String,
    #[serde(default)]
    pub requester_uuid: Option<String>,
    #[serde(default)]
    pub estimated_wait_ms: u64,
    #[serde(default)]
    pub can_withdraw: bool,
    #[serde(default)]
    pub fee_paid: Option<f64>,
    #[serde(default)]
    pub currency: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub track: MusicTrackMeta,
    #[serde(default)]
    pub requester_name: String,
    #[serde(default)]
    pub played_at_ms: i64,
    #[serde(default)]
    pub skipped: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoteSkipState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub votes: u32,
    #[serde(default)]
    pub required: u32,
    #[serde(default)]
    pub threshold_ratio: f32,
    #[serde(default)]
    pub self_voted: bool,
    #[serde(default)]
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSlotInfo {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub contributor: String,
    #[serde(default)]
    pub is_vip: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub is_self: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSnapshot {
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub joined: bool,
    #[serde(default)]
    pub listener_count: u32,
    #[serde(default)]
    pub queue_size: u32,
    #[serde(default)]
    pub now_playing: Option<QueueEntry>,
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub server_time_ms: i64,
    #[serde(default)]
    pub vote_skip: VoteSkipState,
    #[serde(default)]
    pub accounts: Vec<AccountSlotInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDelivery {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub song: Option<SongRef>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    #[serde(default)]
    pub start_position_ms: u64,
    #[serde(default)]
    pub server_time_ms: i64,
    #[serde(default)]
    pub lyrics: Option<String>,
    #[serde(default)]
    pub translated_lyrics: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultItem {
    pub song: SongRef,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub vip: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeeQuote {
    #[serde(default)]
    pub quote_id: String,
    pub song: Option<SongRef>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub cost: f64,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub balance: Option<f64>,
    #[serde(default)]
    pub expires_in_secs: u32,
    #[serde(default)]
    pub cooldown_secs: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestStatus {
    Idle,
    Quoting,
    AwaitingConfirm,
    Submitting,
    Confirmed,
    Expired,
    Failed,
}
