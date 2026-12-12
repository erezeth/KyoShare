use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

// ---------- security (port of src/security.js) ----------

fn is_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}')
}
fn is_zero_width(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}')
}
fn nfc(s: &str) -> String {
    s.nfc().collect()
}
fn slice_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub fn sanitize_name(value: &str, max_length: usize) -> String {
    let s: String = nfc(value)
        .chars()
        .filter(|c| !is_control(*c) && !is_zero_width(*c) && *c != '<' && *c != '>')
        .collect();
    let s = s.replace(['\r', '\n', '\t'], " ");
    let mut out = String::new();
    let mut last_space = true; // trims leading whitespace too
    for c in s.chars() {
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
    }
    slice_chars(out.trim(), max_length)
}

pub fn sanitize_text(value: &str, max_length: usize) -> String {
    let s = nfc(value).replace("\r\n", "\n").replace('\r', "\n");
    let s: String = s
        .chars()
        .filter(|c| *c != '\0' && !matches!(c, '\u{1}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'))
        .collect();
    slice_chars(s.trim(), max_length)
}

pub fn sanitize_file_name(value: &str, max_length: usize) -> String {
    let s: String = nfc(value).chars().filter(|c| !is_control(*c)).collect();
    let s = s.replace('\\', "/");
    let base = s.rsplit('/').next().unwrap_or("");
    let base: String = base
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let base = base.trim();
    let base = if base.is_empty() { "file" } else { base };
    slice_chars(base, max_length)
}

pub fn sanitize_id(value: &str, max_length: usize) -> String {
    let s: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    slice_chars(&s, max_length)
}

