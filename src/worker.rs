//! Background network & audio-decoding worker thread so HTTP requests, CDN downloads,
//! cover decoding, and `symphonia` decoding never block the Minecraft client thread.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::music_audio::{DecodedAudio, TARGET_SAMPLE_RATE, decode_bytes_to_stereo_f32};
use crate::music_protocol::{AudioDelivery, MusicSourceKind, ServerAudioDownload, SongRef};
use crate::music_sources::{
    AudioQuality, LyricDocument, PersonalPlaylist, QrLoginSession, QrPollStatus, SourceRegistry,
    TrackItem,
};

pub enum WorkerTask {
    DownloadServerAudio {
        delivery: AudioDelivery,
        start_pos_ms: u64,
        is_prefetch: bool,
    },
    ResolveAndDownloadPersonal {
        track: TrackItem,
        quality: AudioQuality,
        cookie: Option<String>,
    },
    SearchPersonal {
        source: MusicSourceKind,
        query: String,
        cookie: Option<String>,
    },
    LoadDailyRecommend {
        source: MusicSourceKind,
        cookie: String,
    },
    LoadPersonalFm {
        source: MusicSourceKind,
        cookie: String,
    },
    LoadCloudDisk {
        source: MusicSourceKind,
        cookie: String,
    },
    LoadPlaylists {
        source: MusicSourceKind,
        user_id: String,
        cookie: String,
    },
    LoadPlaylistTracks {
        source: MusicSourceKind,
        playlist_id: String,
        cookie: Option<String>,
    },
    StartQrLogin {
        source: MusicSourceKind,
        for_server: bool,
    },
    PollQrLogin {
        session: QrLoginSession,
        for_server: bool,
    },
    FetchCoverArt {
        url: String,
    },
}

pub enum WorkerEvent {
    ServerAudioReady {
        entry_id: String,
        song_key: String,
        audio: Arc<DecodedAudio>,
        start_pos_ms: u64,
        lyrics: Option<LyricDocument>,
        is_prefetch: bool,
    },
    PersonalAudioReady {
        track: TrackItem,
        audio: Arc<DecodedAudio>,
        lyrics: LyricDocument,
    },
    PersonalTracksLoaded {
        tracks: Vec<TrackItem>,
    },
    PersonalPlaylistsLoaded {
        playlists: Vec<PersonalPlaylist>,
    },
    QrLoginStarted {
        session: QrLoginSession,
        for_server: bool,
    },
    QrLoginPolled {
        source: MusicSourceKind,
        status: QrPollStatus,
        for_server: bool,
    },
    CoverArtReady {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Error(String),
}

pub struct BackgroundWorker {
    tx: Sender<WorkerTask>,
    rx: Receiver<WorkerEvent>,
}

impl BackgroundWorker {
    pub fn spawn() -> Self {
        let (task_tx, task_rx) = mpsc::channel::<WorkerTask>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        let _ = thread::Builder::new()
            .name("minekumusic-worker".into())
            .spawn(move || {
                let sources = SourceRegistry::default();
                while let Ok(task) = task_rx.recv() {
                    handle_task(&sources, task, &evt_tx);
                }
            });

        Self {
            tx: task_tx,
            rx: evt_rx,
        }
    }

    pub fn submit(&self, task: WorkerTask) {
        let _ = self.tx.send(task);
    }

