//! Share links. On a click, a 720p copy of a clip is made and uploaded to the share server
//! (`share/` in this repository), which shows it on a web page for 14 days. Nothing is uploaded
//! otherwise. Each link and its delete key are kept in `shares.json`, so the link can be copied
//! again or deleted, also after the clip itself was deleted.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use luhave_media::Resolved;
use luhave_media::share::{SharePlan, ShareSpec};
use luhave_settings::{EncoderChoice, VideoCodec};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::clips::blocking;
use crate::state::AppState;

pub const SHARE_EVENT: &str = "share-progress";

/// Where links are made. Set when building (`.cargo/config.toml`); `LUHAVE_SHARE_URL` at run time
/// overrides it (for testing with a local server).
const BUILT_IN_SERVER: Option<&str> = option_env!("LUHAVE_SHARE_URL");
/// Must match the server (`share/wrangler.jsonc`).
const MAX_BYTES: u64 = 50_000_000;
const KEEP_DAYS: u32 = 14;
/// The estimate may be a little off: refuse clearly before, rather than after the work.
const PLAN_LIMIT: u64 = MAX_BYTES * 95 / 100;

/// A link as kept on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    id: String,
    clip_id: i64,
    title: String,
    url: String,
    server: String,
    delete_key: String,
    created_at_ms: i64,
    expires_at_ms: i64,
    size_bytes: u64,
}

/// A link as the window sees it (without the delete key).
#[derive(Debug, Clone, Serialize)]
pub struct ShareLink {
    id: String,
    clip_id: i64,
    title: String,
    url: String,
    created_at_ms: i64,
    expires_at_ms: i64,
    size_bytes: u64,
}

impl From<&Stored> for ShareLink {
    fn from(s: &Stored) -> Self {
        Self {
            id: s.id.clone(),
            clip_id: s.clip_id,
            title: s.title.clone(),
            url: s.url.clone(),
            created_at_ms: s.created_at_ms,
            expires_at_ms: s.expires_at_ms,
            size_bytes: s.size_bytes,
        }
    }
}

#[derive(Default)]
struct Inner {
    /// Loaded from `shares.json` on first use.
    links: Option<Vec<Stored>>,
    /// The clip being shared now, and how to stop it.
    job: Option<(i64, Arc<AtomicBool>)>,
}

#[derive(Default)]
pub struct Shares(Mutex<Inner>);

fn lock(s: &Shares) -> MutexGuard<'_, Inner> {
    s.0.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn file(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().paths.data_dir.join("shares.json")
}

/// Links that are still online, loading them first if needed.
fn links<'a>(app: &AppHandle, inner: &'a mut Inner) -> &'a mut Vec<Stored> {
    let now = luhave_core::time::unix_millis();
    let list = inner.links.get_or_insert_with(|| {
        std::fs::read(file(app))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Stored>>(&b).ok())
            .unwrap_or_default()
    });
    list.retain(|s| s.expires_at_ms > now);
    list
}

fn save(app: &AppHandle, list: &[Stored]) -> Result<(), String> {
    let path = file(app);
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("Could not save the list of links: {e}"))
}

