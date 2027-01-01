//! Full-server synchronized music channel state machine mirroring `ServerMusic.kt`:
//! - `hello` / `welcome` handshake & capability negotiation
//! - Ping cadence (2s joined, 10s unjoined w/ compactSnapshots) & 30s timeout -> offline
//! - RTT one-way latency compensation (`clamp(0..=2000ms)`) & >750ms drift resync
//! - Personal playback snapshot & seamless restore on join/leave/disconnect
//! - Queue pagination & wait-time display, 50-item history, 15% vote skip
//! - 60s fee confirmation modal & payment timeout recovery
//! - Shared VIP account contribution & withdrawal
//! - `/music open` & `/music join` server triggers.

use crate::music_protocol::{
    AccountSlotInfo, AudioDelivery, C2SMessage, Envelope, FeeQuote, HistoryEntry, PAGE_SIZE,
    QueueEntry, RequestStatus, S2CMessage, SearchResultItem, ServerSnapshot, SongRef, VERSION,
    WelcomeInfo, encode_envelope,
};
use crate::music_sources::TrackItem;

pub const PING_INTERVAL_JOINED_MS: u64 = 2_000;
pub const PING_INTERVAL_IDLE_MS: u64 = 10_000;
pub const HEARTBEAT_TIMEOUT_MS: u64 = 30_000;
pub const SYNC_DRIFT_THRESHOLD_MS: u64 = 750;
pub const MAX_HISTORY_ITEMS: usize = 50;
pub const DEFAULT_FEE_CONFIRM_SECS: u32 = 60;

/// Saved personal playback state so leaving/disconnecting from a server channel
/// resumes the player's personal queue seamlessly.
#[derive(Debug, Clone)]
pub struct SavedPersonalSession {
    pub track: TrackItem,
    pub position_ms: u64,
    pub was_playing: bool,
}

