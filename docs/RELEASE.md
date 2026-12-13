# Release notes

## 2.1.1: Version info sync, verified green icon

### Fixed

- **Windows version info synced.** The exe `FileVersion`/`ProductVersion`
  (from `app.rc`, compiled by `build.rs`) was stale at `1.1.0.0` while the
  app was already on 2.1.0. It now reports `2.1.1.0`, matching the release.
- **Logo color verified.** The release exe was rebuilt so the embedded exe
  icon, GUI window/tray icon (`logo_rgba`), and web favicon all use the
  green branding (`#34d399` on `#0a1512`) from `assets/logo.svg` — an exe
  built from a dirty working tree could previously carry a different icon
  color until rebuilt.
- **App icon no longer cached for an hour.** `/icon.png` was served with a
  1-hour cache (`max-age=3600` in Rust, `staticMaxAge: '1h'` in Node) while
  the page and script were `no-cache`, so browsers/phones kept showing an
  old icon after it changed. The icon is now `no-cache` like the rest, and
  its URL is versioned (`/icon.png?v=211`) to bypass already-cached copies.

### Changed

- Version bump (`Cargo.toml`, `package.json`, `Cargo.lock`, `app.rc`) plus
  the icon cache fix above; no other functional changes from 2.1.0.

## 2.1.0: Unlimited file sizes, refreshed website

### Changed

- **File size limit removed.** Files of any size (videos, photos, archives)
  can now be sent; the old 100 MB cap (`MAX_FILE_SIZE_MB` on Node, the Rust
  server limit) is gone and the env variable is ignored. The sender is asked
  to confirm first when sending a file of 50 MB or more.
- **Website refresh.** The preview page and web UI got a visual polish:
  real HTML hero with the app mock beside the copy, bento feature grid,
  local badges (no external requests), fluid layout from phone to desktop,
  and 44px touch targets in the web app. No new dependencies were added.
- **Mobile polish.** Slimmer message composer on small screens (the
  recipient picker becomes icon-only, tighter gaps/padding and 40px
  secondary buttons give the text field ~22px more width on narrow
  phones), and received photos/videos now show a download button under
  the preview — preview works even when the sender sends no MIME type.