/// The share server, if this build has one.
fn server() -> Option<String> {
    let url = std::env::var("LUHAVE_SHARE_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .or(BUILT_IN_SERVER.map(str::to_owned))?;
    let url = url.trim().trim_end_matches('/').to_owned();
    let local = url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:");
    (url.starts_with("https://") || local).then_some(url)
}

/// The H.264 encoder for the copy, from the encoder test at start.
fn spec(app: &AppHandle) -> Result<ShareSpec, String> {
    let report = app
        .state::<AppState>()
        .encoders()
        .ok_or("Luhave is still testing the encoders on this computer. Try again in a moment.")?;
    match report.resolve(VideoCodec::H264, EncoderChoice::Auto) {
        Resolved::Ok { backend, .. } => {
            let vbr = report
                .encoders
                .iter()
                .find(|e| e.codec == VideoCodec::H264 && e.backend == backend)
                .is_some_and(|e| {
                    e.rate_controls
                        .iter()
                        .any(|r| r.mode == "vbr" && r.supported)
                });
            Ok(ShareSpec::hd720(backend, vbr))
        }
        Resolved::Unavailable { reason } => Err(format!(
            "Links need an H.264 encoder, and this computer has none that works: {reason}"
        )),
    }
}

#[derive(Serialize)]
pub struct ShareInfo {
    /// Whether this copy of Luhave has a share server at all.
    server: bool,
    /// Whether links can be made from this clip now; otherwise `reason` says why.
    available: bool,
    reason: Option<String>,
    keep_days: u32,
    max_mb: u64,
    /// The link of this clip, if it has one that is still online.
    link: Option<ShareLink>,
    /// Another clip that is being shared right now.
    busy_with: Option<i64>,
    /// Size of the copy (MB), picture size and frame rate.
    estimated_mb: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    /// Longest clip that fits, in seconds; the clip is longer if `too_long`.
    max_seconds: Option<u32>,
    too_long: bool,
}

/// What sharing this clip would mean, before anything is done.
#[tauri::command]
pub async fn share_info(app: AppHandle, clip_id: i64) -> Result<ShareInfo, String> {
    blocking(move || {
        let (link, busy_with) = {
            let shares = app.state::<Shares>();
            let mut inner = lock(&shares);
            let busy = inner.job.as_ref().map(|(id, _)| *id);
            let link = links(&app, &mut inner)
                .iter()
                .find(|s| s.clip_id == clip_id)
                .map(ShareLink::from);
            (link, busy)
        };
        let mut info = ShareInfo {
            server: server().is_some(),
            available: false,
            reason: None,
            keep_days: KEEP_DAYS,
            max_mb: MAX_BYTES / 1_000_000,
            link,
            busy_with,
            estimated_mb: None,
            width: None,
            height: None,
            fps: None,
            max_seconds: None,
            too_long: false,
        };
        if server().is_none() {
            info.reason = Some("This copy of Luhave has no share server set up.".into());
            return Ok(info);
        }
        let spec = match spec(&app) {
            Ok(s) => s,
            Err(e) => {
                info.reason = Some(e);
                return Ok(info);
            }
        };
        let clip = app
            .state::<AppState>()
            .library()?
            .clip(clip_id)
            .map_err(|e| e.to_string())?
            .ok_or("This clip is no longer in the library.")?;
        if !clip.path.is_file() {
            info.reason = Some("The file of this clip is missing.".into());
            return Ok(info);
        }
        let plan = luhave_media::share::plan(&clip.path, &spec)
            .map_err(|e| format!("Could not read the clip: {e}"))?;
        let per_sec = luhave_media::share::estimate_bytes(1000, spec.video_kbps, plan.audio_kbps);
        info.estimated_mb = Some(plan.estimated_bytes as f64 / 1e6);
        info.width = Some(plan.width);
        info.height = Some(plan.height);
        info.fps = Some(plan.fps);
        info.max_seconds = Some((PLAN_LIMIT / per_sec.max(1)) as u32);
        info.too_long = plan.estimated_bytes > PLAN_LIMIT;
        info.available = !info.too_long;
        if info.too_long {
            info.reason = Some(format!(
                "This clip is too long for a link. Trim it to {} or less first.",
                minutes(info.max_seconds.unwrap_or(0))
            ));
        }
        Ok(info)
    })
    .await
}

fn minutes(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[derive(Clone, Serialize)]
struct Progress {
    clip_id: i64,
    /// `preparing` (making the copy), `uploading`, then `done` or `failed`.
    stage: &'static str,
    percent: u8,
}

/// Make the copy, upload it and return the link.
#[tauri::command]
pub async fn share_clip(app: AppHandle, clip_id: i64) -> Result<ShareLink, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let shares = app.state::<Shares>();
        let mut inner = lock(&shares);
        if inner.job.is_some() {
            return Err("Another clip is being shared. Wait until it is done.".into());
        }
        if let Some(s) = links(&app, &mut inner)
            .iter()
            .find(|s| s.clip_id == clip_id)
        {
            return Ok(ShareLink::from(s));
        }
        inner.job = Some((clip_id, cancel.clone()));
    }
    let worker = app.clone();
    let result = blocking(move || share_now(&worker, clip_id, &cancel)).await;
    lock(&app.state::<Shares>()).job = None;
    // For windows that did not start it (the clip viewer was closed and opened again meanwhile).
    let _ = app.emit(
        SHARE_EVENT,
        Progress {
            clip_id,
            stage: if result.is_ok() { "done" } else { "failed" },
            percent: 100,
        },
    );
    if let Err(e) = &result {
        tracing::warn!(clip_id, error = %e, "sharing failed");
    }
    result
}