pub fn is_valid_file_id(value: &str) -> bool {
    (4..=32).contains(&value.len())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn normalize_mime(value: &str) -> String {
    let mime = slice_chars(&value.trim().to_lowercase(), 100);
    let valid = match mime.split_once('/') {
        Some((a, b)) => {
            let ok = |p: &str| {
                !p.is_empty()
                    && p.chars().enumerate().all(|(i, c)| {
                        c.is_ascii_alphanumeric()
                            || (!matches!(c, '/' | ' ' | ';' | ',')
                                && (i > 0 || c.is_ascii_alphanumeric()))
                            && matches!(c, 'a'..='z' | '0'..='9' | '!' | '#' | '$' | '&' | '^' | '_' | '.' | '+' | '-')
                    })
            };
            ok(a) && ok(b)
        }
        None => false,
    };
    if valid {
        mime
    } else {
        "application/octet-stream".into()
    }
}

pub fn safe_token_equal(provided: &str, expected: &str) -> bool {
    let a = Sha256::digest(provided.as_bytes());
    let b = Sha256::digest(expected.as_bytes());
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

pub struct TokenBucket {
    capacity: f64,
    refill_per_second: f64,
    tokens: f64,
    updated_at: Instant,
}

impl TokenBucket {
    pub fn new(capacity: f64, refill_per_second: f64) -> Self {
        Self {
            capacity,
            refill_per_second,
            tokens: capacity,
            updated_at: Instant::now(),
        }
    }
    /// Returns (allowed, retry_after_ms).
    pub fn consume(&mut self, cost: f64) -> (bool, u64) {
        let elapsed = self.updated_at.elapsed().as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.refill_per_second).min(self.capacity);
        self.updated_at = Instant::now();
        if self.tokens >= cost {
            self.tokens -= cost;
            (true, 0)
        } else {
            let missing = cost - self.tokens;
            let ms = if self.refill_per_second > 0.0 {
                ((missing / self.refill_per_second) * 1000.0)
                    .ceil()
                    .max(1.0) as u64
            } else {
                60000
            };
            (false, ms)
        }
    }
}

pub struct FixedWindowLimiter {
    limit: usize,
    window_ms: u64,
    entries: HashMap<String, (u64, usize)>, // key -> (window_start_ms, count)
}

impl FixedWindowLimiter {
    pub fn new(limit: usize, window_ms: u64) -> Self {
        Self {
            limit,
            window_ms,
            entries: HashMap::new(),
        }
    }
    pub fn take(&mut self, key: &str) -> bool {
        let now = now_ms();
        if self.entries.len() > 10_000 {
            self.entries
                .retain(|_, (start, _)| now.saturating_sub(*start) < self.window_ms);
        }
        let e = self.entries.entry(key.to_string()).or_insert((now, 0));
        if now.saturating_sub(e.0) >= self.window_ms {
            *e = (now, 0);
        }
        if e.1 + 1 > self.limit {
            return false;
        }
        e.1 += 1;
        true
    }
}

/// Dark-module matrix (row-major) for `data`, used by the GUI QR painter.
/// Quiet zone is the caller's job (standard: 4 modules).
pub fn qr_dark_cells(data: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let w = code.width();
    let cells = code
        .to_colors()
        .iter()
        .map(|c| *c == qrcode::Color::Dark)
        .collect();
    Some((w, cells))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------- protocol (port of src/protocol.js) ----------

pub const MAX_NAME_LEN: usize = 20;
pub const MAX_CHAT_LEN: usize = 2000;
pub const MAX_FILE_SIZE: u64 = 100 * 1024 * 1024;

type PErr = (String, String);
fn perr(code: &str, msg: &str) -> PErr {
    (code.to_string(), msg.to_string())
}

fn allowed_keys(ty: &str) -> Option<&'static [&'static str]> {
    Some(match ty {
        "auth" => &["type", "token"],
        "hello" => &["type", "clientId", "name"],
        "guest" => &["type", "clientId"],
        "ping" => &["type"],
        "chat" => &["type", "text", "target", "targets"],
        "file-start" => &[
            "type", "fileId", "name", "mime", "size", "target", "targets", "offset",
        ],
        "file-end" | "file-cancel" => &["type", "fileId"],
        _ => return None,
    })
}

fn scalar_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn optional_targets(raw: &Map<String, Value>) -> Result<Vec<String>, PErr> {
    let mut values: Vec<Value> = vec![];
    if let Some(t) = raw.get("target") {
        if !t.is_null() && t.as_str() != Some("") {
            values.push(t.clone());
        }
    }
    if let Some(ts) = raw.get("targets") {
        let Some(arr) = ts.as_array() else {
            return Err(perr("INVALID_TARGET", "targets must be an array"));
        };
        if arr.len() > 100 {
            return Err(perr(
                "INVALID_TARGET",
                "targets contains too many recipients",
            ));
        }
        values.extend(arr.iter().cloned());
    }
    let mut out: Vec<String> = vec![];
    for v in &values {
        let t = sanitize_id(&scalar_string(v), 64);
        if t.is_empty() {
            return Err(perr("INVALID_TARGET", "target is invalid"));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    Ok(out)
}

fn optional_client_id(raw: &Map<String, Value>) -> Result<String, PErr> {
    match raw.get("clientId") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(v) => {
            if v.as_str() == Some("") {
                Ok(String::new())
            } else if v.is_string() {
                Ok(sanitize_id(v.as_str().unwrap(), 64))
            } else {
                Err(perr("INVALID_CLIENT_ID", "clientId must be a string"))
            }
        }
    }
}

fn require_file_id(v: Option<&Value>) -> Result<String, PErr> {
    match v.and_then(|x| x.as_str()) {
        Some(s) if is_valid_file_id(s) => Ok(s.to_string()),
        _ => Err(perr(
            "INVALID_FILE_ID",
            "fileId must be 4-32 alphanumeric characters",
        )),
    }
}

/// Returns normalized message object, or (code, message). Mirrors validateClientMessage.
pub fn validate_client_message(raw: &Value) -> Result<Value, PErr> {
    let Some(obj) = raw.as_object() else {
        return Err(perr("INVALID_MESSAGE", "Message must be a JSON object"));
    };
    let Some(ty) = obj
        .get("type")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty())
    else {
        return Err(perr("INVALID_TYPE", "Message type is required"));
    };
    let Some(allowed) = allowed_keys(ty) else {
        return Err(perr(
            "UNKNOWN_TYPE",
            &format!("Unknown message type \"{ty}\""),
        ));
    };
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(perr(
                "UNKNOWN_FIELD",
                &format!("Field \"{k}\" is not allowed for this message"),
            ));
        }
    }
    let mut out = Map::new();
    out.insert("type".into(), json!(ty));
    match ty {
        "auth" => {
            let tok = obj.get("token").and_then(|t| t.as_str());
            match tok {
                Some(t) if t.len() <= 512 => {
                    out.insert("token".into(), json!(t));
                }
                _ => {
                    return Err(perr(
                        "INVALID_TOKEN",
                        "token must be a string of at most 512 characters",
                    ))
                }
            }
        }
        "hello" => {
            let name_raw = obj.get("name");
            if let Some(n) = name_raw {
                if !n.is_null() && !n.is_string() {
                    return Err(perr("INVALID_NAME", "name must be a string or null"));
                }
            }
            let name = match name_raw.and_then(|n| n.as_str()) {
                Some(s) if !s.is_empty() => sanitize_name(s, MAX_NAME_LEN),
                _ => String::new(),
            };
            out.insert(
                "name".into(),
                if name.is_empty() {
                    Value::Null
                } else {
                    json!(name)
                },
            );
            out.insert("clientId".into(), json!(optional_client_id(obj)?));
        }
        "guest" => {
            out.insert("clientId".into(), json!(optional_client_id(obj)?));
        }
        "ping" => {}
        "chat" => {
            let Some(text) = obj.get("text").and_then(|t| t.as_str()) else {
                return Err(perr("INVALID_TEXT", "text must be a string"));
            };
            let text = sanitize_text(text, MAX_CHAT_LEN);
            if text.is_empty() {
                return Err(perr("EMPTY_MESSAGE", "chat text is empty"));
            }
            out.insert("text".into(), json!(text));
            out.insert("targets".into(), json!(optional_targets(obj)?));
        }
        "file-start" => {
            let file_id = require_file_id(obj.get("fileId"))?;
            let Some(name_raw) = obj
                .get("name")
                .and_then(|n| n.as_str())
                .filter(|n| !n.trim().is_empty())
            else {
                return Err(perr("INVALID_FILE_NAME", "file name is required"));
            };
            let name = sanitize_file_name(name_raw, 120);
            if name.is_empty() {
                return Err(perr("INVALID_FILE_NAME", "file name is invalid"));
            }
            let size = obj.get("size").and_then(|s| s.as_u64());
            let (Some(size), true) = (size, obj.get("size").map(|s| s.is_u64()).unwrap_or(false))
            else {
                return Err(perr(
                    "INVALID_FILE_SIZE",
                    &format!("file size must be between 0 and {MAX_FILE_SIZE} bytes"),
                ));
            };
            if size > MAX_FILE_SIZE {
                return Err(perr(
                    "INVALID_FILE_SIZE",
                    &format!("file size must be between 0 and {MAX_FILE_SIZE} bytes"),
                ));
            }
            let offset = match obj.get("offset") {
                None => 0,
                Some(o) => match o.as_u64().filter(|_| o.is_u64()) {
                    Some(v) if v <= size => v,
                    _ => {
                        return Err(perr(
                            "INVALID_OFFSET",
                            "offset must be within the declared file size",
                        ))
                    }
                },
            };
            out.insert("fileId".into(), json!(file_id));
            out.insert("name".into(), json!(name));
            out.insert(
                "mime".into(),
                json!(normalize_mime(
                    obj.get("mime").and_then(|m| m.as_str()).unwrap_or("")
                )),
            );
            out.insert("size".into(), json!(size));
            out.insert("offset".into(), json!(offset));
            out.insert("targets".into(), json!(optional_targets(obj)?));
        }
        "file-end" | "file-cancel" => {
            out.insert("fileId".into(), json!(require_file_id(obj.get("fileId"))?));
        }
        _ => unreachable!(),
    }
    Ok(Value::Object(out))
}

// ---------- state (port of src/state.js, transport-free part) ----------

pub const MAX_CLIENTS: usize = 100;

#[derive(Default)]
pub struct Registry {
    order: Vec<String>,
    names: HashMap<String, Option<String>>,
    remembered: HashMap<String, String>,
}