    pub fn drain_events(&self) -> Vec<WorkerEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

fn handle_task(sources: &SourceRegistry, task: WorkerTask, out: &Sender<WorkerEvent>) {
    match task {
        WorkerTask::DownloadServerAudio {
            delivery,
            start_pos_ms,
            is_prefetch,
        } => {
            let song_key = delivery
                .song
                .as_ref()
                .map(SongRef::key)
                .unwrap_or_else(|| delivery.entry_id.clone());
            match ServerAudioDownload::download(&delivery.url) {
                Ok(downloaded) => {
                    let ext = delivery.format.as_deref();
                    match decode_bytes_to_stereo_f32(downloaded.bytes, ext, TARGET_SAMPLE_RATE) {
                        Ok(decoded) => {
                            let lyrics = delivery.lyrics.as_deref().map(|l| {
                                crate::music_sources::parse_lyrics(
                                    l,
                                    delivery.translated_lyrics.as_deref(),
                                )
                            });
                            let _ = out.send(WorkerEvent::ServerAudioReady {
                                entry_id: delivery.entry_id,
                                song_key,
                                audio: Arc::new(decoded),
                                start_pos_ms,
                                lyrics,
                                is_prefetch,
                            });
                        }
                        Err(e) => {
                            let _ = out.send(WorkerEvent::Error(format!("服务器音频解码失败: {e}")));
                        }
                    }
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("服务器音频安全下载失败: {e}")));
                }
            }
        }
        WorkerTask::ResolveAndDownloadPersonal {
            track,
            quality,
            cookie,
        } => {
            let prov = sources.provider(track.song.source);
            let url_res = prov.resolve_audio_url(&track.song, quality, cookie.as_deref());
            match url_res {
                Ok(resolved) => {
                    let lyrics = prov
                        .fetch_lyrics(&track.song, cookie.as_deref())
                        .unwrap_or_default();
                    match ureq::get(&resolved.url).call() {
                        Ok(resp) => {
                            let mut bytes = Vec::new();
                            if std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).is_ok() {
                                match decode_bytes_to_stereo_f32(
                                    bytes,
                                    Some(&resolved.format),
                                    TARGET_SAMPLE_RATE,
                                ) {
                                    Ok(decoded) => {
                                        let _ = out.send(WorkerEvent::PersonalAudioReady {
                                            track,
                                            audio: Arc::new(decoded),
                                            lyrics,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = out.send(WorkerEvent::Error(format!("解码失败: {e}")));
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = out.send(WorkerEvent::Error(format!("音频拉取失败: {e}")));
                        }
                    }
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("解析播放链接失败: {e}")));
                }
            }
        }
        WorkerTask::SearchPersonal {
            source,
            query,
            cookie,
        } => match sources.provider(source).search(&query, 0, 20, cookie.as_deref()) {
            Ok(tracks) => {
                let _ = out.send(WorkerEvent::PersonalTracksLoaded { tracks });
            }
            Err(e) => {
                let _ = out.send(WorkerEvent::Error(format!("搜索失败: {e}")));
            }
        },
        WorkerTask::LoadDailyRecommend { source, cookie } => {
            match sources.provider(source).daily_recommend(&cookie) {
                Ok(tracks) => {
                    let _ = out.send(WorkerEvent::PersonalTracksLoaded { tracks });
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("每日推荐加载失败: {e}")));
                }
            }
        }
        WorkerTask::LoadPersonalFm { source, cookie } => {
            match sources.provider(source).personal_fm(&cookie) {
                Ok(tracks) => {
                    let _ = out.send(WorkerEvent::PersonalTracksLoaded { tracks });
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("私人FM加载失败: {e}")));
                }
            }
        }
        WorkerTask::LoadCloudDisk { source, cookie } => {
            match sources.provider(source).cloud_tracks(&cookie) {
                Ok(tracks) => {
                    let _ = out.send(WorkerEvent::PersonalTracksLoaded { tracks });
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("云盘加载失败: {e}")));
                }
            }
        }
        WorkerTask::LoadPlaylists {
            source,
            user_id,
            cookie,
        } => match sources.provider(source).user_playlists(&user_id, &cookie) {
            Ok(playlists) => {
                let _ = out.send(WorkerEvent::PersonalPlaylistsLoaded { playlists });
            }
            Err(e) => {
                let _ = out.send(WorkerEvent::Error(format!("歌单加载失败: {e}")));
            }
        },
        WorkerTask::LoadPlaylistTracks {
            source,
            playlist_id,
            cookie,
        } => match sources
            .provider(source)
            .playlist_tracks(&playlist_id, cookie.as_deref())
        {
            Ok(tracks) => {
                let _ = out.send(WorkerEvent::PersonalTracksLoaded { tracks });
            }
            Err(e) => {
                let _ = out.send(WorkerEvent::Error(format!("歌单曲目加载失败: {e}")));
            }
        },
        WorkerTask::StartQrLogin { source, for_server } => {
            match sources.provider(source).start_qr_login() {
                Ok(session) => {
                    let _ = out.send(WorkerEvent::QrLoginStarted {
                        session,
                        for_server,
                    });
                }
                Err(e) => {
                    let _ = out.send(WorkerEvent::Error(format!("获取二维码失败: {e}")));
                }
            }
        }
        WorkerTask::PollQrLogin {
            session,
            for_server,
        } => match sources.provider(session.source).poll_qr_login(&session) {
            Ok(status) => {
                let _ = out.send(WorkerEvent::QrLoginPolled {
                    source: session.source,
                    status,
                    for_server,
                });
            }
            Err(e) => {
                let _ = out.send(WorkerEvent::Error(format!("扫码轮询失败: {e}")));
            }
        },
        WorkerTask::FetchCoverArt { url } => {
            if let Ok(resp) = ureq::get(&url).call() {
                let mut bytes = Vec::new();
                if std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).is_ok() {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let (width, height) = rgba.dimensions();
                        let _ = out.send(WorkerEvent::CoverArtReady {
                            width,
                            height,
                            rgba: rgba.into_raw(),
                        });
                    }
                }
            }
        }
    }
}