fn share_now(app: &AppHandle, clip_id: i64, cancel: &Arc<AtomicBool>) -> Result<ShareLink, String> {
    let server = server().ok_or("This copy of Luhave has no share server set up.")?;
    let spec = spec(app)?;
    let clip = app
        .state::<AppState>()
        .library()?
        .clip(clip_id)
        .map_err(|e| e.to_string())?
        .ok_or("This clip is no longer in the library.")?;
    let emit = |stage, percent: f32| {
        let _ = app.emit(
            SHARE_EVENT,
            Progress {
                clip_id,
                stage,
                percent: (percent * 100.0).round().clamp(0.0, 100.0) as u8,
            },
        );
    };

    let plan = luhave_media::share::plan(&clip.path, &spec)
        .map_err(|e| format!("Could not read the clip: {e}"))?;
    if plan.estimated_bytes > PLAN_LIMIT {
        return Err("This clip is too long for a link. Trim it first.".into());
    }
    let dir = std::env::temp_dir();
    remove_leftovers(&dir);
    let copy = TempFile(dir.join(format!("luhave-share-{}-{clip_id}.mp4", std::process::id())));
    emit("preparing", 0.0);
    luhave_media::share::make_copy(
        &clip.path,
        &copy.0,
        &spec,
        &mut |p| emit("preparing", p),
        cancel,
    )
    .map_err(|e| {
        if cancel.load(Ordering::Relaxed) {
            "Stopped.".to_string()
        } else {
            format!("Could not make the copy for the link: {e}")
        }
    })?;
    let size = std::fs::metadata(&copy.0).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!(
            "The copy came out at {:.0} MB, more than {} MB. Trim the clip and try again.",
            size as f64 / 1e6,
            MAX_BYTES / 1_000_000
        ));
    }

    // The picture that chat apps show with the link, from the copy itself.
    let thumb = TempFile(copy.0.with_extension("jpg"));
    let at = (plan.duration_ms as f64 / 2000.0).min(1.0);
    let picture = luhave_media::thumb::thumbnail(&copy.0, &thumb.0, at, plan.width)
        .map_err(|e| e.to_string())
        .and_then(|()| std::fs::read(&thumb.0).map_err(|e| e.to_string()));
    drop(thumb);

    emit("uploading", 0.0);
    let uploaded = upload(&server, copy, size, &plan, cancel, &|p| {
        emit("uploading", p)
    })?;
    if let Err(e) = picture.and_then(|bytes| upload_thumbnail(&server, &uploaded, bytes)) {
        tracing::warn!(error = %e, "the link has no preview picture");
    }

    let stored = Stored {
        id: uploaded.id,
        clip_id,
        title: clip.title.clone(),
        url: uploaded.url,
        server,
        delete_key: uploaded.delete_key,
        created_at_ms: luhave_core::time::unix_millis(),
        expires_at_ms: uploaded.expires_at.saturating_mul(1000),
        size_bytes: size,
    };
    let link = ShareLink::from(&stored);
    let shares = app.state::<Shares>();
    let mut inner = lock(&shares);
    let list = links(app, &mut inner);
    list.push(stored);
    // The link exists online even if the list cannot be saved; say so instead of hiding it.
    if let Err(e) = save(app, list) {
        tracing::error!(error = %e, "link not saved");
    }
    tracing::info!(clip_id, bytes = size, "clip shared");
    Ok(link)
}

/// Copies left behind when Luhave was ended while sharing (older than a day, so never one in use).
fn remove_leftovers(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let day = Duration::from_secs(24 * 60 * 60);
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > day);
        if old && e.file_name().to_string_lossy().starts_with("luhave-share-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Deletes the copy when sharing ends, also on errors.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Uploaded {
    id: String,
    url: String,
    delete_key: String,
    expires_at: i64,
}

#[derive(Deserialize)]
struct ServerError {
    error: String,
}