impl Registry {
    pub fn new() -> Self {
        Self {
            order: vec![],
            names: HashMap::new(),
            remembered: HashMap::new(),
        }
    }
    pub fn try_add(&mut self) -> Option<String> {
        if self.names.len() >= MAX_CLIENTS {
            return None;
        }
        let id = loop {
            let cand = random_hex(6);
            if !self.names.contains_key(&cand) {
                break cand;
            }
        };
        self.order.push(id.clone());
        self.names.insert(id.clone(), None);
        Some(id)
    }
    pub fn size(&self) -> usize {
        self.names.len()
    }
    pub fn remove(&mut self, id: &str) {
        self.names.remove(id);
        self.order.retain(|x| x != id);
    }
    pub fn set_name(&mut self, id: &str, name: &str) {
        if let Some(n) = self.names.get_mut(id) {
            *n = Some(name.to_string());
        }
    }
    pub fn name_of(&self, id: &str) -> Option<String> {
        self.names.get(id).cloned().flatten()
    }
    pub fn list_users(&self) -> Vec<Value> {
        self.order
            .iter()
            .filter_map(|id| {
                self.names
                    .get(id)
                    .cloned()
                    .flatten()
                    .map(|name| json!({"id": id, "name": name}))
            })
            .collect()
    }
    pub fn recipients_for(
        &self,
        target_ids: &[String],
        except_id: Option<&str>,
    ) -> Result<Vec<String>, PErr> {
        if target_ids.is_empty() {
            return Ok(self
                .order
                .iter()
                .filter(|id| {
                    Some(id.as_str()) != except_id
                        && self.names.get(*id).is_some_and(|n| n.is_some())
                })
                .cloned()
                .collect());
        }
        let mut out = vec![];
        for tid in target_ids {
            let ok =
                self.names.get(tid).is_some_and(|n| n.is_some()) && Some(tid.as_str()) != except_id;
            if !ok {
                return Err(perr(
                    "TARGET_NOT_FOUND",
                    &format!("Recipient \"{tid}\" is not online"),
                ));
            }
            out.push(tid.clone());
        }
        Ok(out)
    }
    pub fn remember_name(&mut self, client_id: &str, name: &str) {
        if client_id.is_empty() || name.is_empty() {
            return;
        }
        self.remembered
            .insert(client_id.to_string(), name.to_string());
        while self.remembered.len() > 1000 {
            // evict arbitrary oldest-ish (HashMap has no order) — shortcut: session-scale map
            let k = self.remembered.keys().next().unwrap().clone();
            self.remembered.remove(&k);
        }
    }
    pub fn name_for_client_id(&self, client_id: &str) -> Option<String> {
        self.remembered.get(client_id).cloned()
    }
    pub fn next_guest_name(&self) -> String {
        let mut used: HashSet<u64> = HashSet::new();
        for n in self.names.values().flatten() {
            if let Some(rest) = n.strip_prefix("user-") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(v) = rest.parse::<u64>() {
                        used.insert(v);
                    }
                }
            }
        }
        let mut i = 1;
        while used.contains(&i) {
            i += 1;
        }
        format!("user-{i}")
    }
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------- transfers (port of src/transfers.js) ----------

pub const MAX_ACTIVE_TRANSFERS: usize = 3;
pub const TRANSFER_IDLE_TIMEOUT_MS: u64 = 60_000;

#[derive(Clone, Debug)]
pub struct Transfer {
    pub file_id: String,
    pub owner_id: String,
    pub target_ids: HashSet<String>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub received_bytes: u64,
    pub updated_ms: u64,
}

#[derive(Default)]
pub struct Transfers {
    map: HashMap<String, Transfer>,
}

impl Transfers {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }
    pub fn get(&self, file_id: &str) -> Option<&Transfer> {
        self.map.get(file_id)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        file_id: &str,
        owner_id: &str,
        target_ids: &[String],
        name: &str,
        mime: &str,
        size: u64,
        offset: u64,
    ) -> Result<Transfer, PErr> {
        if let Some(ex) = self.map.get(file_id) {
            if ex.owner_id != owner_id {
                return Err(perr(
                    "DUPLICATE_FILE_ID",
                    "A transfer with this fileId already exists",
                ));
            }
            if ex.size != size || ex.name != name || ex.received_bytes != offset {
                return Err(perr(
                    "RESUME_MISMATCH",
                    "The partial transfer does not match this file",
                ));
            }
            let mut ex = ex.clone();
            ex.updated_ms = now_ms();
            self.map.insert(file_id.to_string(), ex.clone());
            return Ok(ex);
        }
        if offset != 0 {
            return Err(perr(
                "RESUME_UNKNOWN",
                "There is no partial transfer to resume",
            ));
        }
        let active = self.map.values().filter(|t| t.owner_id == owner_id).count();
        if active >= MAX_ACTIVE_TRANSFERS {
            return Err(perr(
                "TOO_MANY_TRANSFERS",
                "At most 3 active transfers are allowed",
            ));
        }
        let tr = Transfer {
            file_id: file_id.to_string(),
            owner_id: owner_id.to_string(),
            target_ids: target_ids.iter().cloned().collect(),
            name: name.to_string(),
            mime: mime.to_string(),
            size,
            received_bytes: 0,
            updated_ms: now_ms(),
        };
        self.map.insert(file_id.to_string(), tr.clone());
        Ok(tr)
    }
    pub fn assert_owner(&self, file_id: &str, owner_id: &str) -> Result<Transfer, PErr> {
        let Some(tr) = self.map.get(file_id) else {
            return Err(perr("UNKNOWN_TRANSFER", "Unknown or expired file transfer"));
        };
        if tr.owner_id != owner_id {
            return Err(perr(
                "TRANSFER_FORBIDDEN",
                "This file transfer belongs to another client",
            ));
        }
        Ok(tr.clone())
    }
    pub fn add_bytes(&mut self, file_id: &str, bytes: u64) -> Result<(), PErr> {
        let Some(tr) = self.map.get_mut(file_id) else {
            return Err(perr("UNKNOWN_TRANSFER", "Unknown or expired file transfer"));
        };
        if bytes == 0 {
            return Err(perr(
                "INVALID_CHUNK",
                "Chunk must contain at least one byte",
            ));
        }
        if tr.received_bytes + bytes > tr.size {
            return Err(perr("FILE_TOO_LARGE", "Received more data than declared"));
        }
        tr.received_bytes += bytes;
        tr.updated_ms = now_ms();
        Ok(())
    }
    pub fn finish(&mut self, file_id: &str, owner_id: &str) -> Result<Transfer, PErr> {
        let tr = self.map.get(file_id).cloned();
        let Some(tr) = tr else {
            return Err(perr("UNKNOWN_TRANSFER", "Unknown or expired file transfer"));
        };
        if tr.owner_id != owner_id {
            return Err(perr(
                "TRANSFER_FORBIDDEN",
                "This file transfer belongs to another client",
            ));
        }
        if tr.received_bytes != tr.size {
            return Err(perr(
                "INCOMPLETE_FILE",
                &format!("Received {} of {} bytes", tr.received_bytes, tr.size),
            ));
        }
        self.map.remove(file_id);
        Ok(tr)
    }
    pub fn cancel(&mut self, file_id: &str) -> Result<Transfer, PErr> {
        self.map
            .remove(file_id)
            .ok_or_else(|| perr("UNKNOWN_TRANSFER", "Unknown or expired file transfer"))
    }
    pub fn cancel_by_owner(&mut self, owner_id: &str) -> Vec<Transfer> {
        let keys: Vec<String> = self
            .map
            .values()
            .filter(|t| t.owner_id == owner_id)
            .map(|t| t.file_id.clone())
            .collect();
        keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }
    /// Returns exhausted transfers (no recipients left).
    pub fn remove_target(&mut self, target_id: &str) -> Vec<Transfer> {
        let keys: Vec<String> = self
            .map
            .iter()
            .filter(|(_, t)| t.target_ids.contains(target_id))
            .map(|(k, _)| k.clone())
            .collect();
        let mut out = vec![];
        for k in keys {
            let exhausted = {
                let tr = self.map.get_mut(&k).unwrap();
                tr.target_ids.remove(target_id);
                tr.target_ids.is_empty()
            };
            if exhausted {
                out.push(self.map.remove(&k).unwrap());
            }
        }
        out
    }
    pub fn sweep(&mut self) -> Vec<Transfer> {
        let now = now_ms();
        let keys: Vec<String> = self
            .map
            .values()
            .filter(|t| now.saturating_sub(t.updated_ms) > TRANSFER_IDLE_TIMEOUT_MS)
            .map(|t| t.file_id.clone())
            .collect();
        keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }
}

