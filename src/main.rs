#![windows_subsystem = "windows"]

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use eframe::egui;
use kyo_share::server::{serve, ServerStatus};
use rand::RngCore;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::watch;

fn lan_ip() -> String {
    // shortcut: default-route IP only, upgrade = GUI IP picker for multi-NIC/VPN
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok();
    if let Some(s) = sock {
        if s.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = s.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".into()
}

fn gen_token() -> String {
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

struct App {
    status: Arc<Mutex<ServerStatus>>,
    shutdown: Option<watch::Sender<bool>>,
    handle: Option<std::thread::JoinHandle<()>>,
    closing: bool,
    starting: bool,
    stopping: bool,
    tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn new() -> Self {
        Self {
            status: Arc::new(Mutex::new(ServerStatus::default())),
            shutdown: None,
            handle: None,
            closing: false,
            starting: false,
            stopping: false,
            tray: None,
        }
    }

    fn start(&mut self) {
        let env_token = std::env::var("ACCESS_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty());
        if let Some(t) = &env_token {
            if t.trim().len() < 16 {
                self.status.lock().unwrap().error =
                    "ACCESS_TOKEN must be at least 16 characters. Server not started.".into();
                return;
            }
        }
        let token = env_token
            .map(|t| t.trim().to_string())
            .unwrap_or_else(gen_token);
        let url = format!("http://{}:3000/?token={token}", lan_ip());
        let run_id = {
            let mut st = self.status.lock().unwrap();
            st.error.clear();
            st.url = url.clone();
            st.token = token.clone();
            st.clients = 0;
            st.run_id += 1;
            st.run_id
        };
        self.starting = true;
        let (tx, rx) = watch::channel(false);
        self.shutdown = Some(tx);
        let status = self.status.clone();
        self.handle = Some(std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let mut st = status.lock().unwrap();
                    if st.run_id == run_id {
                        st.error = format!("Runtime failed: {e}");
                    }
                    return;
                }
            };
            rt.block_on(async move {
                match TcpListener::bind("0.0.0.0:3000").await {
                    Ok(listener) => {
                        if let Err(e) = serve(listener, token, status.clone(), rx, run_id).await {
                            let mut st = status.lock().unwrap();
                            if st.run_id == run_id {
                                st.error = format!("Server stopped: {e}");
                                st.running = false;
                            }
                        }
                    }
                    Err(e) => {
                        // Likely: port 3000 already in use.
                        let mut st = status.lock().unwrap();
                        if st.run_id == run_id {
                            st.error = format!("Cannot bind port 3000: {e}");
                            st.running = false;
                        }
                    }
                }
            });
        }));
    }

    fn enter_tray(&mut self, ctx: &egui::Context) {
        if self.tray.is_none() {
            match make_tray() {
                Ok((tray, show_id, quit_id)) => {
                    self.tray = Some(tray);
                    // A hidden window does not reliably wake the egui loop, so a
                    // dedicated thread polls the tray receivers and restores the
                    // window itself. shortcut: this thread lives for the process
                    // lifetime and polls every 100ms; upgrade = tray event-handler
                    // forwarding into the winit loop via EventLoopProxy.
                    let ctx2 = ctx.clone();
                    std::thread::spawn(move || loop {
                        if let Ok(ev) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                            if ev.id().0 == quit_id {
                                // shortcut: tray Quit exits directly; the relay
                                // server holds no persistent state to flush.
                                std::process::exit(0);
                            } else if ev.id().0 == show_id {
                                ctx2.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                                ctx2.send_viewport_cmd(egui::ViewportCommand::Focus);
                            }
                        }
                        if let Ok(ev) = tray_icon::TrayIconEvent::receiver().try_recv() {
                            if matches!(ev, tray_icon::TrayIconEvent::DoubleClick { .. }) {
                                ctx2.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                                ctx2.send_viewport_cmd(egui::ViewportCommand::Focus);
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    });
                }
                Err(e) => {
                    self.status.lock().unwrap().error = format!("Tray unavailable: {e}");
                    return;
                }
            }
        }
        // Minimized, not hidden: the egui loop stays alive while minimized,
        // and the tray thread above restores with Minimized(false).
        // shortcut: window remains on the taskbar while trayed; true hide
        // needs native HWND ShowWindow handling, upgrade = windows-sys call.
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }

    fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(true);
        }
        // Keep handle: update() reaps it when the server thread finishes,
        // so Start stays disabled while the old server still holds port 3000.
        self.stopping = true;
        self.starting = false;
        let mut st = self.status.lock().unwrap();
        st.running = false;
        st.clients = 0;
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (running, clients, url, token, error, join_code) = {
            let st = self.status.lock().unwrap();
            (
                st.running,
                st.clients,
                st.url.clone(),
                st.token.clone(),
                st.error.clone(),
                st.join_code.clone(),
            )
        };
        if self.starting && (running || !error.is_empty()) {
            self.starting = false;
        }
        if self.stopping {
            if self.handle.as_ref().is_some_and(|h| h.is_finished()) {
                self.handle.take();
                self.stopping = false;
            }
        } else if !self.starting
            && !running
            && self.handle.as_ref().is_some_and(|h| h.is_finished())
        {
            self.handle.take();
        }
        if running || self.starting || self.stopping {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            self.stop();
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
          egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(8.0);
            ui.heading("KyoShare");
            ui.label("Share text and files between devices on the same LAN.");
            ui.add_space(12.0);

            if running {
                if ui
                    .add_sized([ui.available_width(), 38.0], egui::Button::new(egui::RichText::new("■  Stop").strong()).fill(egui::Color32::from_rgb(176, 42, 42)))
                    .clicked()
                {
                    self.stop();
                }
            } else if self.starting {
                ui.add_enabled(false, egui::Button::new("Starting…"));
            } else if self.stopping {
                ui.add_enabled(false, egui::Button::new("Stopping…"));
            } else if ui
                .add_sized([ui.available_width(), 38.0], egui::Button::new(egui::RichText::new("▶  Start Server").strong()).fill(egui::Color32::from_rgb(22, 163, 74)))
                .clicked()
            {
                self.start();
            }

            ui.add_space(4.0);
            if ui.button("Minimize to Tray").clicked() {
                self.enter_tray(ctx);
            }

            ui.add_space(8.0);
            ui.label(if running { "● Running, scan the QR from a phone to join" } else { "○ Stopped" });
            if !error.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(248, 113, 113), &error);
            }

            ui.separator();
            if running {
                ui.add_space(12.0);
                draw_qr(ui, &url);
                ui.add_space(8.0);
                ui.label("Join URL:");
                ui.add(egui::Label::new(&url).selectable(true));
                if ui.button("Open in Browser").clicked() {
                    open_browser(&url);
                }
                ui.add_space(6.0);
                ui.label(format!("Connected devices: {clients}"));
                ui.horizontal(|ui| {
                    ui.label("Join code:");
                    ui.label(egui::RichText::new(&join_code).monospace().strong().size(22.0));
                });
                ui.small("Devices opening the IP manually can type these 4 digits instead of the long token.");
                ui.add(egui::Label::new(format!("Access token: {token}")).selectable(true));
                if ui.button("Copy Token").clicked() {
                    ctx.copy_text(token.clone());
                }
                ui.add_space(8.0);
                ui.small("Trusted WiFi/LAN only. Traffic is not encrypted (no TLS in this build).");
                ui.small("iPhone stays Offline? Allow Local Network for Safari in Settings, and use the same WiFi (not Guest).");
            } else {
                ui.add_space(12.0);
                ui.small("Click Start Server, then scan the QR with a phone on the same WiFi network.");
            }
          });
        });
    }
}

