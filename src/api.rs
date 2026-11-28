//! osu! API v2 client (client-credentials) with strict rate limiting and aggressive caching.
//!
//! Usage rules from the official docs (osu.ppy.sh/docs, "Terms of Use"):
//! - stay at or below 60 requests/minute (we enforce ≥1.1s between requests and ≤50/min),
//! - cache retrieved data and reuse it instead of re-requesting,
//! - no mass harvesting / polling.
//!
//! All network access happens on one worker thread, so requests are naturally serialised.

use crate::settings::cache_dir;
use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const API_BASE: &str = "https://osu.ppy.sh/api/v2";
const TOKEN_URL: &str = "https://osu.ppy.sh/oauth/token";
const MIN_INTERVAL: Duration = Duration::from_millis(1100);
const MAX_PER_MINUTE: usize = 50;
const USER_AGENT: &str = concat!("osu-replay-viewer/", env!("CARGO_PKG_VERSION"));

const DAY: u64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ApiRequest {
    /// `GET /beatmaps/lookup?checksum=`
    BeatmapByChecksum(String),
    /// `GET /users/{id}/osu` or `/users/@name/osu`
    User { id: Option<i64>, name: String },
    /// `POST /beatmaps/{id}/attributes`
    Attributes { beatmap_id: i64, mods: u32 },
    /// `.osu` file from the website (`/osu/{id}`), verified against the expected MD5.
    OsuFile { beatmap_id: i64, md5: String },
    /// Plain image download (beatmap covers, avatars).
    Image { url: String, key: String },
    /// `GET /beatmaps/{id}/scores/users/{user}/all`: a user's scores (with pp) on one beatmap.
    UserBeatmapScores { beatmap_id: i64, user_id: i64 },
    /// Discards the cached token and requests a fresh one (one request; never cached).
    TestConnection,
}

impl ApiRequest {
    fn cache_key(&self) -> String {
        match self {
            ApiRequest::BeatmapByChecksum(md5) => format!("beatmap-md5-{md5}"),
            ApiRequest::User { id: Some(id), .. } => format!("user-{id}"),
            ApiRequest::User { name, .. } => format!("user-name-{}", sanitize(&name.to_lowercase())),
            ApiRequest::Attributes { beatmap_id, mods } => format!("attributes-{beatmap_id}-{mods}"),
            ApiRequest::OsuFile { md5, .. } => format!("osu-{md5}"),
            ApiRequest::Image { key, .. } => format!("img-{}", sanitize(key)),
            ApiRequest::UserBeatmapScores { beatmap_id, user_id } => format!("scores-{beatmap_id}-{user_id}"),
            ApiRequest::TestConnection => "test".into(),
        }
    }

    fn ttl(&self) -> u64 {
        match self {
            ApiRequest::BeatmapByChecksum(_) => 30 * DAY,
            ApiRequest::User { .. } | ApiRequest::UserBeatmapScores { .. } => DAY,
            ApiRequest::Attributes { .. } => 30 * DAY,
            ApiRequest::OsuFile { .. } | ApiRequest::Image { .. } => u64::MAX,
            ApiRequest::TestConnection => 0,
        }
    }

    fn needs_token(&self) -> bool {
        !matches!(self, ApiRequest::OsuFile { .. } | ApiRequest::Image { .. })
    }
}

/// Where the API credentials came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialSource {
    Environment,
    File,
}

#[derive(Serialize, Deserialize, Default)]
struct CredentialFile {
    client_id: String,
    client_secret: String,
}

fn credentials_path() -> PathBuf {
    crate::settings::config_dir().join("credentials.toml")
}

/// `OSU_CLIENT_ID` / `OSU_CLIENT_SECRET` from the environment, else the credentials file saved from
/// Settings (kept separate from settings.toml, readable only by the user).
pub fn credentials() -> Option<(String, String, CredentialSource)> {
    let id = std::env::var("OSU_CLIENT_ID").unwrap_or_default();
    let secret = std::env::var("OSU_CLIENT_SECRET").unwrap_or_default();
    if !id.trim().is_empty() && !secret.trim().is_empty() {
        return Some((id.trim().to_string(), secret.trim().to_string(), CredentialSource::Environment));
    }
    let file: CredentialFile = toml::from_str(&std::fs::read_to_string(credentials_path()).ok()?).ok()?;
    (!file.client_id.trim().is_empty() && !file.client_secret.trim().is_empty())
        .then(|| (file.client_id.trim().to_string(), file.client_secret.trim().to_string(), CredentialSource::File))
}

