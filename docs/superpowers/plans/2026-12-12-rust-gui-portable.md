# Local Share Rust GUI Portable Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One portable Rust `.exe`: eframe GUI Start button launches the LAN web server, QR in GUI opens website on other devices.

**Architecture:** `src/main.rs` egui launcher; `src/server.rs` tokio+axum HTTP/WS with embedded `public/` assets; pure protocol/security/state logic in `src/server.rs` modules (ponytail: 2 files). Server thread reports status via `Arc<Mutex<ServerStatus>>`.

**Tech Stack:** Rust 2021, tokio, axum, serde/serde_json, qrcode, eframe, rand, base64, sha2, unicode-normalization.

**Spec:** `docs/superpowers/specs/2026-12-12-rust-gui-portable-design.md`

## Global Constraints

- Bind `0.0.0.0:3000`; only env read `ACCESS_TOKEN` (>=16 chars else GUI error).
- Auth always on; token generated per Start if env absent (32 random bytes base64url).
- WS protocol, sanitize rules, limits, close codes exactly as Node (`src/protocol.js`, `src/security.js`, `src/config.js` defaults hardcoded).
- Assets embedded via `include_str!`/`include_bytes!` from existing `public/`; web files unchanged.
- TLS/env tuning deferred: `shortcut:` comments in code.
- Portable artifact: `cargo build --release` single `.exe`, lto+strip.

## Review Focus

- Port 3000 already in use -> GUI error state, no panic, Start re-enabled.
- Wrong/short `ACCESS_TOKEN` env (<16) -> GUI error, server never starts.
- QR URL unreachable when UDP-trick IP wrong (multi-NIC) -> status shows IP; shortcut picker deferred.
- Binary chunk for other user's transfer -> rejected, not relayed (owner check).
- Targeted chat/file to offline peer -> `TARGET_NOT_FOUND` error, nothing sent.

---

### Task 1: Pure logic — security, protocol, token

**Files:**
- Create: `Cargo.toml`, `src/server.rs` (sections: security+protocol), `tests/logic.rs`
- Reference: `src/security.js`, `src/protocol.js`, `test/protocol.test.js`, `test/security.test.js`

**Interfaces:**
- Produces: `sanitize_name(&str, usize)->String`, `sanitize_text`, `sanitize_file_name`, `sanitize_id`, `is_valid_file_id(&str)->bool`, `normalize_mime(&str)->String`, `safe_token_equal(&str,&str)->bool` (sha2 digests), `validate_client_message(&serde_json::Value)->Result<serde_json::Value,(String,String)>` (code,message; unknown fields rejected), `TokenBucket`, `FixedWindowLimiter`.

- [ ] Step 1: Write tests ported from `test/protocol.test.js`/`test/security.test.js` (sanitize control/zero-width/<> stripping, unknown field, fileId bounds, mime fallback, token equal/unequal).
- [ ] Step 2: `cargo test --test logic` — expect compile fail (functions missing).
- [ ] Step 3: Implement functions in `src/server.rs` per Node semantics (NFC via unicode-normalization).
- [ ] Step 4: `cargo test --test logic` — PASS.

### Task 2: State + transfers

**Files:**
- Modify: `src/server.rs`; Test: `tests/logic.rs` (append)
- Reference: `src/state.js`, `src/transfers.js`, `test/state.test.js`, `test/transfers.test.js`

**Interfaces:**
- Produces: `Registry` (add/remove/list_users/recipients_for with `TARGET_NOT_FOUND`, guest name, remembered names), `Transfers` (start/resume/assert_owner/add_bytes/finish/cancel/cancel_by_owner/remove_target/sweep), error type `(code,message)` shared with Task 1.

- [ ] Step 1: Port unit tests (recipient offline error, broadcast excludes sender+unnamed, resume mismatch, byte overflow, exhausted target).
- [ ] Step 2: Run tests — expect fail.
- [ ] Step 3: Implement with `Arc<Mutex<HashMap<...>>>`.
- [ ] Step 4: Run tests — PASS.

### Task 3: HTTP + WS server

**Files:**
- Modify: `src/server.rs`; Create: `src/lib.rs` re-export (for tests)
- Reference: `src/routes.js`, `src/websocket.js`, `src/create-server.js`

**Interfaces:**
- Produces: `pub async fn serve(port: u16, token: String, status: Arc<Mutex<ServerStatus>>, shutdown: watch::Receiver<bool>) -> Result<(), String>`
- Routes: `/`, `/index.html`, `/app.js`, `/icon.png`, `/healthz`, `/qr` (SVG data URL), WS upgrade at `/`.
- Constants: clients 100, payload 64KiB, file 100MiB, transfers 3, auth timeout 10s, heartbeat 30s, sweep 60s idle, buckets per spec.

- [ ] Step 1: Integration test: start server on ephemeral port (`serve` with port 0? bind via TcpListener passed in — signature: `serve(listener: TcpListener, ...)`), WS auth->hello->chat broadcast between 2 clients, targeted chat only to target, file-start/chunk/end relay to target only, wrong token closed 4401.
- [ ] Step 2: Run test — expect fail.
- [ ] Step 3: Implement axum routes + WS handler mirroring `websocket.js` flow (auth first, need-name, welcome/users, binary header check, disconnect cleanup).
- [ ] Step 4: `cargo test` — PASS.

### Task 4: egui GUI + main

**Files:**
- Create: `src/main.rs`
- Reference: design GUI section; theme colors from `public/index.html`

**Interfaces:**
- Consumes: Task 3 `serve`; `ServerStatus { state, clients, url, token, error }`.
- Produces: binary `local-share`; Start spawns tokio runtime thread, Stop signals watch shutdown; QR painter rects from `qrcode::QrCode` matrix; "Buka di browser" via `cmd /C start`.

- [ ] Step 1: `cargo build` fails until main exists (compile check).
- [ ] Step 2: Implement GUI states Stopped/Starting/Running/Stopping + error text; LAN IP UDP trick; token from env or generated.
- [ ] Step 3: `cargo build --release`; manual smoke: launch exe, Start, curl `/healthz`, scan/open QR URL in second tab, chat, Stop; port-in-use case (start twice).

### Task 5: Docs

**Files:**
- Modify: `README.md` (add Rust portable section, keep Node docs as reference)
- [ ] Step 1: Document `cargo build --release`, copy exe, firewall note, TLS shortcut.
- [ ] Step 2: `cargo test` + Node `npm test` still green (web assets unchanged).

## Self-review

- Spec coverage: GUI/tasks 4, HTTP/WS task 3, protocol tasks 1-3, portable task 4, shortcuts in code comments, verification tasks 3+5. Nothing else in spec.
- Review Focus items each owned: port-in-use + bad token (task 4), wrong-IP shortcut (task 4 status), owner chunk + offline target (task 3 tests).
- Types consistent: `serve(listener, token, status, shutdown)`, `ServerStatus`, `(code,message)` errors used tasks 1-3.
