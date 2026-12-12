# Local Share — Rust GUI Portable Rewrite

Date: 2026-12-12
Status: awaiting approval

## Intent

Rewrite Node.js server (`server.js`, `src/*`, Express + `ws`) as native Rust.
Deliver one portable `.exe`: double-click opens native GUI window, user clicks
**Start**, server runs, QR + join URL appears in GUI, other devices scan QR and
open website in browser. Website keeps working exactly as today.

Why: no Node install, no `pnpm install`, single downloadable file.

## Current state (verified)

- `public/index.html` + `public/app.js` (1451 lines): browser client, no build.
- HTTP: static `public/`, `GET /healthz`, token-protected `GET /qr` -> `{url, qr}`.
- WS on same port: first message `auth`, then `hello`/`guest`, `chat`
  (broadcast/targeted), `file-start`/`file-end`/`file-cancel` + binary chunks
  (`byte0=fileId len, fileId, payload`, 16 KiB chunks).
- Server: in-memory only. `state.js` registry, `transfers.js` owner/recipient
  accounting, `protocol.js` strict validation, `security.js` sanitize +
  token buckets, `config.js` env tuning + optional TLS.
- QR already token-in-URL; client moves token to `sessionStorage`.

## Approaches considered

1. **egui/eframe GUI + tokio server in same binary (picked).**
   Pure Rust, no WebView2, one `.exe`. GUI = launcher panel only:
   Start/Stop button, status, join URL, token, QR image, client count.
   Website served from embedded assets, unchanged JS.
2. Tauri webview: web UI inside window. Rejected: WebView2 runtime dependency,
   Tauri config/build weight, bigger portable artifact for a launcher.
3. Manual Win32: rejected: large boilerplate for window + QR bitmap, no gain.

## Design

### Layout (ponytail: few files, no framework layers)

```text
Cargo.toml            # binary crate, release profile strip+lto
src/main.rs           # eframe GUI only: Start/Stop, status, URL, QR texture
src/server.rs         # tokio runtime: HTTP + WS, state, transfers, protocol
public/index.html     # unchanged, include_str!
public/app.js         # unchanged, include_str!
public/icon.png       # unchanged, include_bytes!
```

No `src/` Node code deleted in v1 until Rust parity proven (see Verification).
Node stays as reference/fallback until gate passes.

### GUI (eframe)

- Window title `Local Share`, ~420x560, non-resizable not required.
- States: `Stopped -> Starting -> Running -> Stopping`.
- On Start: generate token (32 random bytes, base64url) unless
  `ACCESS_TOKEN` env >=16 chars (read once, no config UI).
  `shortcut: token regenerates each Start, upgrade = persist file/env config UI`.
- On Running: show LAN URL `http://<lan-ip>:3000/?token=...`, token text,
  QR drawn as egui painter rectangles from `qrcode` module matrix (no texture),
  connected client count,
  Stop button, "Buka di browser" button (`open` crate / `std::process::Command start`).
- LAN IP: UDP trick only (`UdpSocket::connect("8.8.8.8:80")`, read local addr),
  fallback `127.0.0.1`. No adapter enumeration, no manual picker in v1.
  `shortcut: multi-NIC/VPN default-route may pick wrong IP, upgrade = GUI IP picker`.
- Port/env: bind `0.0.0.0:3000` fixed. Only env read: `ACCESS_TOKEN`
  (>=16 chars, else GUI error state `Stopped` + status text). Auth always on;
  `AUTH_DISABLED`/`HOST`/`PUBLIC_URL`/`ALLOWED_ORIGINS`/`TRUST_PROXY`/`MAX_*`/
  `LOG_LEVEL` dropped in v1.
  `shortcut: env parity deferred, upgrade = config.rs reading same env names`.
- Errors: port-in-use or bad `ACCESS_TOKEN` -> status text in GUI, back to
  `Stopped`, Start re-enabled. Closing window = stop server + exit.
  Unknown HTTP routes -> 404. Logging: `eprintln!` only, no log crate.
- Server runs on tokio runtime in background thread; GUI polls status via
  `Arc<Mutex<ServerStatus>>` + `ctx.request_repaint()`. No channel framework.

### Server (tokio)

Deps: `tokio`, `axum` (HTTP+WS upgrade), `serde`/`serde_json`,
`qrcode`, `eframe`, `rand` (token/id), `base64`, `sha2` (constant-time token
compare via SHA-256 digest, as `security.js`), `unicode-normalization` (NFC).
No DB, no template engine, no `image`/`png` crate: `/qr` returns SVG data URL
(client accepts any `data:image/*`, `public/app.js:1377`); GUI draws QR modules
as egui painter rectangles.