- **Mobile fixes.** The recipient popover now opens on-screen on phones
  (anchored to the button's left edge), and media bubbles hug the
  photo/video aspect ratio instead of stretching into a square-ish box.
- **Fixed whole-app scrolling.** The document itself no longer scrolls or
  rubber-bands on mobile — only the chat area scrolls.
- **Icon refresh.** Emoji in the web UI (status banners, download buttons,
  transfer states, name pencil) replaced with inline SVG line icons.
- **Photo preview.** Tapping a photo in chat opens a fullscreen preview
  with its own download button, so the image can be inspected big before
  deciding to save it. Ctrl/Cmd-click still opens the browser's own
  image viewer.

## 2.0.1: Rust portable rewrite, renamed to KyoShare

### Added

- Project renamed to **KyoShare** everywhere: crate and binary
  (`kyo-share.exe`), GUI/window titles, web UI, Node package, docs.
- `app.rc` Windows version information (ProductName KyoShare, CompanyName
  Erezeth) with the `assets/kyo-share.ico` icon, compiled by `build.rs`
  (winres) into the exe.
- `assets/logo.svg` and `assets/banner.svg` (README banner is now the SVG);
  favicon and tray/exe icon are rendered from the same logo geometry.
- **Minimize to Tray** button in the GUI: minimizes the window and adds a
  tray icon; restore by double-clicking the tray icon or via its menu
  (Show KyoShare / Quit).
- GitHub release workflow (`.github/workflows/release.yml`): manual
  `workflow_dispatch` build on Windows, uploads `kyo-share.exe` as an
  artifact, and optionally creates a GitHub release when a tag is given.
- The Pages workflow (`page.yml`) deletes leftover `github-pages`
  artifacts from earlier attempts of the same run before uploading, so
  re-running it no longer fails deploy with duplicate artifacts.
- The GUI window now uses the KyoShare logo as its window/tab-bar icon
  (`logo_rgba(128)` from the same geometry as `assets/logo.svg`; the tray
  icon reuses the same function at 32px).
- Repository preview page (`preview.html` in the repo root): a static,
  dependency-free project page reusing `assets/banner.svg` and
  `assets/logo.svg`, linked from the README badges area, with a labeled
  example mock of the web app interface. It is deployed to GitHub Pages
  by `.github/workflows/page.yml`, which stages `preview.html` as
  `_site/index.html` with the assets and `LICENSE`.
- All user-facing text translated from Indonesian to English: web UI
  (`public/index.html`, `public/app.js`, page language `en`) and the
  desktop GUI (`src/main.rs`, including tray menu and error messages).
- License changed from MIT to GPLv3 (`GPL-3.0-only`): `LICENSE` replaced
  with the official GNU GPLv3 text; Cargo/package metadata and the README
  badge updated.

- Native Rust rewrite of the server: `src/server.rs` (tokio/axum) keeps the
  Node WebSocket protocol, so the existing web client works unchanged.
- Portable Windows GUI app (`src/main.rs`, egui): double-click
  `target\release\kyo-share.exe`, click **Start Server**, stop with
  **Stop** or by closing the window. No Node.js needed on the host.
- QR code in the GUI carries the full join URL including the access token;
  scanning it on a phone connects without typing the token.
- README restructured: CI/license/platform badges at the top and the Rust
  portable quick-start moved above the Node architecture section. GUI
  wording polished for consistent capitalization (Minimize to Tray, Open
  in Browser, Copy Token) and a shorter iPhone hint.
- Portable GUI polish pass (no new dependencies): full-width Start/Stop
  buttons, the panel content is scrollable at small window sizes, the QR
  code is centered, the 4-digit join code is shown large in monospace for
  legibility, the access token is selectable, and sections are separated
  by a divider.
- 4-digit join code shown in the GUI, rotating on every Start. A device that
  opened the server IP manually can type this code into the token prompt
  instead of the long token (accepted for WebSocket auth and `/qr`).

### Changed

- Web UI is dark-only now. The dark/light theme toggle (and its persisted
  preference / system-preference detection) was removed.
- The theme-toggle buttons were replaced with a **Reconnect** button in
  the header and drawer. It is enabled whenever the app is not online,
  including while a connection attempt is stuck.
- GUI QR painter now uses the standard 4-module quiet zone and integer
  module pixels, and shares the tested `qr_dark_cells()` matrix with the
  server crate.
- The GUI exe is now a windows-subsystem app (`#![windows_subsystem =
"windows"]`): launching it no longer opens a terminal window.
- Web UI lightweight pass (lightness first): flat background instead of
  radial gradients, all `backdrop-filter` blur removed from header, footer
  and overlays, 44px minimum icon buttons, and `prefers-reduced-motion`
  support. Palette and layout identity are unchanged.
- `SECURITY.md` removed (its reporting guidance moved to the README
  Security notes and CONTRIBUTING); old raster banner/icon assets replaced
  by the SVG sources above.

### Fixed

- File transfer ownership: `file-end` now verifies the owner like chunk
  injection already did; a non-owner can no longer finish or probe another
  client's transfer.
- Removed a deadlock in the `file-end` path (mutex guard held across the
  match while re-locking for the incomplete-file error).
- Origin check now upgrades first and closes with 4403, matching the Node
  server, instead of rejecting with HTTP 403.
- Max-client check is atomic with registration (no race past 100 clients).
- iPhone first-connect stall: when the first WebSocket attempt hangs in
  CONNECTING (iOS Local Network permission), tapping anywhere, or the
  Reconnect button, aborts the stuck socket and reconnects immediately
  instead of waiting out the reconnect backoff. Disconnects now also log a
  one-time hint to press Reconnect, including the iOS Local Network
  permission step for close code 1006.
- Minimize-to-tray restore: the window is minimized (it stays on the
  taskbar) and a dedicated thread polls the tray menu/icon receivers,
  restoring it directly (`Minimized(false)` + Focus) sent from that
  thread. Quit from the tray menu exits the process from the same thread.
  True hide-to-tray was tried and reverted: egui kept the hidden window
  from processing restore commands reliably.
- Dead code removed (`Registry::add`, `Transfers::is_empty`/`clear`/
  `sweep_at`); clippy is clean.
- Release workflow `cargo build --locked` passes: `Cargo.lock` kept in
  sync with the package version in `Cargo.toml` (regenerate with
  `cargo update -w` after every version bump, commit both files).
- The sidebar brand-mark frame is removed entirely (background, radius,
  and border), so the logo sits plain and larger (36px, matching the
  two-line brand text beside it); all images also get `border: 0`.
- Web app logos (and the QR image) are no longer draggable: `draggable=
"false"` on the images plus `-webkit-user-drag: none` in CSS for
  Chrome/Safari.
- Pre-commit cleanup: fixed a stale `createLocalShareServer` import in
  `test-support/helpers.js` left over from the KyoShare rename (Node tests
  would have failed on it), and updated the integration test's stale
  theme-button assertions to the reconnect button; clippy, rustfmt, and
  `git diff --check` clean.

### Notes

- Plain HTTP/WS on the LAN, no TLS in this build; trusted networks only.
- Only `ACCESS_TOKEN` is read from the environment; other Node env tuning,
  TLS, and a manual IP picker are deferred — see `docs/not-yet-built.md`.
- The Node implementation (`server.js`, `src/*.js`) is retained as
  reference/fallback.
- Tests: `cargo test` (11 logic + 9 WebSocket integration), including
  targeted-chat isolation, non-owner chunk/finish rejection, origin 4403,
  wrong-token 4401, Safari-style handshake, `/qr` token URL, join-code auth,
  and painter matrix vs. crate SVG equivalence. Node `npm test` passes
  44/44 after `pnpm install`.
