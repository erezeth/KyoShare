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
    trayed: bool,
    tray_show_id: String,
    tray_quit_id: String,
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
            trayed: false,
            tray_show_id: String::new(),
            tray_quit_id: String::new(),
        }
    }

    fn start(&mut self) {
        let env_token = std::env::var("ACCESS_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty());
        if let Some(t) = &env_token {
            if t.trim().len() < 16 {
                self.status.lock().unwrap().error =
                    "ACCESS_TOKEN minimal 16 karakter. Server tidak dimulai.".into();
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
                        st.error = format!("Runtime gagal: {e}");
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
                                st.error = format!("Server berhenti: {e}");
                                st.running = false;
                            }
                        }
                    }
                    Err(e) => {
                        // Likely: port 3000 already in use.
                        let mut st = status.lock().unwrap();
                        if st.run_id == run_id {
                            st.error = format!("Tidak bisa bind port 3000: {e}");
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
                    self.tray_show_id = show_id;
                    self.tray_quit_id = quit_id;
                }
                Err(e) => {
                    self.status.lock().unwrap().error = format!("Tray tidak tersedia: {e}");
                    return;
                }
            }
        }
        self.trayed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn exit_tray(&mut self, ctx: &egui::Context) {
        if self.trayed {
            self.trayed = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        use tray_icon::{TrayIconEvent, menu::MenuEvent};
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = &ev.id().0;
            if *id == self.tray_quit_id {
                self.stop();
                self.tray = None;
                std::process::exit(0);
            } else if *id == self.tray_show_id {
                self.exit_tray(ctx);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if matches!(ev, TrayIconEvent::DoubleClick { .. }) {
                self.exit_tray(ctx);
            }
        }
        if self.trayed {
            // shortcut: polling repaint while hidden so tray events are seen;
            // upgrade = wake the egui event loop from the tray channel.
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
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
        self.poll_tray(ctx);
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
            ui.add_space(8.0);
            ui.heading("KyoShare");
            ui.label("Bagikan teks dan file antar perangkat di jaringan LAN yang sama.");
            ui.add_space(12.0);

            if running {
                if ui
                    .add(egui::Button::new(egui::RichText::new("■  Berhenti").strong()).fill(egui::Color32::from_rgb(176, 42, 42)))
                    .clicked()
                {
                    self.stop();
                }
            } else if self.starting {
                ui.add_enabled(false, egui::Button::new("Memulai…"));
            } else if self.stopping {
                ui.add_enabled(false, egui::Button::new("Menghentikan…"));
            } else if ui
                .add(egui::Button::new(egui::RichText::new("▶  Mulai Server").strong()).fill(egui::Color32::from_rgb(22, 163, 74)))
                .clicked()
            {
                self.start();
            }

            ui.add_space(4.0);
            if ui.button("Minimize ke Tray").clicked() {
                self.enter_tray(ctx);
            }

            ui.add_space(8.0);
            ui.label(if running { "● Berjalan, pindai QR dari HP untuk bergabung" } else { "○ Berhenti" });
            if !error.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(248, 113, 113), &error);
            }

            if running {
                ui.add_space(12.0);
                draw_qr(ui, &url);
                ui.add_space(8.0);
                ui.label("URL bergabung:");
                ui.add(egui::Label::new(&url).selectable(true));
                if ui.button("Buka di browser").clicked() {
                    open_browser(&url);
                }
                ui.add_space(6.0);
                ui.label(format!("Perangkat terhubung: {clients}"));
                ui.heading(format!("Kode join: {join_code}"));
                ui.small("Perangkat yang membuka IP secara manual cukup ketik 4 digit ini menggantikan token panjang.");
                ui.label(format!("Token akses: {token}"));
                if ui.button("Salin token").clicked() {
                    ctx.copy_text(token.clone());
                }
                ui.add_space(8.0);
                ui.small("Hanya di WiFi/LAN tepercaya. Lalu lintas tidak terenkripsi (TLS belum tersedia di versi ini).");
                ui.small("iPhone tetap Offline? Aktifkan Settings → Privasi & Keamanan → Jaringan Lokal untuk Safari/WebKit, satu WiFi yang sama (bukan jaringan Guest).");
            } else {
                ui.add_space(12.0);
                ui.small("Klik Mulai Server, lalu pindai QR dengan HP di jaringan WiFi yang sama.");
            }
        });
    }
}

fn make_tray() -> Result<(tray_icon::TrayIcon, String, String), Box<dyn std::error::Error>> {
    use tray_icon::menu::{Menu, MenuItem};
    let show = MenuItem::new("Tampilkan KyoShare", true, None);
    let quit = MenuItem::new("Berhenti", true, None);
    let menu = Menu::new();
    menu.append(&show)?;
    menu.append(&quit)?;
    let icon = tray_icon::Icon::from_rgba(tray_rgba(), 32, 32)?;
    let tray = tray_icon::TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("KyoShare")
        .with_icon(icon)
        .build()?;
    Ok((tray, show.id().0.clone(), quit.id().0.clone()))
}

/// 32x32 tray icon: the logo K drawn from the same segment geometry as assets/logo.svg.
fn tray_rgba() -> Vec<u8> {
    let (w, h) = (32usize, 32usize);
    let dark = [10u8, 21, 18, 255];
    let fg = [52u8, 211, 153, 255];
    let seg = |x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((x - (ax + t * dx)).powi(2) + (y - (ay + t * dy)).powi(2)).sqrt()
    };
    let mut px = vec![0u8; w * h * 4];
    for yy in 0..h {
        for xx in 0..w {
            let (x, y) = (xx as f32 + 0.5, yy as f32 + 0.5);
            let d = seg(x, y, 11.0, 8.0, 11.0, 24.0)
                .min(seg(x, y, 12.0, 16.0, 20.6, 8.9))
                .min(seg(x, y, 12.0, 17.0, 21.2, 23.8));
            let node = ((x - 21.6).powi(2) + (y - 8.7).powi(2)).sqrt()
                .min(((x - 22.1).powi(2) + (y - 24.8).powi(2)).sqrt());
            let c = if node < 0.9 {
                dark
            } else if d < 1.7 || node < 2.1 {
                fg
            } else {
                dark
            };
            let i = (yy * w + xx) * 4;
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
            .with_title("KyoShare"),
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
