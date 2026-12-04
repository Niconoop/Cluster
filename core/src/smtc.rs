//! Lokaler Windows-SMTC-Leser (System Media Transport Controls) für das Musik-Widget im Cluster.
//! 100 % offline über WinRT — liest Titel, Interpret, Quelle, Fortschritt, Status und Cover.

use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SmtcMedia {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub playing: bool,
    pub progress_ms: i64,
    pub duration_ms: i64,
    pub cover_bytes: Option<Vec<u8>>,
}

static LAST: RwLock<Option<SmtcMedia>> = RwLock::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn latest() -> Option<SmtcMedia> {
    LAST.read().clone()
}

fn winrt_now() -> i64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (unix.as_nanos() / 100) as i64 + 11_644_473_600 * 10_000_000
}

fn position_now(position_ms: i64, updated: i64, now: i64, playing: bool, duration_ms: i64) -> i64 {
    if !playing || updated <= 0 {
        return position_ms;
    }
    let since = ((now - updated) / 10_000).clamp(0, 6 * 60 * 60 * 1000);
    let p = position_ms + since;
    if duration_ms > 0 { p.min(duration_ms) } else { p }
}

fn friendly_app_name(source: &str) -> String {
    let file = source.rsplit(['\\', '/']).next().unwrap_or(source);
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    let lower = stem.to_lowercase();
    let known = match lower.as_str() {
        "player" | "spotify" => Some("Spotify"),
        "msedge" => Some("Browser"),
        "chrome" => Some("Chrome"),
        "firefox" => Some("Firefox"),
        "vlc" => Some("VLC"),
        "music" => Some("Musik"),
        "wmplayer" => Some("WMP"),
        _ => None,
    };
    if let Some(k) = known {
        return k.to_string();
    }
    if source.to_lowercase().contains("spotify") {
        return "Spotify".into();
    }
    let name = stem.rsplit('!').next().unwrap_or(stem);
    if name.is_empty() { source.to_string() } else { name.to_string() }
}

fn thumbnail(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> windows::core::Result<Vec<u8>> {
    let stream = props.Thumbnail()?.OpenReadAsync()?.join()?;
    let size = stream.Size()?.min(4 * 1024 * 1024) as u32;
    if size == 0 {
        return Ok(Vec::new());
    }
    let reader = DataReader::CreateDataReader(&stream)?;
    let loaded = reader.LoadAsync(size)?.join()?;
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(buf)
}

struct Poller {
    manager: Option<Manager>,
    last_title: String,
    last_cover: Option<Vec<u8>>,
    thumb_attempts: u32,
}

impl Poller {
    fn read(&mut self) -> windows::core::Result<Option<SmtcMedia>> {
        if self.manager.is_none() {
            self.manager = Some(Manager::RequestAsync()?.join()?);
        }
        let session: Session = match self.manager.as_ref().unwrap().GetCurrentSession() {
            Ok(s) => s,
            Err(_) => {
                self.last_title.clear();
                self.last_cover = None;
                self.thumb_attempts = 0;
                return Ok(None);
            }
        };
        let props = session.TryGetMediaPropertiesAsync()?.join()?;
        let timeline = session.GetTimelineProperties()?;
        let info = session.GetPlaybackInfo()?;
        let playing = info.PlaybackStatus()? == Status::Playing;
        let clean = |s: windows::core::Result<windows::core::HSTRING>| s.map(|h| h.to_string().replace('"', "")).unwrap_or_default();
        let title = clean(props.Title());
        if title.is_empty() {
            return Ok(None);
        }
        if title != self.last_title {
            self.last_title = title.clone();
            self.last_cover = None;
            self.thumb_attempts = 0;
        }
        if self.last_cover.is_none() && self.thumb_attempts < 5 {
            self.thumb_attempts += 1;
            if let Ok(bytes) = thumbnail(&props) {
                if !bytes.is_empty() {
                    self.last_cover = Some(bytes);
                }
            }
        }
        let dur = (timeline.EndTime()?.Duration / 10_000).max(0);
        let pos = (timeline.Position()?.Duration / 10_000).max(0);
        let updated = timeline.LastUpdatedTime()?.UniversalTime;
        let progress = position_now(pos, updated, winrt_now(), playing, dur);
        let source = friendly_app_name(&clean(session.SourceAppUserModelId()));
        Ok(Some(SmtcMedia {
            title,
            artist: clean(props.Artist()),
            source: if source.is_empty() { "Medien".into() } else { source },
            playing,
            progress_ms: progress,
            duration_ms: dur,
            cover_bytes: self.last_cover.clone(),
        }))
    }
}

pub fn start() {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("cluster-smtc".into())
        .spawn(|| {
            let ro_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED).is_ok() };
            let mut poller = Poller { manager: None, last_title: String::new(), last_cover: None, thumb_attempts: 0 };
            while RUNNING.load(Ordering::Relaxed) && !crate::is_quitting() {
                match poller.read() {
                    Ok(media) => *LAST.write() = media,
                    Err(_) => {
                        poller.manager = None;
                    }
                }
                for _ in 0..15 {
                    if !RUNNING.load(Ordering::Relaxed) || crate::is_quitting() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            if ro_ok {
                unsafe { RoUninitialize() };
            }
            RUNNING.store(false, Ordering::SeqCst);
        })
        .ok();
}

pub fn stop() {
    RUNNING.store(false, Ordering::SeqCst);
}