/// Saves (or, with empty values, deletes) the credentials file.
pub fn save_credentials(client_id: &str, client_secret: &str) -> Result<()> {
    let path = credentials_path();
    if client_id.trim().is_empty() && client_secret.trim().is_empty() {
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = toml::to_string(&CredentialFile { client_id: client_id.trim().into(), client_secret: client_secret.trim().into() })?;
    write_private(&path, text.as_bytes())
}

/// Writes a file only the current user can read.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(bytes)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect()
}

#[derive(Clone, Debug)]
pub enum ApiPayload {
    Json(serde_json::Value),
    Bytes(Arc<Vec<u8>>),
    NotFound,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct ApiResponse {
    pub request: ApiRequest,
    pub payload: ApiPayload,
    pub from_cache: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ApiStatus {
    #[default]
    Unknown,
    NoCredentials,
    Ready,
    AuthFailed(String),
    Backoff(String),
}

/// Shared counters for the settings page.
#[derive(Default)]
pub struct ApiStats {
    pub network_requests: AtomicU32,
    pub cache_hits: AtomicU32,
    pub status: Mutex<ApiStatus>,
}

#[derive(Serialize, Deserialize)]
struct CachedToken {
    access_token: String,
    expires_at: u64,
}

#[derive(Serialize, Deserialize)]
struct CacheEnvelope {
    fetched_at: u64,
    not_found: bool,
    #[serde(default)]
    json: Option<serde_json::Value>,
}

pub struct ApiClient {
    tx: Sender<ApiRequest>,
    rx: Receiver<ApiResponse>,
    pending: HashSet<ApiRequest>,
    pub stats: Arc<ApiStats>,
}

impl ApiClient {
    pub fn new() -> Self {
        let (req_tx, req_rx) = unbounded::<ApiRequest>();
        let (resp_tx, resp_rx) = unbounded::<ApiResponse>();
        let stats = Arc::new(ApiStats::default());
        let worker_stats = stats.clone();
        std::thread::Builder::new()
            .name("osu-api".into())
            .spawn(move || Worker::new(worker_stats).run(req_rx, resp_tx))
            .expect("spawn api thread");
        *stats.status.lock() = if credentials().is_none() { ApiStatus::NoCredentials } else { ApiStatus::Unknown };
        Self { tx: req_tx, rx: resp_rx, pending: HashSet::new(), stats }
    }

    pub fn has_credentials() -> bool {
        credentials().is_some()
    }

    /// Re-reads the credentials (after they were edited in Settings).
    pub fn credentials_changed(&self) {
        *self.stats.status.lock() = if credentials().is_none() { ApiStatus::NoCredentials } else { ApiStatus::Unknown };
    }

    /// Queue a request (deduplicated while in flight).
    pub fn request(&mut self, req: ApiRequest) {
        if self.pending.insert(req.clone()) {
            let _ = self.tx.send(req);
        }
    }

    pub fn is_pending(&self, req: &ApiRequest) -> bool {
        self.pending.contains(req)
    }

    pub fn poll(&mut self) -> Vec<ApiResponse> {
        let mut out = Vec::new();
        while let Ok(r) = self.rx.try_recv() {
            self.pending.remove(&r.request);
            out.push(r);
        }
        out
    }

    pub fn clear_cache() -> Result<()> {
        let dir = cache_dir().join("api");
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        Ok(())
    }

    pub fn cache_size_bytes() -> u64 {
        fn walk(p: &std::path::Path) -> u64 {
            std::fs::read_dir(p)
                .map(|it| it.flatten().map(|e| if e.path().is_dir() { walk(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum())
                .unwrap_or(0)
        }
        walk(&cache_dir().join("api"))
    }
}

impl Default for ApiClient {
    fn default() -> Self {
        Self::new()
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Worker {
    agent: ureq::Agent,
    token: Option<CachedToken>,
    history: VecDeque<Instant>,
    last: Option<Instant>,
    backoff_until: Option<Instant>,
    failures: u32,
    auth_failed: bool,
    stats: Arc<ApiStats>,
    dir: PathBuf,
}

impl Worker {
    fn new(stats: Arc<ApiStats>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .build();
        let dir = cache_dir().join("api");
        let _ = std::fs::create_dir_all(&dir);
        let token = std::fs::read_to_string(dir.join("token.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<CachedToken>(&s).ok())
            .filter(|t| t.expires_at > now() + 300);
        Self { agent: config.into(), token, history: VecDeque::new(), last: None, backoff_until: None, failures: 0, auth_failed: false, stats, dir }
    }

    fn run(mut self, rx: Receiver<ApiRequest>, tx: Sender<ApiResponse>) {
        while let Ok(req) = rx.recv() {
            let resp = self.handle(req);
            if tx.send(resp).is_err() {
                break;
            }
        }
    }

    fn cache_path(&self, req: &ApiRequest) -> PathBuf {
        let ext = match req {
            ApiRequest::OsuFile { .. } => "osu",
            ApiRequest::Image { .. } => "img",
            _ => "json",
        };
        self.dir.join(format!("{}.{ext}", req.cache_key()))
    }

    fn read_cache(&self, req: &ApiRequest) -> Option<ApiPayload> {
        let path = self.cache_path(req);
        match req {
            ApiRequest::OsuFile { .. } | ApiRequest::Image { .. } => std::fs::read(&path).ok().map(|b| ApiPayload::Bytes(Arc::new(b))),
            _ => {
                let env: CacheEnvelope = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
                // Negative results are cached for a day so missing maps aren't re-requested constantly.
                let ttl = if env.not_found { DAY } else { req.ttl() };
                if now().saturating_sub(env.fetched_at) > ttl {
                    return None;
                }
                Some(if env.not_found { ApiPayload::NotFound } else { ApiPayload::Json(env.json?) })
            }
        }
    }

    fn write_cache(&self, req: &ApiRequest, payload: &ApiPayload) {
        let path = self.cache_path(req);
        let result = match (req, payload) {
            (ApiRequest::OsuFile { .. } | ApiRequest::Image { .. }, ApiPayload::Bytes(b)) => std::fs::write(&path, b.as_slice()),
            (_, ApiPayload::Json(j)) => {
                std::fs::write(&path, serde_json::to_string(&CacheEnvelope { fetched_at: now(), not_found: false, json: Some(j.clone()) }).unwrap_or_default())
            }
            (_, ApiPayload::NotFound) if req.needs_token() => {
                std::fs::write(&path, serde_json::to_string(&CacheEnvelope { fetched_at: now(), not_found: true, json: None }).unwrap_or_default())
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            log::warn!("api cache write failed: {e}");
        }
    }

    fn handle(&mut self, req: ApiRequest) -> ApiResponse {
        if req == ApiRequest::TestConnection {
            self.auth_failed = false;
            self.token = None;
            self.backoff_until = None;
            let _ = std::fs::remove_file(self.dir.join("token.json"));
            let payload = match self.token() {
                Ok(_) => ApiPayload::Json(serde_json::Value::Null),
                Err(e) => ApiPayload::Error(format!("{e:#}")),
            };
            return ApiResponse { request: req, payload, from_cache: false };
        }
        if let Some(payload) = self.read_cache(&req) {
            self.stats.cache_hits.fetch_add(1, Ordering::Relaxed);
            return ApiResponse { request: req, payload, from_cache: true };
        }
        let payload = match self.fetch(&req) {
            Ok(p) => {
                self.failures = 0;
                self.write_cache(&req, &p);
                p
            }
            Err(e) => {
                log::warn!("api request failed: {e:#}");
                ApiPayload::Error(format!("{e:#}"))
            }
        };
        ApiResponse { request: req, payload, from_cache: false }
    }

    /// Blocks until another request is allowed by our self-imposed limits.
    fn throttle(&mut self) -> Result<()> {
        if let Some(until) = self.backoff_until {
            if Instant::now() < until {
                bail!("API temporarily paused after errors (backing off)");
            }
            self.backoff_until = None;
        }
        loop {
            let now = Instant::now();
            while self.history.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
                self.history.pop_front();
            }
            let wait_interval = self.last.map(|l| MIN_INTERVAL.saturating_sub(now.duration_since(l))).unwrap_or_default();
            let wait_window = if self.history.len() >= MAX_PER_MINUTE {
                Duration::from_secs(60).saturating_sub(now.duration_since(*self.history.front().unwrap()))
            } else {
                Duration::ZERO
            };
            let wait = wait_interval.max(wait_window);
            if wait.is_zero() {
                break;
            }
            std::thread::sleep(wait);
        }
        let now = Instant::now();
        self.last = Some(now);
        self.history.push_back(now);
        self.stats.network_requests.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn register_failure(&mut self, reason: &str) {
        self.failures += 1;
        // Exponential backoff: 5s, 10s, 20s ... capped at 10 minutes.
        let secs = (5u64 << (self.failures - 1).min(7)).min(600);
        self.backoff_until = Some(Instant::now() + Duration::from_secs(secs));
        *self.stats.status.lock() = ApiStatus::Backoff(format!("{reason}; retrying after {secs}s"));
    }

    fn token(&mut self) -> Result<String> {
        if let Some(t) = &self.token
            && t.expires_at > now() + 60 {
                return Ok(t.access_token.clone());
            }
        if self.auth_failed {
            bail!("authentication failed earlier; fix the credentials and press Test connection");
        }
        let Some((id, secret, _)) = credentials() else {
            *self.stats.status.lock() = ApiStatus::NoCredentials;
            bail!("no API credentials");
        };
        self.throttle()?;
        let mut resp = self
            .agent
            .post(TOKEN_URL)
            .header("Accept", "application/json")
            .send_form([("client_id", id.trim()), ("client_secret", secret.trim()), ("grant_type", "client_credentials"), ("scope", "public")])
            .context("token request")?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        if status != 200 {
            if status == 400 || status == 401 {
                self.auth_failed = true;
                *self.stats.status.lock() = ApiStatus::AuthFailed(format!("HTTP {status}"));
            } else {
                self.register_failure(&format!("token HTTP {status}"));
            }
            bail!("token request failed with HTTP {status}");
        }
        #[derive(Deserialize)]
        struct TokenResponse {
            access_token: String,
            expires_in: u64,
        }
        let t: TokenResponse = serde_json::from_str(&body).context("token response")?;
        let cached = CachedToken { access_token: t.access_token.clone(), expires_at: now() + t.expires_in };
        if let Err(e) = write_private(&self.dir.join("token.json"), serde_json::to_string(&cached).unwrap_or_default().as_bytes()) {
            log::warn!("could not cache the API token: {e}");
        }
        self.token = Some(cached);
        *self.stats.status.lock() = ApiStatus::Ready;
        Ok(t.access_token)
    }

    fn fetch(&mut self, req: &ApiRequest) -> Result<ApiPayload> {
        let token = if req.needs_token() { Some(self.token()?) } else { None };
        self.throttle()?;
        let auth = token.map(|t| format!("Bearer {t}"));
        let mut resp = match req {
            ApiRequest::BeatmapByChecksum(md5) => {
                self.agent.get(format!("{API_BASE}/beatmaps/lookup?checksum={}", sanitize(md5))).header("Authorization", auth.as_deref().unwrap()).call()?
            }
            ApiRequest::User { id, name } => {
                let who = match id {
                    Some(id) => id.to_string(),
                    None => format!("@{}", url_encode(name)),
                };
                self.agent.get(format!("{API_BASE}/users/{who}/osu")).header("Authorization", auth.as_deref().unwrap()).call()?
            }
            ApiRequest::Attributes { beatmap_id, mods } => self
                .agent
                .post(format!("{API_BASE}/beatmaps/{beatmap_id}/attributes"))
                .header("Authorization", auth.as_deref().unwrap())
                .header("Content-Type", "application/json")
                .send(serde_json::json!({ "mods": mods, "ruleset": "osu" }).to_string())?,
            ApiRequest::OsuFile { beatmap_id, .. } => self.agent.get(format!("https://osu.ppy.sh/osu/{beatmap_id}")).call()?,
            ApiRequest::UserBeatmapScores { beatmap_id, user_id } => self
                .agent
                .get(format!("{API_BASE}/beatmaps/{beatmap_id}/scores/users/{user_id}/all?ruleset=osu"))
                .header("Authorization", auth.as_deref().unwrap())
                .header("x-api-version", "20240529")
                .call()?,
            ApiRequest::TestConnection => bail!("handled separately"),
            ApiRequest::Image { url, .. } => {
                if !(url.starts_with("https://assets.ppy.sh/") || url.starts_with("https://a.ppy.sh/") || url.starts_with("https://osu.ppy.sh/")) {
                    bail!("refusing to download image from unexpected host");
                }
                self.agent.get(url).call()?
            }
        };
        let status = resp.status().as_u16();
        match status {
            200 => {}
            404 => return Ok(ApiPayload::NotFound),
            401 => {
                self.token = None;
                bail!("unauthorised (token expired?)");
            }
            429 => {
                self.register_failure("rate limited (HTTP 429)");
                bail!("rate limited");
            }
            s if s >= 500 => {
                self.register_failure(&format!("server error {s}"));
                bail!("server error {s}");
            }
            s => bail!("unexpected HTTP {s}"),
        }
        match req {
            ApiRequest::OsuFile { md5, .. } => {
                let bytes = resp.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec()?;
                let actual = crate::osu::beatmap::Beatmap::md5_of(&bytes);
                if !actual.eq_ignore_ascii_case(md5) {
                    return Err(anyhow!("downloaded .osu does not match the replay (md5 {actual}); the beatmap was probably updated"));
                }
                Ok(ApiPayload::Bytes(Arc::new(bytes)))
            }
            ApiRequest::Image { .. } => Ok(ApiPayload::Bytes(Arc::new(resp.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec()?))),
            _ => {
                let text = resp.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string()?;
                Ok(ApiPayload::Json(serde_json::from_str(&text).context("invalid JSON from API")?))
            }
        }
    }
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Beatmap metadata returned by `/beatmaps/lookup`.
#[derive(Clone, Debug, Default)]
pub struct OnlineBeatmap {
    pub id: i64,
    pub beatmapset_id: i64,
    pub star_rating: f64,
    pub status: String,
    pub bpm: f64,
    pub max_combo: Option<u32>,
    pub cover_url: Option<String>,
    pub card_url: Option<String>,
    pub title: String,
    pub artist: String,
    pub creator: String,
    pub version: String,
    pub playcount: u64,
    pub passcount: u64,
}

impl OnlineBeatmap {
    pub fn from_json(j: &serde_json::Value) -> Option<Self> {
        let set = j.get("beatmapset");
        let s = |v: Option<&serde_json::Value>, k: &str| v.and_then(|v| v.get(k)).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        Some(Self {
            id: j.get("id")?.as_i64()?,
            beatmapset_id: j.get("beatmapset_id").and_then(|v| v.as_i64()).unwrap_or(0),
            star_rating: j.get("difficulty_rating").and_then(|v| v.as_f64()).unwrap_or(0.0),
            status: j.get("status").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            bpm: j.get("bpm").and_then(|v| v.as_f64()).unwrap_or(0.0),
            max_combo: j.get("max_combo").and_then(|v| v.as_u64()).map(|v| v as u32),
            cover_url: set.and_then(|s| s.get("covers")).and_then(|c| c.get("cover@2x").or(c.get("cover"))).and_then(|v| v.as_str()).map(String::from),
            card_url: set.and_then(|s| s.get("covers")).and_then(|c| c.get("card@2x").or(c.get("card"))).and_then(|v| v.as_str()).map(String::from),
            title: s(set, "title"),
            artist: s(set, "artist"),
            creator: s(set, "creator"),
            version: j.get("version").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            playcount: j.get("playcount").and_then(|v| v.as_u64()).unwrap_or(0),
            passcount: j.get("passcount").and_then(|v| v.as_u64()).unwrap_or(0),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct OnlineUser {
    pub id: i64,
    pub username: String,
    pub country_code: String,
    pub avatar_url: Option<String>,
    pub global_rank: Option<u64>,
    pub country_rank: Option<u64>,
    pub pp: f64,
    pub accuracy: f64,
    pub play_count: u64,
}

impl OnlineUser {
    pub fn from_json(j: &serde_json::Value) -> Option<Self> {
        let st = j.get("statistics");
        Some(Self {
            id: j.get("id")?.as_i64()?,
            username: j.get("username").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            country_code: j.get("country_code").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            avatar_url: j.get("avatar_url").and_then(|v| v.as_str()).map(String::from),
            global_rank: st.and_then(|s| s.get("global_rank")).and_then(|v| v.as_u64()),
            country_rank: st.and_then(|s| s.get("country_rank")).and_then(|v| v.as_u64()),
            pp: st.and_then(|s| s.get("pp")).and_then(|v| v.as_f64()).unwrap_or(0.0),
            accuracy: st.and_then(|s| s.get("hit_accuracy")).and_then(|v| v.as_f64()).unwrap_or(0.0),
            play_count: st.and_then(|s| s.get("play_count")).and_then(|v| v.as_u64()).unwrap_or(0),
        })
    }
}

/// Difficulty attributes from `/beatmaps/{id}/attributes`.
#[derive(Clone, Debug, Default)]
pub struct OnlineAttributes {
    pub star_rating: f64,
    pub max_combo: Option<u32>,
    pub aim: Option<f64>,
    pub speed: Option<f64>,
}

impl OnlineAttributes {
    pub fn from_json(j: &serde_json::Value) -> Option<Self> {
        let a = j.get("attributes")?;
        Some(Self {
            star_rating: a.get("star_rating").and_then(|v| v.as_f64()).unwrap_or(0.0),
            max_combo: a.get("max_combo").and_then(|v| v.as_u64()).map(|v| v as u32),
            aim: a.get("aim_difficulty").and_then(|v| v.as_f64()),
            speed: a.get("speed_difficulty").and_then(|v| v.as_f64()),
        })
    }
}