fn make_tray() -> Result<(tray_icon::TrayIcon, String, String), Box<dyn std::error::Error>> {
    use tray_icon::menu::{Menu, MenuItem};
    let show = MenuItem::new("Show KyoShare", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append(&show)?;
    menu.append(&quit)?;
    let icon = tray_icon::Icon::from_rgba(logo_rgba(32), 32, 32)?;
    let tray = tray_icon::TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("KyoShare")
        .with_icon(icon)
        .build()?;
    Ok((tray, show.id().0.clone(), quit.id().0.clone()))
}

/// App logo rasterized from the same segment geometry as assets/logo.svg
/// (512x512 design space), used for the window icon and the tray icon.
fn logo_rgba(size: u32) -> Vec<u8> {
    let dark = [10u8, 21, 18, 255];
    let fg = [52u8, 211, 153, 255];
    let k = size as f32 / 512.0;
    let seg = |x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((x - (ax + t * dx)).powi(2) + (y - (ay + t * dy)).powi(2)).sqrt()
    };
    let radius = 104.0 * k;
    let s = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    for yy in 0..size {
        for xx in 0..size {
            let (x, y) = (xx as f32 + 0.5, yy as f32 + 0.5);
            let qx = x.clamp(radius, s - radius);
            let qy = y.clamp(radius, s - radius);
            if ((x - qx).powi(2) + (y - qy).powi(2)).sqrt() > radius {
                continue; // transparent corner outside the rounded logo field
            }
            let d = seg(x, y, 176.0 * k, 128.0 * k, 176.0 * k, 384.0 * k)
                .min(seg(x, y, 184.0 * k, 248.0 * k, 330.0 * k, 142.0 * k))
                .min(seg(x, y, 184.0 * k, 264.0 * k, 338.0 * k, 382.0 * k));
            let node = ((x - 338.0 * k).powi(2) + (y - 136.0 * k).powi(2))
                .sqrt()
                .min(((x - 346.0 * k).powi(2) + (y - 388.0 * k).powi(2)).sqrt());
            let c = if node < 11.0 * k {
                dark
            } else if d < 23.0 * k || node < 31.0 * k {
                fg
            } else {
                dark
            };
            let i = ((yy * size + xx) * 4) as usize;
            px[i..i + 4].copy_from_slice(&c);
        }
    }
    px
}