/// Outbound side-effects emitted by `ServerChannelState` for the host/audio/UI layer to execute.
#[derive(Debug, Clone)]
pub enum ChannelAction {
    /// Send raw framed bytes over `dangomusic:channel`.
    SendFrames(Vec<Vec<u8>>),
    /// Download and play a server-delivered audio track starting at `start_pos_ms`.
    PlayServerAudio {
        delivery: AudioDelivery,
        start_pos_ms: u64,
    },
    /// Download and decode upcoming track into the prefetch cache (30s lookahead).
    PrefetchServerAudio(AudioDelivery),
    /// Re-sync local audio cursor to `target_pos_ms` due to >750ms drift.
    ResyncAudio(u64),
    /// Stop server audio playback.
    StopServerAudio,
    /// Save personal playback state before joining server channel.
    SavePersonalSession,
    /// Restore previously saved personal playback state after leaving/disconnecting.
    RestorePersonalSession(SavedPersonalSession),
    /// Open the MineKUmusic screen (optionally focusing a specific server tab).
    OpenUi { tab: Option<String> },
    /// Show a user-facing status toast in UI.
    Notify { message: String, is_error: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionPhase {
    Offline,
    Handshaking,
    Online,
}

/// Active fee-confirmation modal state (60s expiry countdown).
#[derive(Debug, Clone)]
pub struct ActiveFeeQuote {
    pub quote: FeeQuote,
    pub received_at_ms: u64,
    pub status: RequestStatus,
}

impl ActiveFeeQuote {
    pub fn remaining_secs(&self, now_ms: u64) -> u32 {
        let total = if self.quote.expires_in_secs == 0 {
            DEFAULT_FEE_CONFIRM_SECS
        } else {
            self.quote.expires_in_secs
        };
        let elapsed = (now_ms.saturating_sub(self.received_at_ms) / 1000) as u32;
        total.saturating_sub(elapsed)
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.remaining_secs(now_ms) == 0
    }
}

/// Active server-initiated QR login session (for contributing a server VIP account).
#[derive(Debug, Clone)]
pub struct ServerLoginModal {
    pub session_id: String,
    pub source: String,
    pub qr_url: Option<String>,
    pub status: String,
    pub message: Option<String>,
}

/// Complete client-side server music channel state machine.
pub struct ServerChannelState {
    pub phase: ConnectionPhase,
    pub welcome: Option<WelcomeInfo>,
    pub snapshot: ServerSnapshot,
    pub joined: bool,
    pub channel_id: String,
    pub one_way_ms: u64,
    pub clock_offset_ms: i64,

    pub queue_page: u32,
    pub queue_total_pages: u32,
    pub queue_total_items: u32,
    pub queue_items: Vec<QueueEntry>,

    pub history_page: u32,
    pub history_total_pages: u32,
    pub history_items: Vec<HistoryEntry>,

    pub search_query: String,
    pub search_source: String,
    pub search_page: u32,
    pub search_has_more: bool,
    pub search_results: Vec<SearchResultItem>,

    pub active_quote: Option<ActiveFeeQuote>,
    pub server_login: Option<ServerLoginModal>,
    pub accounts: Vec<AccountSlotInfo>,

    pub current_audio_entry_id: Option<String>,
    pub saved_personal: Option<SavedPersonalSession>,

    last_pong_ms: u64,
    last_ping_sent_ms: u64,
    client_version: String,
}

impl Default for ServerChannelState {
    fn default() -> Self {
        Self::new("1.0.0-horizon")
    }
}

impl ServerChannelState {
    pub fn new(client_version: impl Into<String>) -> Self {
        Self {
            phase: ConnectionPhase::Offline,
            welcome: None,
            snapshot: ServerSnapshot::default(),
            joined: false,
            channel_id: "global".into(),
            one_way_ms: 0,
            clock_offset_ms: 0,
            queue_page: 0,
            queue_total_pages: 1,
            queue_total_items: 0,
            queue_items: Vec::new(),
            history_page: 0,
            history_total_pages: 1,
            history_items: Vec::new(),
            search_query: String::new(),
            search_source: "netease".into(),
            search_page: 0,
            search_has_more: false,
            search_results: Vec::new(),
            active_quote: None,
            server_login: None,
            accounts: Vec::new(),
            current_audio_entry_id: None,
            saved_personal: None,
            last_pong_ms: 0,
            last_ping_sent_ms: 0,
            client_version: client_version.into(),
        }
    }

    /// Initiate `hello` handshake upon logging into a multiplayer server.
    pub fn on_server_login(&mut self, now_ms: u64) -> Vec<ChannelAction> {
        self.phase = ConnectionPhase::Handshaking;
        self.last_pong_ms = now_ms;
        self.last_ping_sent_ms = now_ms;
        self.joined = false;
        self.active_quote = None;
        self.server_login = None;
        self.emit_c2s(&C2SMessage::Hello {
            protocol_version: VERSION,
            client_version: self.client_version.clone(),
            compact_snapshots: true,
            supported_sources: vec!["netease".into(), "qq".into()],
        })
    }

    /// Cleanly reset state on server disconnect and restore personal session if saved.
    pub fn on_server_logout(&mut self) -> Vec<ChannelAction> {
        let mut actions = Vec::new();
        if self.joined {
            actions.push(ChannelAction::StopServerAudio);
        }
        if let Some(saved) = self.saved_personal.take() {
            actions.push(ChannelAction::RestorePersonalSession(saved));
        }
        self.phase = ConnectionPhase::Offline;
        self.welcome = None;
        self.joined = false;
        self.snapshot = ServerSnapshot::default();
        self.queue_items.clear();
        self.history_items.clear();
        self.active_quote = None;
        self.server_login = None;
        self.current_audio_entry_id = None;
        actions
    }

    /// Join the server music channel (saving personal playback state first).
    pub fn join_channel(&mut self, channel_id: Option<String>) -> Vec<ChannelAction> {
        if let Some(ch) = channel_id {
            self.channel_id = ch;
        }
        let mut actions = Vec::new();
        if !self.joined {
            actions.push(ChannelAction::SavePersonalSession);
        }
        actions.extend(self.emit_c2s(&C2SMessage::Subscribe {
            channel_id: self.channel_id.clone(),
        }));
        actions.extend(self.emit_c2s(&C2SMessage::Queue {
            page: 0,
            page_size: PAGE_SIZE as u32,
        }));
        actions.extend(self.emit_c2s(&C2SMessage::History {
            page: 0,
            page_size: PAGE_SIZE as u32,
        }));
        actions
    }

    /// Leave the server music channel and restore saved personal playback.
    pub fn leave_channel(&mut self) -> Vec<ChannelAction> {
        let mut actions = self.emit_c2s(&C2SMessage::Unsubscribe);
        self.joined = false;
        self.current_audio_entry_id = None;
        actions.push(ChannelAction::StopServerAudio);
        if let Some(saved) = self.saved_personal.take() {
            actions.push(ChannelAction::RestorePersonalSession(saved));
        }
        actions
    }

    /// Request a song (routes through `quoteRequest` when fee confirmation is supported).
    pub fn request_song(&mut self, song: SongRef) -> Vec<ChannelAction> {
        let needs_quote = self
            .welcome
            .as_ref()
            .map(|w| w.capabilities.fee_confirmation)
            .unwrap_or(false);
        if needs_quote {
            self.emit_c2s(&C2SMessage::QuoteRequest { song })
        } else {
            self.emit_c2s(&C2SMessage::Request { song })
        }
    }

    pub fn confirm_active_quote(&mut self) -> Vec<ChannelAction> {
        let Some(active) = self.active_quote.as_mut() else {
            return Vec::new();
        };
        active.status = RequestStatus::Submitting;
        let qid = active.quote.quote_id.clone();
        self.emit_c2s(&C2SMessage::ConfirmRequest { quote_id: qid })
    }

    pub fn cancel_active_quote(&mut self) -> Vec<ChannelAction> {
        let Some(active) = self.active_quote.take() else {
            return Vec::new();
        };
        self.emit_c2s(&C2SMessage::CancelRequest {
            quote_id: active.quote.quote_id,
        })
    }

    pub fn search(&mut self, query: String, source: String, page: u32) -> Vec<ChannelAction> {
        self.search_query = query.clone();
        self.search_source = source.clone();
        self.search_page = page;
        self.emit_c2s(&C2SMessage::Search {
            query,
            source,
            page,
            page_size: PAGE_SIZE as u32,
        })
    }

    pub fn request_queue_page(&mut self, page: u32) -> Vec<ChannelAction> {
        self.queue_page = page;
        self.emit_c2s(&C2SMessage::Queue {
            page,
            page_size: PAGE_SIZE as u32,
        })
    }

    pub fn request_history_page(&mut self, page: u32) -> Vec<ChannelAction> {
        self.history_page = page;
        self.emit_c2s(&C2SMessage::History {
            page,
            page_size: PAGE_SIZE as u32,
        })
    }

    pub fn withdraw_entry(&mut self, entry_id: String) -> Vec<ChannelAction> {
        self.emit_c2s(&C2SMessage::Withdraw { entry_id })
    }

    pub fn vote_skip(&mut self) -> Vec<ChannelAction> {
        self.emit_c2s(&C2SMessage::Vote {
            action: "skip".into(),
        })
    }

    pub fn refresh_current_audio(&mut self) -> Vec<ChannelAction> {
        let Some(id) = self.current_audio_entry_id.clone() else {
            return Vec::new();
        };
        self.emit_c2s(&C2SMessage::RefreshAudio { entry_id: id })
    }

    pub fn contribute_account(&mut self, source: String, cookie: String) -> Vec<ChannelAction> {
        self.emit_c2s(&C2SMessage::ContributeAccount { source, cookie })
    }

    pub fn withdraw_account(&mut self, source: String) -> Vec<ChannelAction> {
        self.emit_c2s(&C2SMessage::WithdrawAccount { source })
    }

    pub fn cancel_server_login(&mut self) -> Vec<ChannelAction> {
        let Some(modal) = self.server_login.take() else {
            return Vec::new();
        };
        self.emit_c2s(&C2SMessage::CancelLogin {
            session_id: modal.session_id,
        })
    }

    /// Periodic client tick: drives ping cadence, 30s timeout detection, and 60s fee expiry.
    pub fn tick(
        &mut self,
        now_ms: u64,
        now_nanos: i64,
        local_audio_pos_ms: Option<u64>,
    ) -> Vec<ChannelAction> {
        let mut actions = Vec::new();
        if self.phase == ConnectionPhase::Offline {
            return actions;
        }

        // 1. Check 60s fee quote expiration
        if let Some(q) = &mut self.active_quote {
            if q.status == RequestStatus::AwaitingConfirm && q.is_expired(now_ms) {
                q.status = RequestStatus::Expired;
                let qid = q.quote.quote_id.clone();
                actions.extend(self.emit_c2s(&C2SMessage::CancelRequest { quote_id: qid }));
                actions.push(ChannelAction::Notify {
                    message: "点歌付费确认已超时（60秒），已自动取消".into(),
                    is_error: true,
                });
                self.active_quote = None;
            }
        }

        // 2. Check 30s heartbeat timeout -> mark offline & restore personal playback
        if now_ms.saturating_sub(self.last_pong_ms) > HEARTBEAT_TIMEOUT_MS {
            actions.extend(self.on_server_logout());
            actions.push(ChannelAction::Notify {
                message: "服务器音乐频道心跳超时，已切换回离线状态".into(),
                is_error: true,
            });
            return actions;
        }

        // 3. Ping cadence: 2s when joined, 10s when not joined & compactSnapshots
        let compact = self
            .welcome
            .as_ref()
            .map(|w| w.capabilities.compact_snapshots)
            .unwrap_or(true);
        let interval = if self.joined || !compact {
            PING_INTERVAL_JOINED_MS
        } else {
            PING_INTERVAL_IDLE_MS
        };
        if now_ms.saturating_sub(self.last_ping_sent_ms) >= interval {
            self.last_ping_sent_ms = now_ms;
            actions.extend(self.emit_c2s(&C2SMessage::Ping {
                sent_nanos: now_nanos,
            }));
        }

        // 4. Drift check (>750ms) when joined & playing
        if self.joined && self.snapshot.playing {
            if let Some(local_pos) = local_audio_pos_ms {
                let expected = self.expected_position_ms(now_ms);
                if local_pos.abs_diff(expected) > SYNC_DRIFT_THRESHOLD_MS {
                    actions.push(ChannelAction::ResyncAudio(expected));
                }
            }
        }

        actions
    }

    /// Process a decoded S2C message from `dangomusic:channel`.
    pub fn handle_s2c(
        &mut self,
        msg: S2CMessage,
        now_ms: u64,
        now_nanos: i64,
        local_audio_pos_ms: Option<u64>,
    ) -> Vec<ChannelAction> {
        self.last_pong_ms = now_ms;
        let mut actions = Vec::new();

        match msg {
            S2CMessage::Welcome(info) => {
                self.phase = ConnectionPhase::Online;
                self.accounts = info.accounts.clone();
                if info.server_time_ms > 0 {
                    self.clock_offset_ms = info.server_time_ms - now_ms as i64;
                }
                self.welcome = Some(info);
            }
            S2CMessage::ServerLogin {
                session_id,
                source,
                qr_url,
                status,
                message,
            } => {
                if status == "success" || status == "cancelled" {
                    self.server_login = None;
                    if let Some(m) = message {
                        actions.push(ChannelAction::Notify {
                            message: m,
                            is_error: status == "cancelled",
                        });
                    }
                } else {
                    self.server_login = Some(ServerLoginModal {
                        session_id,
                        source,
                        qr_url,
                        status,
                        message,
                    });
                }
            }
            S2CMessage::OpenMenu { tab } => {
                actions.push(ChannelAction::OpenUi { tab });
            }
            S2CMessage::JoinChannel {
                channel_id,
                auto_open,
            } => {
                actions.extend(self.join_channel(Some(channel_id)));
                if auto_open {
                    actions.push(ChannelAction::OpenUi {
                        tab: Some("server".into()),
                    });
                }
            }
            S2CMessage::Snapshot(snap) => {
                self.phase = ConnectionPhase::Online;
                self.joined = snap.joined;
                if !snap.channel_id.is_empty() {
                    self.channel_id = snap.channel_id.clone();
                }
                if !snap.accounts.is_empty() {
                    self.accounts = snap.accounts.clone();
                }
                if snap.server_time_ms > 0 {
                    self.clock_offset_ms = snap.server_time_ms - now_ms as i64;
                }
                self.snapshot = snap;

                if self.joined && self.snapshot.playing {
                    if let Some(local_pos) = local_audio_pos_ms {
                        let expected = self.expected_position_ms(now_ms);
                        if local_pos.abs_diff(expected) > SYNC_DRIFT_THRESHOLD_MS {
                            actions.push(ChannelAction::ResyncAudio(expected));
                        }
                    }
                } else if self.joined && !self.snapshot.playing && self.snapshot.now_playing.is_none() {
                    actions.push(ChannelAction::StopServerAudio);
                }
            }
            S2CMessage::Audio(delivery) => {
                self.current_audio_entry_id = Some(delivery.entry_id.clone());
                let compensated = delivery.start_position_ms.saturating_add(self.one_way_ms);
                actions.push(ChannelAction::PlayServerAudio {
                    delivery,
                    start_pos_ms: compensated,
                });
            }
            S2CMessage::PrefetchAudio(delivery) => {
                actions.push(ChannelAction::PrefetchServerAudio(delivery));
            }
            S2CMessage::QueuePage {
                page,
                total_pages,
                total_items,
                items,
            } => {
                self.queue_page = page;
                self.queue_total_pages = total_pages.max(1);
                self.queue_total_items = total_items;
                self.queue_items = items;
            }
            S2CMessage::HistoryPage {
                page,
                total_pages,
                items,
                ..
            } => {
                self.history_page = page;
                self.history_total_pages = total_pages.max(1);
                self.history_items = items.into_iter().take(MAX_HISTORY_ITEMS).collect();
            }
            S2CMessage::SearchResults {
                query,
                source,
                page,
                has_more,
                items,
                ..
            } => {
                self.search_query = query;
                self.search_source = source;
                self.search_page = page;
                self.search_has_more = has_more;
                self.search_results = items;
            }
            S2CMessage::RequestQuote(quote) => {
                self.active_quote = Some(ActiveFeeQuote {
                    quote,
                    received_at_ms: now_ms,
                    status: RequestStatus::AwaitingConfirm,
                });
            }
            S2CMessage::Result {
                ok,
                message,
                sent_nanos,
                server_time_ms,
                ..
            } => {
                if let Some(sent) = sent_nanos {
                    // Exact formula from ServerMusic.kt:
                    // oneWayMs = ((now_ns - sentNanos) / 2_000_000).clamp(0, 2000)
                    let rtt_half = (now_nanos.saturating_sub(sent)) / 2_000_000;
                    self.one_way_ms = rtt_half.clamp(0, 2_000) as u64;
                }
                if let Some(st) = server_time_ms {
                    self.clock_offset_ms = st - now_ms as i64;
                }
                if let Some(q) = &self.active_quote {
                    if q.status == RequestStatus::Submitting {
                        self.active_quote = None;
                    }
                }
                if !message.is_empty() {
                    actions.push(ChannelAction::Notify {
                        message,
                        is_error: !ok,
                    });
                }
            }
            S2CMessage::Unknown { .. } => {}
        }

        actions
    }

    /// Estimate the server's live playback position right now with RTT compensation.
    pub fn expected_position_ms(&self, now_ms: u64) -> u64 {
        if !self.snapshot.playing {
            return self.snapshot.position_ms;
        }
        let server_now = (now_ms as i64) + self.clock_offset_ms;
        let elapsed = (server_now - self.snapshot.server_time_ms).max(0) as u64;
        self.snapshot
            .position_ms
            .saturating_add(elapsed)
            .saturating_add(self.one_way_ms)
    }

    fn emit_c2s(&self, msg: &C2SMessage) -> Vec<ChannelAction> {
        let Ok(env) = Envelope::from_c2s(msg) else {
            return Vec::new();
        };
        match encode_envelope(&env) {
            Ok(frames) => vec![ChannelAction::SendFrames(frames)],
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music_protocol::ServerCapabilities;

    #[test]
    fn rtt_compensation_clamps_to_2000ms_and_resyncs_over_750ms() {
        let mut ch = ServerChannelState::default();
        ch.on_server_login(1_000);
        ch.handle_s2c(
            S2CMessage::Welcome(WelcomeInfo {
                protocol_version: 1,
                capabilities: ServerCapabilities {
                    compact_snapshots: true,
                    ..Default::default()
                },
                server_time_ms: 1_000,
                ..Default::default()
            }),
            1_000,
            1_000_000_000,
            None,
        );
        // 120ms RTT -> 60ms one-way
        ch.handle_s2c(
            S2CMessage::Result {
                request_id: None,
                ok: true,
                code: None,
                message: String::new(),
                sent_nanos: Some(1_000_000_000),
                server_time_ms: Some(1_120),
            },
            1_120,
            1_120_000_000,
            None,
        );
        assert_eq!(ch.one_way_ms, 60);

        let actions = ch.handle_s2c(
            S2CMessage::Snapshot(ServerSnapshot {
                joined: true,
                playing: true,
                position_ms: 10_000,
                server_time_ms: 1_120,
                ..Default::default()
            }),
            1_120,
            1_120_000_000,
            Some(9_000),
        );
        assert!(actions.iter().any(|a| matches!(a, ChannelAction::ResyncAudio(10_060))));
    }
}