// ---------- HTTP + WebSocket server (port of src/routes.js + src/websocket.js) ----------

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message as WsMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

const INDEX_HTML: &str = include_str!("../public/index.html");
const APP_JS: &str = include_str!("../public/app.js");
const ICON_PNG: &[u8] = include_bytes!("../public/icon.png");
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const WS_MAX_PAYLOAD: usize = 64 * 1024;

#[derive(Default, Clone)]
pub struct ServerStatus {
    pub running: bool,
    pub clients: usize,
    pub url: String,
    pub token: String,
    pub error: String,
    pub run_id: u64,
    pub join_code: String,
}

struct Inner {
    token: String,
    // shortcut: 4-digit join code accepted instead of the full token (typed by hand
    // on phones opened by IP). It rotates every serve() run and auth attempts are
    // rate-limited (30/min/IP). Upgrade = code expiry + a separate stricter limit.
    join_code: String,
    registry: StdMutex<Registry>,
    senders: StdMutex<HashMap<String, mpsc::UnboundedSender<WsMsg>>>,
    authorized: StdMutex<HashSet<String>>,
    transfers: StdMutex<Transfers>,
    auth_limiter: StdMutex<FixedWindowLimiter>,
    qr_limiter: StdMutex<FixedWindowLimiter>,
    status: Arc<StdMutex<ServerStatus>>,
}

fn security_headers(resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, CSP.parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    h.insert(
        "Cross-Origin-Resource-Policy",
        "same-origin".parse().unwrap(),
    );
    h.insert(
        "Permissions-Policy",
        "camera=(), microphone=(), geolocation=()".parse().unwrap(),
    );
}

fn text_resp(status: StatusCode, ct: &str, body: impl Into<Vec<u8>>, cache: &str) -> Response {
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, ct.parse().unwrap());
    h.insert(header::CACHE_CONTROL, cache.parse().unwrap());
    let mut r = (status, h, body.into()).into_response();
    security_headers(&mut r);
    r
}

fn json_resp(status: StatusCode, v: Value) -> Response {
    let mut r = (status, axum::Json(v)).into_response();
    security_headers(&mut r);
    r
}

// shortcut: plain HTTP/WS only, no TLS — upgrade = rustls listener + TLS_KEY/TLS_CERT env (see spec).
pub async fn serve(
    listener: TcpListener,
    token: String,
    status: Arc<StdMutex<ServerStatus>>,
    mut shutdown: watch::Receiver<bool>,
    run_id: u64,
) -> Result<(), String> {
    let join_code = {
        use rand::RngCore;
        let mut b = [0u8; 2];
        rand::rng().fill_bytes(&mut b);
        format!("{:04}", u16::from_be_bytes(b) % 10_000)
    };
    let join_code_status = join_code.clone();
    let inner = Arc::new(Inner {
        token,
        join_code,
        registry: StdMutex::new(Registry::new()),
        senders: StdMutex::new(HashMap::new()),
        authorized: StdMutex::new(HashSet::new()),
        transfers: StdMutex::new(Transfers::new()),
        auth_limiter: StdMutex::new(FixedWindowLimiter::new(30, 60_000)),
        qr_limiter: StdMutex::new(FixedWindowLimiter::new(30, 60_000)),
        status: status.clone(),
    });

    // Idle-transfer sweep (src/websocket.js sweep interval).
    {
        let inner = inner.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
            tick.tick().await;
            loop {
                tick.tick().await;
                let expired = inner.transfers.lock().unwrap().sweep();
                for tr in expired {
                    notify_targets(
                        &inner,
                        &tr,
                        json!({"type":"file-cancel","fileId":tr.file_id,"fromId":tr.owner_id,"reason":"timeout"}),
                    );
                    send_to(
                        &inner,
                        &tr.owner_id,
                        WsMsg::Text(
                            error_text(
                                "TRANSFER_TIMEOUT",
                                "File transfer expired while idle",
                                Some(&tr.file_id),
                                None,
                            )
                            .into(),
                        ),
                    );
                }
            }
        });
    }

    let app = Router::new()
        .route("/", get(root))
        .route("/index.html", get(html_page))
        .route("/app.js", get(app_js))
        .route("/icon.png", get(icon))
        .route("/healthz", get(healthz))
        .route("/qr", get(qr))
        .with_state(inner.clone());

    // On shutdown, close WS clients (1001) so graceful HTTP shutdown can finish.
    {
        let inner = inner.clone();
        let mut sd = shutdown.clone();
        tokio::spawn(async move {
            let _ = sd.changed().await;
            let txs: Vec<_> = inner.senders.lock().unwrap().values().cloned().collect();
            for tx in txs {
                let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                    code: 1001,
                    reason: "Server is shutting down".into(),
                })));
            }
        });
    }

    {
        let mut st = status.lock().unwrap();
        if st.run_id == run_id {
            st.running = true;
            st.join_code = join_code_status;
        }
    }
    let res = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        if !*shutdown.borrow() {
            let _ = shutdown.changed().await;
        }
    })
    .await
    .map_err(|e| e.to_string());
    {
        let mut st = status.lock().unwrap();
        if st.run_id == run_id {
            st.running = false;
            if let Err(e) = &res {
                st.error = e.clone();
            }
        }
    }
    res
}