fn draw_qr(ui: &mut egui::Ui, url: &str) {
    let Some((w, dark)) = kyo_share::server::qr_dark_cells(url) else {
        return;
    };
    // Standard quiet zone is 4 modules; integer module size avoids
    // overlap/gaps that made phone cameras misread the old painter.
    let quiet = 4usize;
    let total = (w + quiet * 2) as f32;
    let unit = (280.0 / total).floor().max(1.0);
    let side = unit * total;
    let pad = ((ui.available_width() - side) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
        for y in 0..w {
            for x in 0..w {
                if dark[y * w + x] {
                    let pos =
                        rect.min + egui::vec2((x + quiet) as f32 * unit, (y + quiet) as f32 * unit);
                    painter.rect_filled(
                        egui::Rect::from_min_size(pos, egui::vec2(unit, unit)),
                        0.0,
                        egui::Color32::BLACK,
                    );
                }
            }
        }
    });
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([430.0, 640.0])
            .with_min_inner_size([360.0, 520.0])
            .with_title("KyoShare")
            .with_icon(egui::IconData {
                rgba: logo_rgba(128),
                width: 128,
                height: 128,
            }),
        ..Default::default()
    };
    eframe::run_native(
        "KyoShare",
        options,
        Box::new(move |ctx| {
            let mut visuals = egui::Visuals::dark();
            visuals.selection.bg_fill = egui::Color32::from_rgb(22, 163, 74);
            ctx.egui_ctx.set_visuals(visuals);
            Ok(Box::new(App::new()))
        }),
    )
}
