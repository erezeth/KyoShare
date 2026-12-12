# Belum dibuat / belum diverifikasi

Daftar dari spec v1 (`docs/superpowers/specs/2026-12-12-rust-gui-portable-design.md`),
final review, dan shortcut di kode. Urutan = kira-kira prioritas. Centang `[x]` bila selesai.

## Fitur yang sengaja ditunda (shortcut v1)

- [ ] TLS/WSS (`rustls` + `TLS_KEY`/`TLS_CERT`) — sekarang HTTP plaintext, hanya LAN tepercaya.
- [ ] Env config selain `ACCESS_TOKEN`: `PORT`, `HOST`, `AUTH_DISABLED`, `PUBLIC_URL`,
      `ALLOWED_ORIGINS`, `TRUST_PROXY`, `MAX_*`, rate-limit tuning, `LOG_LEVEL`.
- [ ] Picker IP LAN manual di GUI — sekarang UDP default-route trick; multi-NIC/VPN bisa salah IP.
- [ ] GUI config UI (port, token menetap/persist file) — token generate ulang tiap Start.
- [ ] Build macOS/Linux — sekarang Windows `.exe` saja.
- [ ] Hapus kode Node (`server.js`, `src/*.js`, test JS) setelah paritas Rust terbukti lama.
- [ ] Installer/updater/auto-start — portable exe saja.

## Minor deferred dari final review (belum diperbaiki)

- [ ] URL `/qr` dari Host header — loopback/Host spoof bisa hasilkan URL salah (Node pakai LAN IP).
- [ ] `/healthz` tanpa `Cache-Control: no-store` (Node menyetelnya).
- [ ] Payload `file-cancel` sweep tanpa field `from` (Node menyertakan).
- [ ] `from: ""` untuk sender unnamed, Node mengirim `from: null` — klien tampilkan kosong, bukan `?`.
- [ ] Batas panjang slice per Unicode scalar, Node per UTF-16 unit — nama/teks astral beda batas.
- [ ] `sanitize_file_name("a/b/")` → `"file"`, Node `path.posix.basename` → `"b"`.
- [ ] Parsing Bearer hanya `"Bearer "` literal, Node regex `Bearer\s+` (tab dsb. lolos ke query token).
- [ ] `FixedWindowLimiter` tak evict key segar tertua — map bisa tumbuh tak terbatas per IP baru.
- [ ] Eviksi remembered-name arbitrer (HashMap), Node LRU tertua.
- [ ] Route 404/405 default axum tanpa security headers (Node menerapkan global).
- [ ] Panjang `ACCESS_TOKEN` di GUI dihitung byte, bukan karakter seperti Node.
- [ ] Task idle-sweep detached, tak dibatalkan saat `serve` shutdown (embedded/test).

## Belum diverifikasi manual

- [ ] Klik Start/Stop di GUI dengan HP fisik (scan QR asli) — baru terverifikasi via test integrasi Rust.
- [ ] Test Node (`npm test`) — `node_modules` belum terinstall di mesin ini; `public/` tidak diubah.
- [ ] Firewall prompt Windows pertama kali jalan di jaringan privat.