async fn html_page() -> Response {
    text_resp(
        StatusCode::OK,
        "text/html; charset=utf-8",
        INDEX_HTML.as_bytes().to_vec(),
        "no-cache",
    )
}
async fn app_js() -> Response {
    text_resp(
        StatusCode::OK,
        "text/javascript; charset=utf-8",
        APP_JS.as_bytes().to_vec(),
        "no-cache",
    )
}
async fn icon() -> Response {
    text_resp(
        StatusCode::OK,
        "image/png",
        ICON_PNG.to_vec(),
        "max-age=3600",
    )
}

async fn healthz(State(inner): State<Arc<Inner>>) -> Response {
    let clients = inner.registry.lock().unwrap().size();
    json_resp(
        StatusCode::OK,
        json!({"status":"ok","authRequired":true,"clients":clients}),
    )
}

fn extract_token(headers: &HeaderMap, q: &Query<HashMap<String, String>>) -> String {
    if let Some(v) = headers.get("x-access-token") {
        let s = v.to_str().unwrap_or("").trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    if let Some(v) = headers.get(header::AUTHORIZATION) {
        let s = v.to_str().unwrap_or("");
        if s.len() > 7 && s[..7].eq_ignore_ascii_case("Bearer ") {
            return s[7..].trim().to_string();
        }
    }
    q.get("token").cloned().unwrap_or_default()
}

async fn qr(
    State(inner): State<Arc<Inner>>,
    headers: HeaderMap,
    q: Query<HashMap<String, String>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !inner
        .qr_limiter
        .lock()
        .unwrap()
        .take(&addr.ip().to_string())
    {
        let mut r = json_resp(
            StatusCode::TOO_MANY_REQUESTS,
            json!({"error":"rate_limited"}),
        );
        r.headers_mut()
            .insert(header::RETRY_AFTER, "60".parse().unwrap());
        return r;
    }
    let tok = extract_token(&headers, &q);
    if tok.is_empty()
        || (!safe_token_equal(&tok, &inner.token) && !safe_token_equal(&tok, &inner.join_code))
    {
        let mut r = json_resp(
            StatusCode::UNAUTHORIZED,
            json!({"error":"unauthorized","message":"A valid access token is required"}),
        );
        r.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        return r;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| !h.is_empty())
        .unwrap_or("127.0.0.1:3000");
    let url = format!("http://{host}/?token={}", inner.token);
    let code = qrcode::QrCode::new(url.as_bytes());
    match code {
        Ok(c) => {
            let svg = c
                .render()
                .dark_color(qrcode::render::svg::Color("#000000"))
                .light_color(qrcode::render::svg::Color("#ffffff"))
                .build();
            let data = format!("data:image/svg+xml;base64,{}", B64.encode(svg));
            let mut r = json_resp(StatusCode::OK, json!({"url":url,"qr":data}));
            r.headers_mut()
                .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            r
        }
        Err(_) => json_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"qr_generation_failed"}),
        ),
    }
}

async fn root(
    State(inner): State<Arc<Inner>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: axum::extract::Request,
) -> Response {
    let headers = req.headers().clone();
    let is_ws = headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if !is_ws {
        return html_page().await;
    }
    let (mut parts, _body) = req.into_parts();
    let res: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection> =
        <WebSocketUpgrade as axum::extract::FromRequestParts<Arc<Inner>>>::from_request_parts(
            &mut parts, &inner,
        )
        .await;
    let ws = match res {
        Ok(ws) => ws,
        Err(rej) => return rej.into_response(),
    };
    // Origin check: same-host only (shortcut: ALLOWED_ORIGINS/PUBLIC_URL env deferred).
    // Disallowed origins still upgrade, then close 4403 (matches Node ws behavior).
    let origin_ok = match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        None => true,
        Some(origin) => {
            let host = headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let origin_host = origin
                .split("://")
                .nth(1)
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            origin_host.eq_ignore_ascii_case(host)
        }
    };
    ws.max_message_size(WS_MAX_PAYLOAD)
        .max_frame_size(WS_MAX_PAYLOAD)
        .on_upgrade(move |socket| handle_socket(socket, inner, addr.ip().to_string(), origin_ok))
        .into_response()
}

fn error_text(
    code: &str,
    message: &str,
    file_id: Option<&str>,
    retry_after_ms: Option<u64>,
) -> String {
    let mut m = json!({"type":"error","code":code,"message":message});
    if let Some(f) = file_id {
        m["fileId"] = json!(f);
    }
    if let Some(ms) = retry_after_ms {
        m["retryAfterMs"] = json!(ms);
    }
    m.to_string()
}

fn send_to(inner: &Inner, id: &str, msg: WsMsg) -> bool {
    let tx = inner.senders.lock().unwrap().get(id).cloned();
    match tx {
        Some(tx) => tx.send(msg).is_ok(),
        None => false,
    }
}

fn send_json_to(inner: &Inner, id: &str, v: &Value) -> bool {
    send_to(inner, id, WsMsg::Text(v.to_string().into()))
}

