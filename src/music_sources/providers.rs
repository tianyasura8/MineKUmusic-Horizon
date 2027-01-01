//! Pure-Rust HTTP music source clients (`ureq` + rustls) for NetEase, QQ, and Kugou.

use std::time::Duration;
use crate::music_protocol::{MusicSourceKind, SongRef};
use serde_json::Value;

use super::credentials::{QrLoginSession, QrPollStatus};
use super::lyrics::{LyricDocument, parse_lyrics};
use super::models::{
    AlbumDetail, ArtistDetail, AudioQuality, AudioUrlResult, PersonalPlaylist, SourceError,
    TrackItem,
};

/// Unified trait implemented by NetEase, QQ, and Kugou personal music providers.
pub trait MusicProvider: Send + Sync {
    fn kind(&self) -> MusicSourceKind;
    fn search(&self, keyword: &str, page: u32, page_size: u32, cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError>;
    fn resolve_audio_url(&self, song: &SongRef, quality: AudioQuality, cookie: Option<&str>) -> Result<AudioUrlResult, SourceError>;
    fn fetch_lyrics(&self, song: &SongRef, cookie: Option<&str>) -> Result<LyricDocument, SourceError>;
    fn user_playlists(&self, user_id: &str, cookie: &str) -> Result<Vec<PersonalPlaylist>, SourceError>;
    fn playlist_tracks(&self, playlist_id: &str, cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError>;
    fn daily_recommend(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError>;
    fn personal_fm(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError>;
    fn cloud_tracks(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError>;
    fn artist_detail(&self, artist_id: &str, cookie: Option<&str>) -> Result<ArtistDetail, SourceError>;
    fn album_detail(&self, album_id: &str, cookie: Option<&str>) -> Result<AlbumDetail, SourceError>;
    fn start_qr_login(&self) -> Result<QrLoginSession, SourceError>;
    fn poll_qr_login(&self, session: &QrLoginSession) -> Result<QrPollStatus, SourceError>;
}

fn build_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build()
}

/// NetEase Cloud Music client.
pub struct NeteaseClient {
    agent: ureq::Agent,
    api_base: String,
}

impl Default for NeteaseClient {
    fn default() -> Self {
        Self::new("https://music.163.com")
    }
}

impl NeteaseClient {
    pub fn new(api_base: impl Into<String>) -> Self {
        Self {
            agent: build_agent(),
            api_base: api_base.into().trim_end_matches('/').to_owned(),
        }
    }

    fn get_json(&self, url: &str, cookie: Option<&str>) -> Result<Value, SourceError> {
        let mut req = self
            .agent
            .get(url)
            .set("User-Agent", "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36")
            .set("Referer", "https://music.163.com/");
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let resp = req
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?;
        resp.into_json::<Value>()
            .map_err(|e| SourceError::Parse(e.to_string()))
    }
}

impl MusicProvider for NeteaseClient {
    fn kind(&self) -> MusicSourceKind {
        MusicSourceKind::Netease
    }

    fn search(&self, keyword: &str, page: u32, page_size: u32, cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        let offset = page * page_size;
        let url = format!(
            "{}/api/cloudsearch/pc?s={}&type=1&limit={}&offset={}",
            self.api_base,
            urlencoding_simple(keyword),
            page_size,
            offset
        );
        let json = self.get_json(&url, cookie)?;
        let songs = json
            .pointer("/result/songs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(songs.iter().filter_map(parse_netease_track).collect())
    }

    fn resolve_audio_url(&self, song: &SongRef, quality: AudioQuality, cookie: Option<&str>) -> Result<AudioUrlResult, SourceError> {
        let url = format!(
            "{}/api/song/enhance/player/url/v1?ids=[{}]&level={}&encodeType=flac",
            self.api_base,
            song.native_id,
            quality.netease_level()
        );
        let json = self.get_json(&url, cookie)?;
        let item = json
            .pointer("/data/0")
            .ok_or_else(|| SourceError::Parse("missing data[0]".into()))?;
        let audio_url = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .ok_or(SourceError::VipRequired)?;
        Ok(AudioUrlResult {
            url: audio_url.to_owned(),
            format: item.get("type").and_then(Value::as_str).unwrap_or("mp3").to_owned(),
            bitrate_kbps: (item.get("br").and_then(Value::as_u64).unwrap_or(128_000) / 1000) as u32,
            quality,
        })
    }

    fn fetch_lyrics(&self, song: &SongRef, cookie: Option<&str>) -> Result<LyricDocument, SourceError> {
        let url = format!(
            "{}/api/song/lyric/v1?id={}&cp=false&tv=0&lv=0&rv=0&kv=0&yv=0&ytv=0&yrv=0",
            self.api_base, song.native_id
        );
        let json = self.get_json(&url, cookie)?;
        let primary = json
            .pointer("/yrc/lyric")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| json.pointer("/lrc/lyric").and_then(Value::as_str))
            .unwrap_or_default();
        let translated = json.pointer("/tlyric/lyric").and_then(Value::as_str);
        Ok(parse_lyrics(primary, translated))
    }

    fn user_playlists(&self, user_id: &str, cookie: &str) -> Result<Vec<PersonalPlaylist>, SourceError> {
        let url = format!("{}/api/user/playlist?uid={}&limit=60&offset=0", self.api_base, user_id);
        let json = self.get_json(&url, Some(cookie))?;
        let list = json
            .get("playlist")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|p| {
                Some(PersonalPlaylist {
                    id: p.get("id")?.as_i64()?.to_string(),
                    source: MusicSourceKind::Netease,
                    name: p.get("name")?.as_str()?.to_owned(),
                    creator: p.pointer("/creator/nickname").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    cover_url: p.get("coverImgUrl").and_then(Value::as_str).map(str::to_owned),
                    track_count: p.get("trackCount").and_then(Value::as_u64).unwrap_or(0) as u32,
                    description: p.get("description").and_then(Value::as_str).unwrap_or_default().to_owned(),
                })
            })
            .collect())
    }

    fn playlist_tracks(&self, playlist_id: &str, cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        let url = format!("{}/api/v6/playlist/detail?id={}", self.api_base, playlist_id);
        let json = self.get_json(&url, cookie)?;
        let tracks = json
            .pointer("/playlist/tracks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(tracks.iter().filter_map(parse_netease_track).collect())
    }

    fn daily_recommend(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        let url = format!("{}/api/v3/discovery/recommend/songs", self.api_base);
        let json = self.get_json(&url, Some(cookie))?;
        let songs = json
            .pointer("/data/dailySongs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(songs.iter().filter_map(parse_netease_track).collect())
    }

    fn personal_fm(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        let url = format!("{}/api/v1/radio/get", self.api_base);
        let json = self.get_json(&url, Some(cookie))?;
        let songs = json
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(songs.iter().filter_map(parse_netease_track).collect())
    }

    fn cloud_tracks(&self, cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        let url = format!("{}/api/v1/cloud/get?limit=100&offset=0", self.api_base);
        let json = self.get_json(&url, Some(cookie))?;
        let data = json
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(data
            .iter()
            .filter_map(|item| item.get("simpleSong").and_then(parse_netease_track))
            .collect())
    }

    fn artist_detail(&self, artist_id: &str, cookie: Option<&str>) -> Result<ArtistDetail, SourceError> {
        let url = format!("{}/api/v1/artist/{}", self.api_base, artist_id);
        let json = self.get_json(&url, cookie)?;
        let artist = json.get("artist").cloned().unwrap_or(Value::Null);
        let hot = json
            .get("hotSongs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(ArtistDetail {
            id: artist_id.to_owned(),
            source: MusicSourceKind::Netease,
            name: artist.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
            avatar_url: artist.get("picUrl").and_then(Value::as_str).map(str::to_owned),
            bio: artist.get("briefDesc").and_then(Value::as_str).unwrap_or_default().to_owned(),
            top_tracks: hot.iter().filter_map(parse_netease_track).collect(),
        })
    }

    fn album_detail(&self, album_id: &str, cookie: Option<&str>) -> Result<AlbumDetail, SourceError> {
        let url = format!("{}/api/v1/album/{}", self.api_base, album_id);
        let json = self.get_json(&url, cookie)?;
        let album = json.get("album").cloned().unwrap_or(Value::Null);
        let songs = json
            .get("songs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(AlbumDetail {
            id: album_id.to_owned(),
            source: MusicSourceKind::Netease,
            name: album.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
            artist: album.pointer("/artist/name").and_then(Value::as_str).unwrap_or_default().to_owned(),
            cover_url: album.get("picUrl").and_then(Value::as_str).map(str::to_owned),
            publish_year: None,
            tracks: songs.iter().filter_map(parse_netease_track).collect(),
        })
    }

    fn start_qr_login(&self) -> Result<QrLoginSession, SourceError> {
        let url = format!("{}/api/login/qrcode/unikey?type=1", self.api_base);
        let json = self.get_json(&url, None)?;
        let key = json
            .get("unikey")
            .and_then(Value::as_str)
            .ok_or_else(|| SourceError::Parse("missing unikey".into()))?
            .to_owned();
        let qr_url = format!("https://music.163.com/login?codekey={key}");
        Ok(QrLoginSession {
            source: MusicSourceKind::Netease,
            key,
            qr_url,
            status: QrPollStatus::Waiting,
        })
    }

    fn poll_qr_login(&self, session: &QrLoginSession) -> Result<QrPollStatus, SourceError> {
        let url = format!(
            "{}/api/login/qrcode/client/login?key={}&type=1",
            self.api_base, session.key
        );
        let resp = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?;
        let cookies: Vec<String> = resp.all("Set-Cookie").into_iter().map(str::to_owned).collect();
        let json: Value = resp
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let code = json.get("code").and_then(Value::as_i64).unwrap_or(0);
        match code {
            800 => Ok(QrPollStatus::Expired),
            801 => Ok(QrPollStatus::Waiting),
            802 => Ok(QrPollStatus::Scanned),
            803 => Ok(QrPollStatus::Authorized {
                cookie: cookies.join("; "),
                nickname: json
                    .get("nickname")
                    .and_then(Value::as_str)
                    .unwrap_or("网易云用户")
                    .to_owned(),
                user_id: json
                    .get("userId")
                    .and_then(Value::as_i64)
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                is_vip: json.get("vipType").and_then(Value::as_i64).unwrap_or(0) > 0,
            }),
            other => Ok(QrPollStatus::Failed(format!("code {other}"))),
        }
    }
}

/// QQ Music client (u.y.qq.com / c.y.qq.com).
pub struct QqClient {
    agent: ureq::Agent,
}

impl Default for QqClient {
    fn default() -> Self {
        Self { agent: build_agent() }
    }
}

impl MusicProvider for QqClient {
    fn kind(&self) -> MusicSourceKind {
        MusicSourceKind::Qq
    }

    fn search(&self, keyword: &str, page: u32, page_size: u32, cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        let payload = serde_json::json!({
            "comm": { "ct": "19", "cv": "1859", "uin": "0" },
            "req": {
                "method": "DoSearchForQQMusicDesktop",
                "module": "music.search.SearchCgiService",
                "param": {
                    "query": keyword,
                    "page_num": page + 1,
                    "num_per_page": page_size,
                    "search_type": 0
                }
            }
        });
        let mut req = self
            .agent
            .post("https://u.y.qq.com/cgi-bin/musicu.fcg")
            .set("Referer", "https://y.qq.com/");
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let json: Value = req
            .send_json(payload)
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;

        let list = json
            .pointer("/req/data/body/song/list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|s| {
                let mid = s.get("mid")?.as_str()?;
                let song = SongRef::qq(mid).ok()?;
                let singers = s
                    .get("singer")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|a| a.get("name").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join(" / ")
                    })
                    .unwrap_or_default();
                let album_mid = s.pointer("/album/mid").and_then(Value::as_str);
                let cover_url = album_mid.map(|m| {
                    format!("https://y.gtimg.cn/music/photo_new/T002R300x300M000{m}.jpg")
                });
                Some(TrackItem {
                    song,
                    title: s.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    artist: singers,
                    artist_id: s.pointer("/singer/0/mid").and_then(Value::as_str).map(str::to_owned),
                    album: s.pointer("/album/name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    album_id: album_mid.map(str::to_owned),
                    cover_url,
                    duration_ms: s.get("interval").and_then(Value::as_u64).unwrap_or(0) * 1000,
                    vip: s.pointer("/pay/pay_play").and_then(Value::as_i64).unwrap_or(0) > 0,
                })
            })
            .collect())
    }

    fn resolve_audio_url(&self, song: &SongRef, quality: AudioQuality, cookie: Option<&str>) -> Result<AudioUrlResult, SourceError> {
        let (prefix, ext) = match quality {
            AudioQuality::Lossless | AudioQuality::HiRes => ("F000", "flac"),
            AudioQuality::ExHigh => ("M800", "mp3"),
            _ => ("M500", "mp3"),
        };
        let filename = format!("{prefix}{}.{ext}", song.native_id);
        let payload = serde_json::json!({
            "req_0": {
                "module": "vkey.GetVkeyServer",
                "method": "CgiGetVkey",
                "param": {
                    "guid": "0",
                    "songmid": [song.native_id],
                    "filename": [filename],
                    "songtype": [0],
                    "uin": "0",
                    "platform": "20"
                }
            }
        });
        let mut req = self
            .agent
            .post("https://u.y.qq.com/cgi-bin/musicu.fcg")
            .set("Referer", "https://y.qq.com/");
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let json: Value = req
            .send_json(payload)
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let purl = json
            .pointer("/req_0/data/midurlinfo/0/purl")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .ok_or(SourceError::VipRequired)?;
        Ok(AudioUrlResult {
            url: format!("https://dl.stream.qqmusic.qq.com/{purl}"),
            format: ext.to_owned(),
            bitrate_kbps: match quality {
                AudioQuality::Lossless | AudioQuality::HiRes => 900,
                AudioQuality::ExHigh => 320,
                _ => 128,
            },
            quality,
        })
    }

    fn fetch_lyrics(&self, song: &SongRef, cookie: Option<&str>) -> Result<LyricDocument, SourceError> {
        let url = format!(
            "https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={}&format=json&nobase64=1",
            song.native_id
        );
        let mut req = self.agent.get(&url).set("Referer", "https://y.qq.com/");
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let json: Value = req
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let lrc = json.get("lyric").and_then(Value::as_str).unwrap_or_default();
        let trans = json.get("trans").and_then(Value::as_str);
        Ok(parse_lyrics(lrc, trans))
    }

    fn user_playlists(&self, _user_id: &str, _cookie: &str) -> Result<Vec<PersonalPlaylist>, SourceError> {
        Ok(Vec::new())
    }
    fn playlist_tracks(&self, _playlist_id: &str, _cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn daily_recommend(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn personal_fm(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn cloud_tracks(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Err(SourceError::Unsupported(MusicSourceKind::Qq))
    }
    fn artist_detail(&self, artist_id: &str, _cookie: Option<&str>) -> Result<ArtistDetail, SourceError> {
        Ok(ArtistDetail {
            id: artist_id.to_owned(),
            source: MusicSourceKind::Qq,
            name: String::new(),
            avatar_url: None,
            bio: String::new(),
            top_tracks: Vec::new(),
        })
    }
    fn album_detail(&self, album_id: &str, _cookie: Option<&str>) -> Result<AlbumDetail, SourceError> {
        Ok(AlbumDetail {
            id: album_id.to_owned(),
            source: MusicSourceKind::Qq,
            name: String::new(),
            artist: String::new(),
            cover_url: None,
            publish_year: None,
            tracks: Vec::new(),
        })
    }
    fn start_qr_login(&self) -> Result<QrLoginSession, SourceError> {
        Ok(QrLoginSession {
            source: MusicSourceKind::Qq,
            key: "qq-qr-pending".into(),
            qr_url: "https://ssl.ptlogin2.qq.com/ptqrshow?appid=716027609&e=2&l=M&s=3&d=72&v=4".into(),
            status: QrPollStatus::Waiting,
        })
    }
    fn poll_qr_login(&self, _session: &QrLoginSession) -> Result<QrPollStatus, SourceError> {
        Ok(QrPollStatus::Waiting)
    }
}

/// Kugou Music client (personal mode).
pub struct KugouClient {
    agent: ureq::Agent,
}

impl Default for KugouClient {
    fn default() -> Self {
        Self { agent: build_agent() }
    }
}

impl MusicProvider for KugouClient {
    fn kind(&self) -> MusicSourceKind {
        MusicSourceKind::Kugou
    }

    fn search(&self, keyword: &str, page: u32, page_size: u32, _cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        let url = format!(
            "https://mobilecdn.kugou.com/api/v3/search/song?format=json&keyword={}&page={}&pagesize={}",
            urlencoding_simple(keyword),
            page + 1,
            page_size
        );
        let json: Value = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let list = json
            .pointer("/data/info")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|s| {
                let hash = s.get("hash")?.as_str()?;
                let song = SongRef::new(MusicSourceKind::Kugou, hash).ok()?;
                Some(TrackItem {
                    song,
                    title: s.get("songname").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    artist: s.get("singername").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    artist_id: None,
                    album: s.get("album_name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    album_id: s.get("album_id").and_then(Value::as_str).map(str::to_owned),
                    cover_url: None,
                    duration_ms: s.get("duration").and_then(Value::as_u64).unwrap_or(0) * 1000,
                    vip: s.get("privilege").and_then(Value::as_i64).unwrap_or(0) >= 8,
                })
            })
            .collect())
    }

    fn resolve_audio_url(&self, song: &SongRef, quality: AudioQuality, cookie: Option<&str>) -> Result<AudioUrlResult, SourceError> {
        let url = format!(
            "https://wwwapi.kugou.com/yy/index.php?r=play/getdata&hash={}",
            song.native_id
        );
        let mut req = self.agent.get(&url);
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let json: Value = req
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let play_url = json
            .pointer("/data/play_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(SourceError::VipRequired)?;
        Ok(AudioUrlResult {
            url: play_url.to_owned(),
            format: "mp3".into(),
            bitrate_kbps: 128,
            quality,
        })
    }

    fn fetch_lyrics(&self, song: &SongRef, cookie: Option<&str>) -> Result<LyricDocument, SourceError> {
        let url = format!(
            "https://wwwapi.kugou.com/yy/index.php?r=play/getdata&hash={}",
            song.native_id
        );
        let mut req = self.agent.get(&url);
        if let Some(c) = cookie {
            req = req.set("Cookie", c);
        }
        let json: Value = req
            .call()
            .map_err(|e| SourceError::Network(e.to_string()))?
            .into_json()
            .map_err(|e| SourceError::Parse(e.to_string()))?;
        let lyrics = json
            .pointer("/data/lyrics")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(parse_lyrics(lyrics, None))
    }

    fn user_playlists(&self, _user_id: &str, _cookie: &str) -> Result<Vec<PersonalPlaylist>, SourceError> {
        Ok(Vec::new())
    }
    fn playlist_tracks(&self, _playlist_id: &str, _cookie: Option<&str>) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn daily_recommend(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn personal_fm(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Ok(Vec::new())
    }
    fn cloud_tracks(&self, _cookie: &str) -> Result<Vec<TrackItem>, SourceError> {
        Err(SourceError::Unsupported(MusicSourceKind::Kugou))
    }
    fn artist_detail(&self, artist_id: &str, _cookie: Option<&str>) -> Result<ArtistDetail, SourceError> {
        Ok(ArtistDetail {
            id: artist_id.to_owned(),
            source: MusicSourceKind::Kugou,
            name: String::new(),
            avatar_url: None,
            bio: String::new(),
            top_tracks: Vec::new(),
        })
    }
    fn album_detail(&self, album_id: &str, _cookie: Option<&str>) -> Result<AlbumDetail, SourceError> {
        Ok(AlbumDetail {
            id: album_id.to_owned(),
            source: MusicSourceKind::Kugou,
            name: String::new(),
            artist: String::new(),
            cover_url: None,
            publish_year: None,
            tracks: Vec::new(),
        })
    }
    fn start_qr_login(&self) -> Result<QrLoginSession, SourceError> {
        Ok(QrLoginSession {
            source: MusicSourceKind::Kugou,
            key: "kugou-qr-pending".into(),
            qr_url: "https://login-user.kugou.com/v2/qrcode".into(),
            status: QrPollStatus::Waiting,
        })
    }
    fn poll_qr_login(&self, _session: &QrLoginSession) -> Result<QrPollStatus, SourceError> {
        Ok(QrPollStatus::Waiting)
    }
}

/// Registry dispatching personal music calls to NetEase / QQ / Kugou.
pub struct SourceRegistry {
    pub netease: NeteaseClient,
    pub qq: QqClient,
    pub kugou: KugouClient,
}

impl Default for SourceRegistry {
    fn default() -> Self {
        Self {
            netease: NeteaseClient::default(),
            qq: QqClient::default(),
            kugou: KugouClient::default(),
        }
    }
}

impl SourceRegistry {
    pub fn provider(&self, kind: MusicSourceKind) -> &dyn MusicProvider {
        match kind {
            MusicSourceKind::Netease => &self.netease,
            MusicSourceKind::Qq => &self.qq,
            MusicSourceKind::Kugou => &self.kugou,
        }
    }
}

fn parse_netease_track(v: &Value) -> Option<TrackItem> {
    let id = v.get("id")?.as_i64()?;
    let song = SongRef::netease(id).ok()?;
    let artists = v
        .get("ar")
        .or_else(|| v.get("artists"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .unwrap_or_default();
    let artist_id = v
        .pointer("/ar/0/id")
        .or_else(|| v.pointer("/artists/0/id"))
        .and_then(Value::as_i64)
        .map(|i| i.to_string());
    let al = v.get("al").or_else(|| v.get("album"));
    Some(TrackItem {
        song,
        title: v.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
        artist: artists,
        artist_id,
        album: al.and_then(|a| a.get("name")).and_then(Value::as_str).unwrap_or_default().to_owned(),
        album_id: al.and_then(|a| a.get("id")).and_then(Value::as_i64).map(|i| i.to_string()),
        cover_url: al.and_then(|a| a.get("picUrl")).and_then(Value::as_str).map(str::to_owned),
        duration_ms: v.get("dt").or_else(|| v.get("duration")).and_then(Value::as_u64).unwrap_or(0),
        vip: v.get("fee").and_then(Value::as_i64).unwrap_or(0) == 1,
    })
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}