fn client() -> Result<reqwest::blocking::Client, String> {
    // The same as the updater does. rustls now prefers aws-lc-rs (post-quantum key exchange), which
    // Luhave does not otherwise contain; ring is what the updater already uses.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::blocking::Client::builder()
        .user_agent(concat!("Luhave/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        // 50 MB on a slow connection (1 Mbit/s) takes about 7 minutes.
        .timeout(Duration::from_secs(30 * 60))
        .build()
        .map_err(|e| format!("Could not prepare the upload: {e}"))
}

/// The server's own explanation of a refusal, or the status.
fn refusal(r: reqwest::blocking::Response) -> String {
    let status = r.status();
    match r.json::<ServerError>() {
        Ok(e) => format!("The share server said: {}", e.error),
        Err(_) => format!("The share server answered {status}."),
    }
}

fn unreachable(e: reqwest::Error) -> String {
    format!("Could not reach the share server. Check your internet connection. ({e})")
}

/// No progress for this long (also while the server stores the clip): give up.
const STALLED: Duration = Duration::from_secs(90);

fn upload(
    server: &str,
    copy: TempFile,
    size: u64,
    plan: &SharePlan,
    cancel: &Arc<AtomicBool>,
    progress: &dyn Fn(f32),
) -> Result<Uploaded, String> {
    let file = std::fs::File::open(&copy.0).map_err(|e| e.to_string())?;
    // The reader runs on another thread of the HTTP library: progress goes through a channel.
    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    let reader = Counting {
        inner: file,
        _file: copy,
        sent: 0,
        tx,
        cancel: cancel.clone(),
    };
    let body = reqwest::blocking::Body::sized(reader, size);
    let request = client()?
        .post(format!("{server}/api/clips"))
        .header("content-type", "video/mp4")
        .header("x-luhave-width", plan.width)
        .header("x-luhave-height", plan.height)
        .body(body);
    // The request cannot be interrupted from outside. If it hangs, it is left to end by itself (it
    // owns the copy, which is deleted then) and the user gets an answer now.
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("share-upload".into())
        .spawn(move || {
            let _ = done_tx.send(request.send());
        })
        .map_err(|e| format!("Could not start the upload: {e}"))?;
    let mut last = std::time::Instant::now();
    let response = loop {
        match done_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(r) => break r,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("The upload stopped unexpectedly.".into());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Some(sent) = rx.try_iter().last() {
            progress(sent as f32 / size.max(1) as f32);
            last = std::time::Instant::now();
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped.".into());
        }
        if last.elapsed() > STALLED {
            cancel.store(true, Ordering::Relaxed);
            return Err("The share server stopped answering. Try again later.".into());
        }
    };
    let response = response.map_err(|e| {
        if cancel.load(Ordering::Relaxed) {
            "Stopped.".to_string()
        } else {
            unreachable(e)
        }
    })?;
    if !response.status().is_success() {
        return Err(refusal(response));
    }
    let up: Uploaded = response
        .json()
        .map_err(|e| format!("The share server sent an answer Luhave does not understand: {e}"))?;
    // Only links on the server it was sent to.
    if !up.url.starts_with(&format!("{server}/")) || up.id.is_empty() || up.delete_key.is_empty() {
        return Err("The share server sent a link to somewhere else.".into());
    }
    progress(1.0);
    Ok(up)
}

fn upload_thumbnail(server: &str, up: &Uploaded, bytes: Vec<u8>) -> Result<(), String> {
    let r = client()?
        .put(format!("{server}/api/clips/{}/thumbnail", up.id))
        .bearer_auth(&up.delete_key)
        .header("content-type", "image/jpeg")
        .body(bytes)
        .send()
        .map_err(unreachable)?;
    if r.status().is_success() {
        Ok(())
    } else {
        Err(refusal(r))
    }
}

/// Counts what was read, and stops reading when cancelled.
struct Counting {
    inner: std::fs::File,
    /// Deleted after `inner` is closed (fields are dropped in this order).
    _file: TempFile,
    sent: u64,
    tx: std::sync::mpsc::Sender<u64>,
    cancel: Arc<AtomicBool>,
}

impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.sent += n as u64;
        let _ = self.tx.send(self.sent);
        Ok(n)
    }
}

/// Whether this copy of Luhave can make links.
#[tauri::command]
pub fn share_supported() -> bool {
    server().is_some()
}

/// Open a link in the web browser.
#[tauri::command]
pub async fn share_open(app: AppHandle, id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = {
        let shares = app.state::<Shares>();
        let mut inner = lock(&shares);
        links(&app, &mut inner)
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.url.clone())
    };
    let url = url.ok_or("This link is not online anymore.")?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("Could not open the web browser: {e}"))
}

/// Stop making or uploading the copy.
#[tauri::command]
pub fn share_cancel(app: AppHandle) {
    if let Some((_, cancel)) = &lock(&app.state::<Shares>()).job {
        cancel.store(true, Ordering::Relaxed);
    }
}

/// Links that are still online, newest first.
#[tauri::command]
pub async fn share_list(app: AppHandle) -> Result<Vec<ShareLink>, String> {
    blocking(move || {
        let shares = app.state::<Shares>();
        let mut inner = lock(&shares);
        let mut list: Vec<ShareLink> = links(&app, &mut inner)
            .iter()
            .map(ShareLink::from)
            .collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.created_at_ms));
        Ok(list)
    })
    .await
}

/// Take a link offline now.
#[tauri::command]
pub async fn share_delete(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        let stored = {
            let shares = app.state::<Shares>();
            let mut inner = lock(&shares);
            links(&app, &mut inner).iter().find(|s| s.id == id).cloned()
        };
        let Some(s) = stored else {
            return Ok(()); // expired already
        };
        let r = client()?
            .delete(format!("{}/api/clips/{}", s.server, s.id))
            .bearer_auth(&s.delete_key)
            .send()
            .map_err(unreachable)?;
        if !r.status().is_success() {
            return Err(refusal(r));
        }
        let shares = app.state::<Shares>();
        let mut inner = lock(&shares);
        let list = links(&app, &mut inner);
        list.retain(|x| x.id != id);
        save(&app, list)?;
        tracing::info!(clip_id = s.clip_id, "link deleted");
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_are_written_like_a_clock() {
        assert_eq!(minutes(150), "2:30");
        assert_eq!(minutes(59), "0:59");
        assert_eq!(minutes(3600), "60:00");
    }
}