fn broadcast_users(inner: &Inner) {
    let users = inner.registry.lock().unwrap().list_users();
    let payload = json!({"type":"users","users":users});
    let ids: Vec<String> = inner.authorized.lock().unwrap().iter().cloned().collect();
    for id in ids {
        send_json_to(inner, &id, &payload);
    }
}

fn notify_targets(inner: &Inner, tr: &Transfer, payload: Value) {
    for tid in &tr.target_ids {
        send_json_to(inner, tid, &payload);
    }
}

async fn handle_socket(socket: WebSocket, inner: Arc<Inner>, ip: String, origin_ok: bool) {
    if !origin_ok {
        let mut socket = socket;
        let _ = socket
            .send(WsMsg::Close(Some(CloseFrame {
                code: 4403,
                reason: "Origin not allowed".into(),
            })))
            .await;
        return;
    }
    let id_opt = { inner.registry.lock().unwrap().try_add() };
    let id = match id_opt {
        Some(id) => id,
        None => {
            let mut socket = socket;
            let _ = socket
                .send(WsMsg::Close(Some(CloseFrame {
                    code: 1013,
                    reason: "Server is full".into(),
                })))
                .await;
            return;
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<WsMsg>();
    inner.senders.lock().unwrap().insert(id.clone(), tx.clone());

    let (mut sink, mut stream) = socket.split();
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    update_status(&inner);
    let mut authorized = false;
    let mut pre_auth = 0usize;
    let mut violations = 0usize;
    let mut chat_bucket = TokenBucket::new(12.0, 2.0);
    let mut file_bucket = TokenBucket::new(4.0 * 1024.0 * 1024.0, 32.0 * 1024.0 * 1024.0);
    let mut msg_bucket = TokenBucket::new(120.0, 40.0);
    let mut last_pong = Instant::now();
    let auth_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(30));
    heartbeat.tick().await; // skip immediate first tick

    let send_err =
        |tx: &mpsc::UnboundedSender<WsMsg>, code: &str, msg: &str, file_id: Option<&str>| {
            let _ = tx.send(WsMsg::Text(error_text(code, msg, file_id, None).into()));
        };

    loop {
        let msg = tokio::select! {
            m = stream.next() => match m {
                Some(Ok(m)) => m,
                _ => break,
            },
            _ = tokio::time::sleep_until(auth_deadline), if !authorized => {
                let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Authentication timed out"}).to_string().into()));
                let _ = tx.send(WsMsg::Close(Some(CloseFrame { code: 4401, reason: "Authentication timed out".into() })));
                break;
            },
            _ = heartbeat.tick() => {
                if last_pong.elapsed() > std::time::Duration::from_secs(60) {
                    break; // terminate unresponsive client (stream dropped by forwarder tx close)
                }
                let _ = tx.send(WsMsg::Ping(Bytes::new()));
                continue;
            }
        };

        match msg {
            WsMsg::Pong(_) => {
                last_pong = Instant::now();
            }
            WsMsg::Ping(p) => {
                let _ = tx.send(WsMsg::Pong(p));
            }
            WsMsg::Close(_) => break,
            WsMsg::Binary(data) => {
                if !authorized {
                    let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Authentication required"}).to_string().into()));
                    let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                        code: 4401,
                        reason: "Authentication required".into(),
                    })));
                    break;
                }
                if !handle_binary(&inner, &id, &data, &mut file_bucket, &send_err, &tx) {
                    // continue loop; errors already reported
                }
            }
            WsMsg::Text(text) => {
                if authorized {
                    let (ok, retry) = msg_bucket.consume(1.0);
                    if !ok {
                        let _ = tx.send(WsMsg::Text(
                            error_text("RATE_LIMITED", "Too many messages", None, Some(retry))
                                .into(),
                        ));
                        continue;
                    }
                } else {
                    pre_auth += 1;
                    if pre_auth > 20 {
                        let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Too many messages before authentication"}).to_string().into()));
                        let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                            code: 4429,
                            reason: "Too many messages before authentication".into(),
                        })));
                        break;
                    }
                }
                let raw: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(_) => {
                        send_err(&tx, "INVALID_JSON", "Message must be valid JSON", None);
                        continue;
                    }
                };
                let message = match validate_client_message(&raw) {
                    Ok(m) => m,
                    Err((code, message)) => {
                        send_err(&tx, &code, &message, None);
                        violations += 1;
                        if violations > 20 {
                            let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                                code: 1008,
                                reason: "Too many invalid messages".into(),
                            })));
                            break;
                        }
                        continue;
                    }
                };
                let ty = message["type"].as_str().unwrap_or("").to_string();

                if !authorized {
                    if ty != "auth" {
                        let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Authentication required"}).to_string().into()));
                        let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                            code: 4401,
                            reason: "Authentication required".into(),
                        })));
                        break;
                    }
                    if !inner.auth_limiter.lock().unwrap().take(&ip) {
                        let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Too many authentication attempts; try again later"}).to_string().into()));
                        let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                            code: 4429,
                            reason: "Too many authentication attempts; try again later".into(),
                        })));
                        break;
                    }
                    let provided = message["token"].as_str().unwrap_or("");
                    if !safe_token_equal(provided, &inner.token)
                        && !safe_token_equal(provided, &inner.join_code)
                    {
                        let _ = tx.send(WsMsg::Text(json!({"type":"auth-error","code":"AUTH_FAILED","message":"Invalid access token"}).to_string().into()));
                        let _ = tx.send(WsMsg::Close(Some(CloseFrame {
                            code: 4401,
                            reason: "Invalid access token".into(),
                        })));
                        break;
                    }
                    authorized = true;
                    inner.authorized.lock().unwrap().insert(id.clone());
                    let _ = tx.send(WsMsg::Text(json!({"type":"auth-ok","authRequired":true,"limits":{"maxFileSize":MAX_FILE_SIZE,"maxChatLength":MAX_CHAT_LEN,"maxNameLength":MAX_NAME_LEN}}).to_string().into()));
                    continue;
                }

                match ty.as_str() {
                    "auth" => {
                        let _ = tx.send(WsMsg::Text(json!({"type":"auth-ok","authRequired":true,"limits":{"maxFileSize":MAX_FILE_SIZE,"maxChatLength":MAX_CHAT_LEN,"maxNameLength":MAX_NAME_LEN}}).to_string().into()));
                    }
                    "hello" => {
                        let client_id = message["clientId"].as_str().unwrap_or("").to_string();
                        let remembered = if client_id.is_empty() {
                            None
                        } else {
                            inner
                                .registry
                                .lock()
                                .unwrap()
                                .name_for_client_id(&client_id)
                        };
                        let name = message["name"]
                            .as_str()
                            .map(|s| s.to_string())
                            .filter(|s| !s.is_empty())
                            .or(remembered)
                            .or_else(|| inner.registry.lock().unwrap().name_of(&id));
                        match name {
                            None => {
                                let _ = tx.send(WsMsg::Text(
                                    json!({"type":"need-name"}).to_string().into(),
                                ));
                            }
                            Some(name) => {
                                {
                                    let mut reg = inner.registry.lock().unwrap();
                                    reg.set_name(&id, &name);
                                    if !client_id.is_empty() {
                                        reg.remember_name(&client_id, &name);
                                    }
                                }
                                let _ = tx.send(WsMsg::Text(
                                    json!({"type":"welcome","id":id,"name":name})
                                        .to_string()
                                        .into(),
                                ));
                                broadcast_users(&inner);
                                update_status(&inner);
                            }
                        }
                    }
                    "guest" => {
                        let client_id = message["clientId"].as_str().unwrap_or("").to_string();
                        let name = {
                            let mut reg = inner.registry.lock().unwrap();
                            let remembered = if client_id.is_empty() {
                                None
                            } else {
                                reg.name_for_client_id(&client_id)
                            };
                            let name = match remembered {
                                Some(n) if is_guest_name(&n) => n,
                                _ => reg.next_guest_name(),
                            };
                            reg.set_name(&id, &name);
                            if !client_id.is_empty() {
                                reg.remember_name(&client_id, &name);
                            }
                            name
                        };
                        let _ = tx.send(WsMsg::Text(
                            json!({"type":"welcome","id":id,"name":name})
                                .to_string()
                                .into(),
                        ));
                        broadcast_users(&inner);
                        update_status(&inner);
                    }
                    "ping" => {
                        let _ = tx.send(WsMsg::Text(
                            json!({"type":"pong","ts":now_ms()}).to_string().into(),
                        ));
                    }
                    "chat" => {
                        let (ok, retry) = chat_bucket.consume(1.0);
                        if !ok {
                            let _ = tx.send(WsMsg::Text(
                                error_text(
                                    "RATE_LIMITED",
                                    "You are sending messages too quickly",
                                    None,
                                    Some(retry),
                                )
                                .into(),
                            ));
                            continue;
                        }
                        let targets = str_vec(&message["targets"]);
                        let recipients = match inner
                            .registry
                            .lock()
                            .unwrap()
                            .recipients_for(&targets, Some(&id))
                        {
                            Ok(r) => r,
                            Err((c, m)) => {
                                send_err(&tx, &c, &m, None);
                                continue;
                            }
                        };
                        let from = inner
                            .registry
                            .lock()
                            .unwrap()
                            .name_of(&id)
                            .unwrap_or_default();
                        let mut payload = json!({"type":"chat","from":from,"fromId":id,"text":message["text"],"ts":now_ms()});
                        if !targets.is_empty() {
                            payload["targets"] = json!(targets);
                        }
                        for r in recipients {
                            send_json_to(&inner, &r, &payload);
                        }
                    }
                    "file-start" => {
                        handle_file_start(&inner, &id, &message, &tx);
                    }
                    "file-end" => {
                        let fid = message["fileId"].as_str().unwrap_or("");
                        let finish_res = { inner.transfers.lock().unwrap().finish(fid, &id) };
                        match finish_res {
                            Ok(tr) => {
                                let from = inner
                                    .registry
                                    .lock()
                                    .unwrap()
                                    .name_of(&id)
                                    .unwrap_or_default();
                                notify_targets(
                                    &inner,
                                    &tr,
                                    json!({"type":"file-end","fileId":tr.file_id,"from":from,"fromId":id,"size":tr.size}),
                                );
                                let _ = tx.send(WsMsg::Text(
                                    json!({"type":"file-end-ack","fileId":fid})
                                        .to_string()
                                        .into(),
                                ));
                            }
                            Err((c, m)) => {
                                if c == "INCOMPLETE_FILE" {
                                    let recv = inner
                                        .transfers
                                        .lock()
                                        .unwrap()
                                        .get(fid)
                                        .map(|t| t.received_bytes)
                                        .unwrap_or(0);
                                    let mut v: Value =
                                        serde_json::from_str(&error_text(&c, &m, Some(fid), None))
                                            .unwrap();
                                    v["receivedBytes"] = json!(recv);
                                    let _ = tx.send(WsMsg::Text(v.to_string().into()));
                                } else {
                                    send_err(&tx, &c, &m, Some(fid));
                                }
                            }
                        }
                    }
                    "file-cancel" => {
                        let fid = message["fileId"].as_str().unwrap_or("").to_string();
                        let owned = inner.transfers.lock().unwrap().assert_owner(&fid, &id);
                        match owned {
                            Ok(_) => {
                                if let Ok(tr) = inner.transfers.lock().unwrap().cancel(&fid) {
                                    let from = inner
                                        .registry
                                        .lock()
                                        .unwrap()
                                        .name_of(&id)
                                        .unwrap_or_default();
                                    notify_targets(
                                        &inner,
                                        &tr,
                                        json!({"type":"file-cancel","fileId":fid,"from":from,"fromId":id,"reason":"sender-cancelled"}),
                                    );
                                }
                            }
                            Err((c, m)) => send_err(&tx, &c, &m, Some(&fid)),
                        }
                    }
                    _ => send_err(&tx, "UNKNOWN_TYPE", "Unknown message type", None),
                }
            }
        }
        let _ = &send_err;
    }

    // Cleanup (src/websocket.js close handler).
    inner.authorized.lock().unwrap().remove(&id);
    inner.senders.lock().unwrap().remove(&id);
    let my_name = inner.registry.lock().unwrap().name_of(&id);
    inner.registry.lock().unwrap().remove(&id);
    for tr in inner.transfers.lock().unwrap().cancel_by_owner(&id) {
        let from = my_name.clone().unwrap_or_default();
        if tr.received_bytes == tr.size {
            notify_targets(
                &inner,
                &tr,
                json!({"type":"file-end","fileId":tr.file_id,"from":from,"fromId":id,"size":tr.size}),
            );
        } else {
            notify_targets(
                &inner,
                &tr,
                json!({"type":"file-cancel","fileId":tr.file_id,"from":from,"fromId":id,"reason":"sender-disconnected"}),
            );
        }
    }
    for tr in inner.transfers.lock().unwrap().remove_target(&id) {
        send_to(
            &inner,
            &tr.owner_id,
            WsMsg::Text(
                error_text(
                    "NO_RECIPIENTS",
                    "All recipients disconnected",
                    Some(&tr.file_id),
                    None,
                )
                .into(),
            ),
        );
    }
    broadcast_users(&inner);
    update_status(&inner);
}