HTTP routes, assets embedded (`include_str!`/`include_bytes!`):

| Route | Behavior |
|---|---|
| `GET /`, `/index.html` | embedded HTML, `no-cache`, CSP headers as `src/routes.js` |
| `GET /app.js` | embedded JS, `no-cache` |
| `GET /icon.png` | embedded PNG |
| `GET /healthz` | `{status, authRequired, clients}` |
| `GET /qr` | token required (header/`Authorization`/query, constant-time compare); `{url, qr}` SVG data URL (base64) |
| WS upgrade same port | protocol below |

`shortcut: TLS/WSS deferred (no rustls dep in v1), upgrade = axum-server rustls + TLS_KEY/TLS_CERT env. LAN plaintext warning shown in GUI.`

### WebSocket protocol (parity with `src/websocket.js` + `protocol.js`)

Client -> server: `auth`, `hello`, `guest`, `ping`, `chat`,
`file-start`, `file-end`, `file-cancel`; binary chunks as today.
Server -> client: `auth-ok` (+limits), `auth-error`, `welcome`, `need-name`,
`users`, `chat`, `file-start-ack`, `file-start`/`file-end`/`file-cancel`,
`file-end-ack`, `pong`, `error`.

Keep exactly: strict unknown-field rejection, sanitize rules
(name/text/filename/id/mime from `security.js`), fileId regex
`[A-Za-z0-9_-]{4,32}`, max file 100 MiB, max chat 2000, max name 20,
targeted-recipient-must-be-online, transfer owner check + byte accounting,
resume offset check, idle sweep 60s, heartbeat ping/pong 30s + terminate dead,
auth timeout 10s, pre-auth cap 20, protocol-violation cap 20 (close 1008),
origin check (4403, same-host unless `PUBLIC_URL` dropped -> same-host only),
disconnect handling (complete files delivered, partials cancelled,
exhausted transfers -> owner `NO_RECIPIENTS`),
close codes 4401/4403/4429/1008/1013, guest naming `user-N` + remembered names.
Constants from `src/config.js` defaults, hardcoded: clients 100, active
transfers 3/client, WS payload 64 KiB, chat bucket 12 burst / 2 per s,
file bucket 4 MiB burst / 32 MiB/s, message bucket 120 / 40 per s,
auth + QR attempt limit 30/min per IP.

Simplified in v1 (recorded shortcuts, upgrade = port `security.js` buckets):

- `shortcut: chat/file/message token buckets fixed constants, no env tuning.`
- `shortcut: auth + QR fixed-window rate limit only.`
- `shortcut: slow-recipient buffered check best-effort via axum send error, no bufferedAmount.`

State: `Arc<Mutex<...>>` maps `id -> Client {tx: mpsc::Sender<Message>, name, authorized}`,
transfers map as `transfers.js`. Binary chunk forwarded verbatim (header+payload)
to transfer recipients only.

### Portable build

```powershell
cargo build --release
# -> target/release/local-share.exe  (single file, copy anywhere, run)
```

Release profile: `lto=true, strip=true`, panic unwind (default). Windows-only target v1.
No installer, no runtime files, no Node. Assets compiled in.

## Verification

1. `cargo test` — port unit cases from `test/protocol.test.js`,
   `security.test.js`, `state.test.js`, `transfers.test.js` (sanitize,
   validation, recipients, transfers, resume mismatch, byte overflow).
2. Manual smoke (existing README steps): start via GUI Start, scan QR from
   phone/second browser tab, broadcast chat, targeted chat, targeted file,
   wrong token shows auth overlay, Stop closes clients.
3. WS integration: mirror `test/websocket.integration.test.js` cases against
   Rust server (auth flow, protocol violations, file relay to target only).
4. Impeccable: GUI is Operate mode; reuse existing green theme values from
   `public/index.html`. Run detector on changed web UI at end (none expected:
   web assets unchanged).

## Non-goals v1

TLS/WSS, env config UI, message history, persistence, E2E encryption,
installer/updater, macOS/Linux builds, deleting Node code.

## Risks

- axum WS max frame: set 64 KiB to match `WS_MAX_PAYLOAD`.
- Token in QR URL: same accepted risk as today, documented in GUI (LAN only).
- Firewall prompt on first Start (Windows Defender) — expected, mention in README.