fn is_guest_name(n: &str) -> bool {
    n.strip_prefix("user-")
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
}

fn str_vec(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn update_status(inner: &Inner) {
    let n = inner.registry.lock().unwrap().size();
    inner.status.lock().unwrap().clients = n;
}

fn handle_file_start(inner: &Inner, id: &str, message: &Value, tx: &mpsc::UnboundedSender<WsMsg>) {
    let fid = message["fileId"].as_str().unwrap_or("").to_string();
    let targets = str_vec(&message["targets"]);
    let recipients = match inner
        .registry
        .lock()
        .unwrap()
        .recipients_for(&targets, Some(id))
    {
        Ok(r) => r,
        Err((c, m)) => {
            let _ = tx.send(WsMsg::Text(error_text(&c, &m, Some(&fid), None).into()));
            return;
        }
    };
    if recipients.is_empty() {
        let _ = tx.send(WsMsg::Text(
            json!({"type":"file-start-ack","fileId":fid,"recipients":0,"offset":0})
                .to_string()
                .into(),
        ));
        return;
    }
    let name = message["name"].as_str().unwrap_or("");
    let mime = message["mime"].as_str().unwrap_or("");
    let size = message["size"].as_u64().unwrap_or(0);
    let offset = message["offset"].as_u64().unwrap_or(0);
    let tr =
        match inner
            .transfers
            .lock()
            .unwrap()
            .start(&fid, id, &recipients, name, mime, size, offset)
        {
            Ok(t) => t,
            Err((c, m)) => {
                let _ = tx.send(WsMsg::Text(error_text(&c, &m, Some(&fid), None).into()));
                return;
            }
        };
    let mut delivered = 0usize;
    if tr.received_bytes == 0 {
        let from = inner
            .registry
            .lock()
            .unwrap()
            .name_of(id)
            .unwrap_or_default();
        let payload = json!({"type":"file-start","fileId":fid,"from":from,"fromId":id,"name":tr.name,"mime":tr.mime,"size":tr.size});
        for r in &recipients {
            if send_json_to(inner, r, &payload) {
                delivered += 1;
            }
        }
    } else {
        delivered = recipients.len();
    }
    if delivered == 0 {
        let _ = inner.transfers.lock().unwrap().cancel(&fid);
        let _ = tx.send(WsMsg::Text(
            json!({"type":"file-start-ack","fileId":fid,"recipients":0,"offset":0})
                .to_string()
                .into(),
        ));
        return;
    }
    let _ = tx.send(WsMsg::Text(json!({"type":"file-start-ack","fileId":fid,"recipients":delivered,"offset":tr.received_bytes}).to_string().into()));
}

fn handle_binary<F: Fn(&mpsc::UnboundedSender<WsMsg>, &str, &str, Option<&str>)>(
    inner: &Inner,
    id: &str,
    data: &Bytes,
    file_bucket: &mut TokenBucket,
    send_err: &F,
    tx: &mpsc::UnboundedSender<WsMsg>,
) -> bool {
    if data.len() < 2 {
        send_err(tx, "INVALID_CHUNK", "Binary chunk is too short", None);
        return false;
    }
    let id_len = data[0] as usize;
    if !(4..=32).contains(&id_len) || data.len() < 1 + id_len {
        send_err(tx, "INVALID_CHUNK", "Binary chunk header is invalid", None);
        return false;
    }
    let fid = String::from_utf8_lossy(&data[1..1 + id_len]).to_string();
    if !is_valid_file_id(&fid) {
        send_err(
            tx,
            "INVALID_FILE_ID",
            "Binary chunk fileId is invalid",
            None,
        );
        return false;
    }
    let tr = match inner.transfers.lock().unwrap().assert_owner(&fid, id) {
        Ok(t) => t,
        Err((c, m)) => {
            send_err(tx, &c, &m, Some(&fid));
            return false;
        }
    };
    let chunk_bytes = (data.len() - 1 - id_len) as u64;
    let (ok, _) = file_bucket.consume(data.len() as f64);
    if !ok {
        let recv = inner
            .transfers
            .lock()
            .unwrap()
            .get(&fid)
            .map(|t| t.received_bytes)
            .unwrap_or(0);
        let mut v: Value = serde_json::from_str(&error_text(
            "RATE_LIMITED",
            "File transfer rate limit exceeded",
            Some(&fid),
            None,
        ))
        .unwrap();
        v["receivedBytes"] = json!(recv);
        let _ = tx.send(WsMsg::Text(v.to_string().into()));
        return false;
    }
    if let Err((c, m)) = inner.transfers.lock().unwrap().add_bytes(&fid, chunk_bytes) {
        let recv = inner
            .transfers
            .lock()
            .unwrap()
            .get(&fid)
            .map(|t| t.received_bytes)
            .unwrap_or(0);
        let mut v: Value = serde_json::from_str(&error_text(&c, &m, Some(&fid), None)).unwrap();
        v["receivedBytes"] = json!(recv);
        let _ = tx.send(WsMsg::Text(v.to_string().into()));
        return false;
    }
    // shortcut: no slow-recipient bufferedAmount check (axum has none), failed sends drop silently
    for tid in &tr.target_ids {
        send_to(inner, tid, WsMsg::Binary(data.clone()));
    }
    true
}
