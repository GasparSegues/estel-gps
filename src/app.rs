//! Interfície gràfica (egui).

use crate::agps::{self, ApproxPos, Predicted};
use crate::assist;
use crate::config::{Config, LastFix};
use crate::gpsd::{Link, Shared};
use crate::state::{Level, Sat, State};
use crate::ubx::{self, Gen, Restart, SbasMode, SvStatus};
use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use walkers::{HttpOptions, HttpTiles, Map, MapMemory, lat_lon};

// ---------- Paleta ----------
const BG: Color32 = Color32::from_rgb(0x0b, 0x10, 0x17);
const PANEL: Color32 = Color32::from_rgb(0x11, 0x17, 0x20);
const CARD: Color32 = Color32::from_rgb(0x18, 0x20, 0x2c);
const BORDER: Color32 = Color32::from_rgb(0x26, 0x31, 0x40);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xed, 0xf3);
const MUTED: Color32 = Color32::from_rgb(0x8b, 0x98, 0xa8);
const ACCENT: Color32 = Color32::from_rgb(0x38, 0xbd, 0xf8);
const GREEN: Color32 = Color32::from_rgb(0x34, 0xd3, 0x99);
const YELLOW: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);
const ORANGE: Color32 = Color32::from_rgb(0xfb, 0x92, 0x3c);
const RED: Color32 = Color32::from_rgb(0xf8, 0x71, 0x71);
const PURPLE: Color32 = Color32::from_rgb(0xa7, 0x8b, 0xfa);
const PINK: Color32 = Color32::from_rgb(0xf4, 0x72, 0xb6);

fn snr_color(ss: f64) -> Color32 {
    if ss <= 0.0 {
        Color32::from_rgb(0x4b, 0x55, 0x63)
    } else if ss < 20.0 {
        RED
    } else if ss < 28.0 {
        ORANGE
    } else if ss < 35.0 {
        YELLOW
    } else {
        GREEN
    }
}

fn gnss_color(g: u8) -> Color32 {
    match g {
        0 => ACCENT,
        1 => PURPLE,
        5 => PINK,
        6 => ORANGE,
        _ => MUTED,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Map,
    Sky,
    Signal,
    Survey,
    Agps,
    Receiver,
    Log,
}

impl Tab {
    const ALL: [Tab; 8] =
        [Tab::Dashboard, Tab::Map, Tab::Sky, Tab::Signal, Tab::Survey, Tab::Agps, Tab::Receiver, Tab::Log];
    fn title(self) -> &'static str {
        match self {
            Tab::Dashboard => "Tauler",
            Tab::Map => "Mapa",
            Tab::Sky => "Cel",
            Tab::Signal => "Senyal",
            Tab::Survey => "Precisió",
            Tab::Agps => "AGPS",
            Tab::Receiver => "Receptor",
            Tab::Log => "Registre",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PosSource {
    LastFix,
    Manual,
    Ip,
}

pub struct App {
    st: Shared,
    link: Link,
    cfg: Config,
    tab: Tab,
    tiles_osm: HttpTiles,
    tiles_topo: HttpTiles,
    map_mem: MapMemory,
    map_follow: bool,
    started: Instant,
    last_cfg_save: Instant,
    last_eph_save: Instant,
    auto_agps_done: bool,
    device_seen: Option<Instant>,
    lost_since: Option<Instant>,
    ttff_started: bool,
    pos_source: PosSource,
    manual: [String; 3],
    show_token: bool,
    status_msg: String,
    /// mode de connexió desat (les opcions --direct/--gpsd no es desen)
    conn_saved: (String, String, u32),
    ports: Vec<String>,
    /// esperant que l'usuari faci clic al mapa per marcar on és
    mark_mode: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, st: Shared, link: Link, cfg: Config) -> Self {
        setup_style(&cc.egui_ctx);
        let opts = || HttpOptions {
            cache: Some(crate::config::cache_dir().join("tiles")),
            user_agent: Some(walkers::HeaderValue::from_static("estel-gps/0.1 (Linux desktop GNSS monitor)")),
            ..Default::default()
        };
        let tiles_osm = HttpTiles::with_options(walkers::sources::OpenStreetMap, opts(), cc.egui_ctx.clone());
        let tiles_topo = HttpTiles::with_options(
            walkers::sources::OpenTopoMap(walkers::sources::OpenTopoServer::A),
            opts(),
            cc.egui_ctx.clone(),
        );
        let mut map_mem = MapMemory::default();
        let _ = map_mem.set_zoom(if cfg.last_fix.is_some() { 15.0 } else if cfg.manual_pos.is_some() { 12.0 } else { 8.0 });

        // almanac per a la predicció (memòria cau o descàrrega si és antic)
        let l = link.clone();
        std::thread::spawn(move || {
            assist::load_almanac(&l, false);
        });

        let manual = match cfg.manual_pos {
            Some((a, b, c)) => [format!("{a:.5}"), format!("{b:.5}"), format!("{c:.0}")],
            None => [String::new(), String::new(), String::new()],
        };
        let pos_source = if cfg.manual_pos.is_some() && cfg.last_fix.is_none() {
            PosSource::Manual
        } else if cfg.use_ip_geoloc && cfg.last_fix.is_none() {
            PosSource::Ip
        } else {
            PosSource::LastFix
        };
        App {
            st,
            link,
            cfg,
            tab: std::env::args()
                .find_map(|a| a.strip_prefix("--tab=").map(str::to_lowercase))
                .and_then(|t| Tab::ALL.into_iter().find(|x| x.title().to_lowercase() == t))
                .unwrap_or(Tab::Dashboard),
            tiles_osm,
            tiles_topo,
            map_mem,
            map_follow: true,
            started: Instant::now(),
            last_cfg_save: Instant::now(),
            last_eph_save: Instant::now(),
            auto_agps_done: false,
            device_seen: None,
            lost_since: None,
            ttff_started: false,
            pos_source,
            manual,
            show_token: false,
            status_msg: String::new(),
            conn_saved: {
                let c = Config::load();
                (c.connection, c.serial_device, c.serial_baud)
            },
            ports: crate::gpsd::list_serial_ports(),
            mark_mode: false,
        }
    }

    fn save_cfg(&self) {
        let mut c = self.cfg.clone();
        (c.connection, c.serial_device, c.serial_baud) = self.conn_saved.clone();
        c.save();
    }

    /// Torna a obrir l'aplicació (per aplicar el canvi de connexió).
    fn restart(&self, ui: &Ui) {
        self.save_cfg();
        if let Ok(exe) = std::env::current_exe() {
            let args: Vec<String> = std::env::args()
                .skip(1)
                .filter(|a| a != "--direct" && a != "--gpsd" && !a.starts_with("--direct=") && !a.starts_with("--tab="))
                .chain(std::iter::once("--tab=receptor".to_string()))
                .collect();
            let _ = std::process::Command::new(exe).args(args).spawn();
        }
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Posició manual (escrita o marcada al mapa) com a posició aproximada.
    fn manual_approx(&self) -> Option<ApproxPos> {
        self.cfg.manual_pos.map(|(a, b, c)| ApproxPos {
            lat: a,
            lon: b,
            alt: (!self.cfg.manual_from_map).then_some(c),
            acc_m: self.cfg.manual_acc_m.unwrap_or(2_000.0),
        })
    }

    /// Desa la posició marcada al mapa i, si cal, envia l'AGPS de seguida.
    fn set_manual_from_map(&mut self, lat: f64, lon: f64, acc_m: f64) {
        self.cfg.manual_pos = Some((lat, lon, 0.0));
        self.cfg.manual_from_map = true;
        self.cfg.manual_acc_m = Some(acc_m);
        self.pos_source = PosSource::Manual;
        self.manual = [format!("{lat:.5}"), format!("{lon:.5}"), String::new()];
        self.mark_mode = false;
        self.save_cfg();
        let (has_fix, has_dev, busy) = {
            let st = self.st.lock().unwrap();
            (st.fix.has_fix(), st.device.is_some(), st.agps_busy)
        };
        let acc_txt = if acc_m >= 1000.0 { format!("±{:.1} km", acc_m / 1000.0) } else { format!("±{acc_m:.0} m") };
        self.st.lock().unwrap().log(Level::Ok, format!("Posició aproximada marcada al mapa: {lat:.5}, {lon:.5} ({acc_txt})"));
        self.status_msg = format!("Posició aproximada desada ({acc_txt}).");
        if !has_fix && has_dev && !busy {
            self.status_msg += " S'envia l'AGPS al receptor…";
            self.run_agps(false);
        } else if has_fix {
            self.status_msg += " El receptor ja té posició pròpia.";
        }
    }

    fn approx_pos(&self) -> Option<ApproxPos> {
        let st = self.st.lock().unwrap();
        if st.fix.has_fix() {
            return Some(ApproxPos { lat: st.fix.lat?, lon: st.fix.lon?, alt: st.fix.alt_hae, acc_m: 100.0 });
        }
        drop(st);
        match self.pos_source {
            PosSource::Manual => self.manual_approx(),
            PosSource::Ip => None,
            PosSource::LastFix => self.cfg.last_fix.as_ref().map(|f| {
                let age = chrono::Utc::now().timestamp() - f.unix;
                ApproxPos { lat: f.lat, lon: f.lon, alt: f.alt, acc_m: if age < 86_400 { 1_000.0 } else { 10_000.0 } }
            }),
        }
        .or_else(|| self.manual_approx())
    }

    fn run_agps(&self, force_alm: bool) {
        let opts = assist::Options {
            pos: self.approx_pos(),
            use_ip: self.pos_source == PosSource::Ip || (self.cfg.use_ip_geoloc && self.approx_pos().is_none()),
            token: self.cfg.assistnow_token.clone(),
            use_cache: self.cfg.cache_eph,
            force_alm_download: force_alm,
        };
        let l = self.link.clone();
        std::thread::spawn(move || assist::run(l, opts));
    }

    fn send(&self, msg: ubx::Msg, label: &str) {
        let l = self.link.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            l.send(&msg, &label, true);
            std::thread::sleep(Duration::from_millis(400));
            l.poll_config();
        });
    }

    /// Tasques periòdiques: AGPS automàtic, desar última posició, desar efemèrides.
    fn housekeeping(&mut self) {
        let (has_dev, alive, has_fix, navx5, lat, lon, alt, mode) = {
            let st = self.st.lock().unwrap();
            (
                st.device.is_some() && st.raw_connected,
                st.alive(),
                st.fix.has_fix(),
                st.cfg_navx5.is_some(),
                st.fix.lat,
                st.fix.lon,
                st.fix.alt_msl,
                st.fix.mode,
            )
        };
        if has_dev && self.device_seen.is_none() {
            self.device_seen = Some(Instant::now());
        }
        if !has_dev {
            self.device_seen = None;
        }
        // si el receptor ha estat inactiu un temps, es considera reconnectat → nou AGPS
        if alive {
            if self.lost_since.map(|t| t.elapsed() > Duration::from_secs(10)).unwrap_or(false) {
                self.auto_agps_done = false;
                self.st.lock().unwrap().start_ttff("reconnexió");
            }
            self.lost_since = None;
        } else if self.lost_since.is_none() && self.started.elapsed() > Duration::from_secs(5) {
            self.lost_since = Some(Instant::now());
        }
        if has_dev && !self.ttff_started {
            self.ttff_started = true;
            if !has_fix {
                self.st.lock().unwrap().start_ttff("arrencada");
            }
        }
        if let Some(t) = self.device_seen {
            if !self.auto_agps_done && self.cfg.auto_agps && (navx5 || t.elapsed() > Duration::from_secs(6)) {
                self.auto_agps_done = true;
                if !has_fix {
                    self.run_agps(false);
                } else {
                    self.st.lock().unwrap().log(Level::Info, "El receptor ja té posició: no cal AGPS");
                }
            }
        }
        if has_fix && self.last_cfg_save.elapsed() > Duration::from_secs(60) {
            if let (Some(lat), Some(lon)) = (lat, lon) {
                self.cfg.last_fix = Some(LastFix { lat, lon, alt, unix: chrono::Utc::now().timestamp() });
                self.save_cfg();
            }
            self.last_cfg_save = Instant::now();
        }
        if has_fix && mode == 3 && self.cfg.cache_eph && self.last_eph_save.elapsed() > Duration::from_secs(600) {
            self.last_eph_save = Instant::now();
            let l = self.link.clone();
            std::thread::spawn(move || {
                let n = assist::save_cache(&l);
                if n > 0 {
                    l.state.lock().unwrap().log(Level::Info, format!("{n} efemèrides desades per a la propera arrencada"));
                }
            });
        }
    }
}

fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = CARD;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(0x1d, 0x26, 0x33);
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.window_corner_radius = CornerRadius::same(12);
    v.window_stroke = Stroke::new(1.0, BORDER);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(7);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x22, 0x2c, 0x3a);
    v.widgets.inactive.bg_fill = Color32::from_rgb(0x22, 0x2c, 0x3a);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2b, 0x38, 0x4a);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));
    v.widgets.active.weak_bg_fill = ACCENT.gamma_multiply(0.45);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        use egui::{FontFamily::*, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(11.5, Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(19.0, Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, Monospace));
    });
}

// ---------- Ajudes de format ----------

fn opt(v: Option<f64>, dec: usize, unit: &str) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{x:.dec$}{unit}"),
        _ => "—".into(),
    }
}

fn dms(v: f64, pos: char, neg: char) -> String {
    let h = if v >= 0.0 { pos } else { neg };
    let a = v.abs();
    let d = a.floor();
    let m = ((a - d) * 60.0).floor();
    let s = (a - d - m / 60.0) * 3600.0;
    format!("{d:.0}° {m:02.0}' {s:05.2}\" {h}")
}

fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                if !title.is_empty() {
                    ui.label(RichText::new(title.to_uppercase()).size(11.5).color(MUTED).strong());
                    ui.add_space(4.0);
                }
                add(ui)
            })
            .inner
        })
        .inner
}

fn chip(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(color).strong().size(13.0));
        });
}

fn kv(ui: &mut Ui, k: &str, v: impl Into<String>) {
    ui.label(RichText::new(k).color(MUTED));
    ui.label(RichText::new(v.into()).monospace().color(TEXT));
    ui.end_row();
}

fn meter(ui: &mut Ui, label: &str, frac: f32, text: String, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(text).monospace());
        });
    });
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(3), BORDER);
    let mut f = r;
    f.set_width(r.width() * frac.clamp(0.0, 1.0));
    p.rect_filled(f, CornerRadius::same(3), color);
    ui.add_space(4.0);
}

// ---------- Dibuix: cel ----------

struct SkyData<'a> {
    sats: &'a [Sat],
    svinfo: &'a HashMap<(u8, u32), SvStatus>,
    predicted: &'a [Predicted],
    trails: &'a HashMap<String, std::collections::VecDeque<(f64, f64)>>,
}

fn sky_plot(ui: &mut Ui, size: f32, d: &SkyData) {
    let (resp, painter) = ui.allocate_painter(Vec2::splat(size), Sense::hover());
    let rect = resp.rect;
    let c = rect.center();
    let r = size * 0.5 - 22.0;
    let to_xy = |az: f64, el: f64| -> Pos2 {
        let rr = r * (90.0 - el.clamp(0.0, 90.0)) as f32 / 90.0;
        let a = (az as f32).to_radians();
        pos2(c.x + rr * a.sin(), c.y - rr * a.cos())
    };
    painter.circle_filled(c, r, Color32::from_rgb(0x0e, 0x15, 0x1f));
    for (el, w) in [(0.0, 1.5), (30.0, 1.0), (60.0, 1.0)] {
        painter.circle_stroke(c, r * (90.0 - el) / 90.0, Stroke::new(w, BORDER));
    }
    for az in (0..360).step_by(30) {
        let a = (az as f32).to_radians();
        let col = if az % 90 == 0 { BORDER } else { BORDER.gamma_multiply(0.55) };
        painter.line_segment([c, pos2(c.x + r * a.sin(), c.y - r * a.cos())], Stroke::new(1.0, col));
    }
    for (t, az) in [("N", 0.0f32), ("E", 90.0), ("S", 180.0), ("O", 270.0)] {
        let a = az.to_radians();
        painter.text(
            pos2(c.x + (r + 12.0) * a.sin(), c.y - (r + 12.0) * a.cos()),
            Align2::CENTER_CENTER,
            t,
            FontId::proportional(13.0),
            if t == "N" { ACCENT } else { MUTED },
        );
    }
    for el in [30.0f32, 60.0] {
        painter.text(
            pos2(c.x + 3.0, c.y - r * (90.0 - el) / 90.0 + 2.0),
            Align2::LEFT_TOP,
            format!("{el:.0}°"),
            FontId::proportional(10.0),
            MUTED.gamma_multiply(0.7),
        );
    }
    // traces
    for (_, tr) in d.trails.iter() {
        for &(az, el) in tr.iter() {
            painter.circle_filled(to_xy(az, el), 1.2, ACCENT.gamma_multiply(0.25));
        }
    }
    // predits (almanac) que no es reben
    let received: std::collections::HashSet<u32> =
        d.sats.iter().filter(|s| s.gnss == 0 && s.el.is_some()).map(|s| s.svid).collect();
    for p in d.predicted {
        if received.contains(&p.prn) {
            continue;
        }
        let q = to_xy(p.az, p.el);
        let col = if p.healthy { MUTED.gamma_multiply(0.8) } else { RED.gamma_multiply(0.6) };
        for k in 0..12 {
            let a = k as f32 * std::f32::consts::TAU / 12.0;
            painter.circle_filled(q + vec2(11.0 * a.cos(), 11.0 * a.sin()), 1.1, col);
        }
        painter.text(q, Align2::CENTER_CENTER, format!("G{}", p.prn), FontId::proportional(10.5), col);
    }
    // satèl·lits rebuts
    let mut hovered: Option<String> = None;
    for s in d.sats {
        let (Some(az), Some(el)) = (s.az, s.el) else { continue };
        if el < 0.0 {
            continue;
        }
        let q = to_xy(az, el);
        let col = snr_color(s.ss);
        let rad = 13.0;
        if s.used {
            painter.circle_filled(q, rad, col.gamma_multiply(0.9));
            painter.circle_stroke(q, rad + 2.5, Stroke::new(1.5, col.gamma_multiply(0.5)));
        } else {
            painter.circle_filled(q, rad, col.gamma_multiply(0.18));
            painter.circle_stroke(q, rad, Stroke::new(1.5, col));
        }
        painter.circle_filled(q + vec2(rad * 0.7, -rad * 0.7), 3.5, gnss_color(s.gnss));
        painter.text(
            q,
            Align2::CENTER_CENTER,
            s.label(),
            FontId::proportional(10.5),
            if s.used { Color32::from_rgb(0x08, 0x10, 0x18) } else { TEXT },
        );
        if let Some(h) = resp.hover_pos() {
            if h.distance(q) < rad {
                let flags = d.svinfo.get(&(s.gnss, s.svid));
                hovered = Some(format!(
                    "{} ({})\nAzimut {az:.0}°  Elevació {el:.0}°\nSenyal {:.0} dB-Hz{}\n{}",
                    s.label(),
                    s.constellation(),
                    s.ss,
                    if s.used { " · en ús" } else { "" },
                    flags
                        .map(|f| format!(
                            "Estat: {} · Efem: {} · Alm: {}",
                            f.quality_text(),
                            if f.has_eph() { "sí" } else { "no" },
                            if f.has_alm() { "sí" } else { "no" }
                        ))
                        .unwrap_or_default()
                ));
            }
        }
    }
    if d.predicted.is_empty() && !d.sats.iter().any(|s| s.el.is_some()) {
        painter.text(
            c + vec2(0.0, r * 0.55),
            Align2::CENTER_CENTER,
            "Sense posició aproximada: no es pot\npreveure on són els satèl·lits (pestanya AGPS)",
            FontId::proportional(11.5),
            MUTED,
        );
    }
    if let Some(t) = hovered {
        resp.on_hover_text(t);
    }
}

fn signal_bars(ui: &mut Ui, size: Vec2, sats: &[Sat], svinfo: &HashMap<(u8, u32), SvStatus>) {
    let (resp, painter) = ui.allocate_painter(size, Sense::hover());
    let rect = resp.rect.shrink2(vec2(6.0, 4.0));
    let top = rect.top() + 16.0;
    let bottom = rect.bottom() - 34.0;
    let h = bottom - top;
    let maxdb = 55.0f32;
    for db in [10.0f32, 20.0, 30.0, 40.0, 50.0] {
        let y = bottom - h * db / maxdb;
        painter.line_segment([pos2(rect.left() + 22.0, y), pos2(rect.right(), y)], Stroke::new(1.0, BORDER.gamma_multiply(0.6)));
        painter.text(pos2(rect.left(), y), Align2::LEFT_CENTER, format!("{db:.0}"), FontId::proportional(10.0), MUTED);
    }
    let mut list: Vec<&Sat> = sats.iter().collect();
    list.sort_by_key(|s| (s.gnss, s.svid));
    if list.is_empty() {
        painter.text(rect.center(), Align2::CENTER_CENTER, "Cap satèl·lit en seguiment", FontId::proportional(14.0), MUTED);
        return;
    }
    let left = rect.left() + 26.0;
    let n = list.len().max(8) as f32;
    let slot = (rect.right() - left) / n;
    let bw = (slot * 0.62).min(34.0);
    let mut tip = None;
    for (i, s) in list.iter().enumerate() {
        let x = left + slot * (i as f32 + 0.5);
        let ss = s.ss as f32;
        let bh = h * (ss / maxdb).clamp(0.0, 1.0);
        let col = snr_color(s.ss);
        let bar = Rect::from_min_max(pos2(x - bw / 2.0, bottom - bh.max(2.0)), pos2(x + bw / 2.0, bottom));
        painter.rect_filled(bar, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, if s.used { col } else { col.gamma_multiply(0.35) });
        if !s.used && ss > 0.0 {
            painter.rect_stroke(bar, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, Stroke::new(1.0, col), egui::StrokeKind::Inside);
        }
        if ss > 0.0 {
            painter.text(pos2(x, bar.top() - 2.0), Align2::CENTER_BOTTOM, format!("{ss:.0}"), FontId::proportional(10.5), TEXT);
        }
        painter.text(pos2(x, bottom + 4.0), Align2::CENTER_TOP, s.label(), FontId::proportional(11.0), gnss_color(s.gnss));
        if let Some(f) = svinfo.get(&(s.gnss, s.svid)) {
            let y = bottom + 20.0;
            let dot = |dx: f32, on: bool, c: Color32| {
                if on {
                    painter.circle_filled(pos2(x + dx, y + 4.0), 3.0, c);
                } else {
                    painter.circle_stroke(pos2(x + dx, y + 4.0), 2.5, Stroke::new(1.0, BORDER));
                }
            };
            dot(-5.0, f.has_eph(), GREEN);
            dot(5.0, f.has_alm(), ACCENT);
        }
        if resp.hover_pos().map(|p| (p.x - x).abs() < slot / 2.0).unwrap_or(false) {
            tip = Some(format!(
                "{} ({}) — {:.0} dB-Hz{}\nVerd: efemèride  ·  Blau: almanac",
                s.label(),
                s.constellation(),
                s.ss,
                if s.used { " · en ús" } else { "" }
            ));
        }
    }
    if let Some(t) = tip {
        resp.on_hover_text(t);
    }
}

/// (satèl·lits GPS amb almanac, satèl·lits amb efemèride) segons el que diu el receptor.
fn assist_counts(st: &State) -> (usize, usize) {
    if st.generation.uses_mga() {
        (
            st.sv.iter().filter(|s| s.gnss == 0 && s.alm).count(),
            st.sv.iter().filter(|s| s.eph).count(),
        )
    } else {
        (st.rx_alm.len(), st.rx_eph.len())
    }
}

// ---------- Estadístiques de precisió ----------

struct Survey {
    n: usize,
    lat: f64,
    lon: f64,
    alt: f64,
    sd_e: f64,
    sd_n: f64,
    sd_u: f64,
    cep50: f64,
    cep95: f64,
    drms2: f64,
    pts: Vec<[f64; 2]>,
}

fn survey(data: &std::collections::VecDeque<(f64, f64, f64)>) -> Option<Survey> {
    let n = data.len();
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let lat = data.iter().map(|p| p.0).sum::<f64>() / nf;
    let lon = data.iter().map(|p| p.1).sum::<f64>() / nf;
    let alts: Vec<f64> = data.iter().map(|p| p.2).filter(|a| a.is_finite()).collect();
    let alt = if alts.is_empty() { f64::NAN } else { alts.iter().sum::<f64>() / alts.len() as f64 };
    let kx = 111_320.0 * lat.to_radians().cos();
    let ky = 110_540.0;
    let pts: Vec<[f64; 2]> = data.iter().map(|p| [(p.1 - lon) * kx, (p.0 - lat) * ky]).collect();
    let sd = |f: &dyn Fn(&[f64; 2]) -> f64| (pts.iter().map(|p| f(p).powi(2)).sum::<f64>() / (nf - 1.0)).sqrt();
    let sd_e = sd(&|p| p[0]);
    let sd_n = sd(&|p| p[1]);
    let sd_u = if alts.len() > 1 {
        (alts.iter().map(|a| (a - alt).powi(2)).sum::<f64>() / (alts.len() as f64 - 1.0)).sqrt()
    } else {
        f64::NAN
    };
    let mut d: Vec<f64> = pts.iter().map(|p| p[0].hypot(p[1])).collect();
    d.sort_by(|a, b| a.total_cmp(b));
    let pct = |q: f64| d[((nf - 1.0) * q).round() as usize];
    Some(Survey {
        n,
        lat,
        lon,
        alt,
        sd_e,
        sd_n,
        sd_u,
        cep50: pct(0.5),
        cep95: pct(0.95),
        drms2: 2.0 * (sd_e * sd_e + sd_n * sd_n).sqrt(),
        pts,
    })
}

fn circle_pts(r: f64) -> Vec<[f64; 2]> {
    (0..=72).map(|k| {
        let a = k as f64 * std::f64::consts::TAU / 72.0;
        [r * a.cos(), r * a.sin()]
    })
    .collect()
}

fn export_gpx(track: &[crate::state::TrackPoint]) -> Result<std::path::PathBuf, String> {
    let dir = dirs::document_dir().or_else(dirs::home_dir).ok_or("sense carpeta d'usuari")?.join("Estel GPS");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("traca-{}.gpx", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"Estel GPS\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n<trk><name>Estel GPS</name><trkseg>\n",
    );
    for p in track {
        s += &format!("<trkpt lat=\"{:.8}\" lon=\"{:.8}\">", p.lat, p.lon);
        if let Some(a) = p.alt {
            s += &format!("<ele>{a:.2}</ele>");
        }
        s += &format!("<time>{}</time>", p.t.format("%Y-%m-%dT%H:%M:%SZ"));
        if let Some(e) = p.eph {
            s += &format!("<hdop>{:.1}</hdop>", e / 5.0);
        }
        s += "</trkpt>\n";
    }
    s += "</trkseg></trk>\n</gpx>\n";
    std::fs::write(&path, s).map_err(|e| e.to_string())?;
    Ok(path)
}

// ---------- Aplicació ----------

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        self.housekeeping();

        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 10)))
            .show(ui, |ui| self.top_bar(ui));

        egui::Panel::left("left")
            .resizable(false)
            .exact_size(300.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::same(12)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| self.left_panel(ui));
            });

        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(12)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for t in Tab::ALL {
                        let sel = self.tab == t;
                        let txt = RichText::new(t.title()).size(14.5).color(if sel { BG } else { TEXT });
                        let b = egui::Button::new(txt)
                            .fill(if sel { ACCENT } else { CARD })
                            .stroke(Stroke::new(1.0, if sel { ACCENT } else { BORDER }))
                            .corner_radius(CornerRadius::same(18))
                            .min_size(vec2(0.0, 30.0));
                        if ui.add(b).clicked() {
                            self.tab = t;
                        }
                    }
                });
                ui.add_space(8.0);
                match self.tab {
                    Tab::Dashboard => self.tab_dashboard(ui),
                    Tab::Map => self.tab_map(ui),
                    Tab::Sky => self.tab_sky(ui),
                    Tab::Signal => self.tab_signal(ui),
                    Tab::Survey => self.tab_survey(ui),
                    Tab::Agps => self.tab_agps(ui),
                    Tab::Receiver => self.tab_receiver(ui),
                    Tab::Log => self.tab_log(ui),
                }
            });
    }

    fn on_exit(&mut self) {
        let st = self.st.lock().unwrap();
        if st.fix.has_fix() {
            if let (Some(lat), Some(lon)) = (st.fix.lat, st.fix.lon) {
                self.cfg.last_fix = Some(LastFix { lat, lon, alt: st.fix.alt_msl, unix: chrono::Utc::now().timestamp() });
            }
        }
        drop(st);
        self.save_cfg();
    }
}

impl App {
    fn top_bar(&mut self, ui: &mut Ui) {
        let st = self.st.lock().unwrap();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            let p = ui.painter();
            p.circle_stroke(r.center(), 11.0, Stroke::new(1.5, ACCENT.gamma_multiply(0.5)));
            p.circle_stroke(r.center(), 6.0, Stroke::new(1.5, ACCENT));
            p.circle_filled(r.center(), 2.5, ACCENT);
            p.circle_filled(r.center() + vec2(7.8, -7.8), 2.5, GREEN);
            ui.label(RichText::new("Estel GPS").size(20.0).strong());
            ui.add_space(14.0);
            let (t, c) = if !st.json_connected {
                (if st.direct { "port sèrie no disponible" } else { "gpsd desconnectat" }, RED)
            } else if st.device.is_none() {
                ("cap receptor", ORANGE)
            } else if !st.alive() {
                ("receptor en silenci", ORANGE)
            } else if st.direct {
                ("receptor actiu · directe", GREEN)
            } else {
                ("receptor actiu · gpsd", GREEN)
            };
            chip(ui, t, c);
            let fc = match st.fix.mode {
                3 => GREEN,
                2 => YELLOW,
                _ => RED,
            };
            chip(ui, st.fix.mode_text(), fc);
            let used = st.sats.iter().filter(|s| s.used).count();
            let rx = st.sats.iter().filter(|s| s.ss > 0.0).count();
            chip(ui, &format!("{used} en ús · {rx} rebuts · {} canals", st.sats.len()), ACCENT);
            if let Some(h) = st.dops.hdop {
                if st.fix.has_fix() {
                    chip(ui, &format!("HDOP {h:.1}"), if h < 2.0 { GREEN } else if h < 5.0 { YELLOW } else { ORANGE });
                }
            }
            match (st.ttff, st.ttff_start) {
                (Some(d), _) => chip(ui, &format!("TTFF {:.0} s ({})", d.as_secs_f64(), st.ttff_label), PURPLE),
                (None, Some(t0)) if !st.fix.has_fix() => {
                    chip(ui, &format!("Cercant… {:.0} s", t0.elapsed().as_secs_f64()), MUTED)
                }
                _ => {}
            }
            if st.agps_busy {
                ui.add(egui::Spinner::new().color(ACCENT));
                ui.label(RichText::new("AGPS…").color(ACCENT));
            }
            if ui.available_width() > 190.0 { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let utc = if st.fix.mode >= 2 {
                    st.fix.time.as_deref().and_then(|t| t.get(11..19)).map(|t| format!("{t} UTC (GPS)"))
                } else {
                    None
                }
                .unwrap_or_else(|| format!("{} UTC (sistema)", chrono::Utc::now().format("%H:%M:%S")));
                ui.label(RichText::new(utc).monospace().color(MUTED));
            }); }
        });
    }

    fn left_panel(&mut self, ui: &mut Ui) {
        let st = self.st.lock().unwrap();
        let f = st.fix.clone();
        card(ui, "Posició", |ui| {
            if f.has_fix() {
                let (lat, lon) = (f.lat.unwrap(), f.lon.unwrap());
                ui.label(RichText::new(format!("{lat:.7}°")).size(22.0).monospace().strong());
                ui.label(RichText::new(format!("{lon:.7}°")).size(22.0).monospace().strong());
                ui.label(RichText::new(format!("{}   {}", dms(lat, 'N', 'S'), dms(lon, 'E', 'O'))).color(MUTED).size(12.0));
                ui.horizontal(|ui| {
                    if ui.small_button("Copia").clicked() {
                        ui.ctx().copy_text(format!("{lat:.7}, {lon:.7}"));
                    }
                    if ui.small_button("Obre a OpenStreetMap").clicked() {
                        let url = format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=18/{lat:.6}/{lon:.6}");
                        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
                    }
                });
            } else {
                ui.label(RichText::new("Sense posició").size(20.0).color(MUTED));
                ui.label(RichText::new("Calen ≥ 4 satèl·lits amb senyal (≥ 3 per a 2D).").color(MUTED).size(12.0));
            }
            ui.add_space(4.0);
            egui::Grid::new("pos").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                kv(ui, "Altitud (nivell del mar)", opt(f.alt_msl, 1, " m"));
                kv(ui, "Altitud elipsoidal", opt(f.alt_hae, 1, " m"));
                kv(ui, "Velocitat", opt(f.speed.map(|s| s * 3.6), 1, " km/h"));
                kv(ui, "Rumb", opt(f.track, 0, "°"));
                kv(ui, "Velocitat vertical", opt(f.climb, 2, " m/s"));
            });
        });
        ui.add_space(8.0);
        card(ui, "Precisió estimada", |ui| {
            egui::Grid::new("prec").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                kv(ui, "Horitzontal (95%)", opt(f.eph, 1, " m"));
                kv(ui, "Vertical (95%)", opt(f.epv, 1, " m"));
                kv(ui, "Velocitat", opt(f.eps, 2, " m/s"));
                kv(ui, "Temps", opt(f.ept, 3, " s"));
                kv(ui, "HDOP / VDOP", format!("{} / {}", opt(st.dops.hdop, 2, ""), opt(st.dops.vdop, 2, "")));
                kv(ui, "PDOP / GDOP", format!("{} / {}", opt(st.dops.pdop, 2, ""), opt(st.dops.gdop, 2, "")));
            });
        });
        ui.add_space(8.0);
        card(ui, "Receptor", |ui| {
            match &st.device {
                Some(d) => {
                    ui.label(RichText::new(if d.driver.is_empty() { "Receptor GNSS" } else { &d.driver }).strong());
                    ui.label(RichText::new(&d.subtype).color(MUTED).size(12.0));
                    ui.label(RichText::new(d.path.rsplit('/').next().unwrap_or("")).color(MUTED).size(10.5));
                }
                None => {
                    ui.label(RichText::new("Cap receptor detectat").color(ORANGE));
                }
            }
            if let Some(h) = &st.monhw {
                ui.add_space(6.0);
                meter(ui, "AGC (guany)", h.agc as f32 / 8191.0, format!("{:.0}%", h.agc as f32 / 81.91), ACCENT);
                meter(ui, "Soroll", (h.noise as f32 / 250.0).min(1.0), format!("{}", h.noise), MUTED);
                let jc = if h.jam_ind < 50 { GREEN } else if h.jam_ind < 120 { YELLOW } else { RED };
                meter(ui, "Interferència (CW)", h.jam_ind as f32 / 255.0, format!("{}/255", h.jam_ind), jc);
                egui::Grid::new("hw").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    kv(ui, "Antena", h.antenna_text().to_string());
                    kv(
                        ui,
                        "Alimentació antena",
                        match h.antenna_power {
                            0 => "apagada",
                            1 => "activa",
                            _ => "—",
                        },
                    );
                });
            }
            ui.add_space(4.0);
            let (na, ne) = assist_counts(&st);
            ui.label(RichText::new(format!("{} · almanac GPS: {na}/32 · efemèrides: {ne}", st.generation.label())).size(12.0).color(MUTED));
        });
    }

    fn sky_inputs(&self, st: &State) -> (HashMap<(u8, u32), SvStatus>, Vec<Predicted>) {
        let svinfo: HashMap<(u8, u32), SvStatus> = st.sv.iter().map(|s| ((s.gnss, s.svid), s.clone())).collect();
        let predicted = match self.observer_from(st) {
            Some((la, lo, h)) => agps::predict_visible(&st.almanac, la, lo, h),
            None => vec![],
        };
        (svinfo, predicted)
    }

    fn observer_from(&self, st: &State) -> Option<(f64, f64, f64)> {
        if st.fix.has_fix() {
            return Some((st.fix.lat?, st.fix.lon?, st.fix.alt_hae.unwrap_or(0.0)));
        }
        if self.pos_source == PosSource::Manual && self.cfg.manual_pos.is_some() {
            return self.cfg.manual_pos;
        }
        self.cfg
            .last_fix
            .as_ref()
            .map(|f| (f.lat, f.lon, f.alt.unwrap_or(0.0)))
            .or(self.cfg.manual_pos)
    }

    fn tab_dashboard(&mut self, ui: &mut Ui) {
        let avail = ui.available_size();
        let top_h = (avail.y * 0.52).max(300.0);
        let sky = top_h.min(avail.x * 0.42);
        {
            let st = self.st.lock().unwrap();
            let (svinfo, predicted) = self.sky_inputs(&st);
            ui.horizontal(|ui| {
                ui.allocate_ui(vec2(sky + 26.0, top_h), |ui| {
                    card(ui, "Vista del cel", |ui| {
                        sky_plot(ui, sky - 40.0, &SkyData { sats: &st.sats, svinfo: &svinfo, predicted: &predicted, trails: &st.sky_trail })
                    });
                });
                ui.allocate_ui(vec2(ui.available_width(), top_h), |ui| {
                    card(ui, "Intensitat del senyal (dB-Hz)", |ui| {
                        let w = ui.available_width();
                        signal_bars(ui, vec2(w, sky - 40.0), &st.sats, &svinfo);
                    });
                });
            });
        }
        ui.add_space(8.0);
        if !self.status_msg.is_empty() {
            ui.label(RichText::new(&self.status_msg).color(GREEN).size(12.0));
        }
        self.map_view(ui, false);
    }

    fn map_view(&mut self, ui: &mut Ui, full: bool) {
        let (fix, track, eph) = {
            let st = self.st.lock().unwrap();
            let pts: Vec<(f64, f64)> = st.track.iter().rev().take(20_000).map(|p| (p.lat, p.lon)).collect();
            (st.fix.clone(), pts, st.fix.eph)
        };
        let known = fix.has_fix() || self.cfg.last_fix.is_some() || self.cfg.manual_pos.is_some();
        let manual = self.cfg.manual_pos.map(|(a, b, _)| lat_lon(a, b));
        let manual_acc = self.cfg.manual_acc_m.unwrap_or(2_000.0);
        let manual_is_center = !fix.has_fix() && self.pos_source == PosSource::Manual && manual.is_some();
        let mark_mode = self.mark_mode;
        let center = if fix.has_fix() {
            lat_lon(fix.lat.unwrap(), fix.lon.unwrap())
        } else if manual_is_center {
            manual.unwrap()
        } else if let Some(f) = &self.cfg.last_fix {
            lat_lon(f.lat, f.lon)
        } else if let Some((a, b, _)) = self.cfg.manual_pos {
            lat_lon(a, b)
        } else {
            lat_lon(41.82, 2.55)
        };
        egui::Frame::new()
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(12))
            .show(ui, |ui| {
                let tiles: &mut HttpTiles = if self.cfg.map_topo { &mut self.tiles_topo } else { &mut self.tiles_osm };
                let has = fix.has_fix();
                let resp = Map::new(Some(tiles), &mut self.map_mem, center).show(ui, |ui, mresp, proj, _mem| {
                    let p = ui.painter();
                    // posició aproximada marcada a mà (per a l'AGPS)
                    if let Some(m) = manual {
                        if !has {
                            let q = proj.project(m).to_pos2();
                            let r = manual_acc as f32 * proj.scale_pixel_per_meter(m);
                            if r > 8.0 {
                                p.circle_filled(q, r, ORANGE.gamma_multiply(0.12));
                                p.circle_stroke(q, r, Stroke::new(1.0, ORANGE.gamma_multiply(0.7)));
                            }
                            p.line_segment([q, q - vec2(0.0, 22.0)], Stroke::new(2.5, ORANGE));
                            p.circle_filled(q - vec2(0.0, 26.0), 7.0, ORANGE);
                            p.circle_filled(q - vec2(0.0, 26.0), 2.5, Color32::WHITE);
                            p.circle_filled(q, 2.5, ORANGE);
                            p.text(
                                q + vec2(10.0, -26.0),
                                Align2::LEFT_CENTER,
                                "posició aproximada (AGPS)",
                                FontId::proportional(12.0),
                                Color32::from_rgb(60, 40, 10),
                            );
                        }
                    }
                    // marcar on soc: clic (en mode marcar) o clic dret
                    let mut marked = None;
                    if mark_mode && mresp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                    if (mark_mode && mresp.clicked()) || mresp.secondary_clicked() {
                        if let Some(pt) = mresp.interact_pointer_pos() {
                            let g = proj.unproject(pt.to_vec2());
                            // incertesa segons el zoom: ~40 píxels del mapa
                            let acc = (40.0 / proj.scale_pixel_per_meter(g) as f64).clamp(50.0, 50_000.0);
                            marked = Some((g.y(), g.x(), acc));
                        }
                    }
                    if track.len() > 1 {
                        let line: Vec<Pos2> = track.iter().rev().map(|&(a, b)| proj.project(lat_lon(a, b)).to_pos2()).collect();
                        p.add(egui::Shape::line(line, Stroke::new(3.0, PURPLE)));
                    }
                    let c = proj.project(center).to_pos2();
                    if has {
                        if let Some(e) = eph {
                            let r = e as f32 * proj.scale_pixel_per_meter(center);
                            if r > 6.0 {
                                p.circle_filled(c, r, ACCENT.gamma_multiply(0.15));
                                p.circle_stroke(c, r, Stroke::new(1.0, ACCENT.gamma_multiply(0.6)));
                            }
                        }
                        if let (Some(tr), Some(sp)) = (fix.track, fix.speed) {
                            if sp > 0.7 {
                                let a = (tr as f32).to_radians();
                                p.arrow(c, vec2(a.sin(), -a.cos()) * 30.0, Stroke::new(3.0, ACCENT));
                            }
                        }
                        p.circle_filled(c, 9.0, Color32::WHITE);
                        p.circle_filled(c, 6.5, ACCENT);
                    } else if known && !manual_is_center {
                        p.circle_stroke(c, 9.0, Stroke::new(2.0, MUTED));
                        p.text(c + vec2(0.0, 14.0), Align2::CENTER_TOP, "última posició coneguda", FontId::proportional(12.0), Color32::from_rgb(40, 40, 40));
                    }
                    marked
                });
                if let Some((la, lo, acc)) = resp.inner {
                    self.set_manual_from_map(la, lo, acc);
                }
                if self.mark_mode && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.mark_mode = false;
                }
                // controls superposats
                let r = resp.response.rect;
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(r.min + vec2(10.0, 10.0), vec2(r.width() - 20.0, 40.0))));
                child.horizontal(|ui| {
                    let mk = |t: &str| egui::Button::new(RichText::new(t).color(TEXT)).fill(PANEL.gamma_multiply(0.92));
                    if ui.add(mk("+")).clicked() {
                        let _ = self.map_mem.zoom_in();
                    }
                    if ui.add(mk("−")).clicked() {
                        let _ = self.map_mem.zoom_out();
                    }
                    if self.map_mem.detached().is_some() && ui.add(mk("Centra a la posició")).clicked() {
                        self.map_mem.follow_my_position();
                    }
                    let mb = egui::Button::new(RichText::new(if self.mark_mode { "Fes clic on ets…" } else { "Marca on soc" }).color(if self.mark_mode { BG } else { TEXT }))
                        .fill(if self.mark_mode { ORANGE } else { PANEL.gamma_multiply(0.92) });
                    if ui
                        .add(mb)
                        .on_hover_text("Marca al mapa on ets aproximadament: el receptor rep aquesta posició per l'AGPS i troba abans els satèl·lits.\nTambé pots fer clic dret al mapa en qualsevol moment. Esc per cancel·lar.")
                        .clicked()
                    {
                        self.mark_mode = !self.mark_mode;
                    }
                    if ui.add(mk(if self.cfg.map_topo { "Mapa: topogràfic" } else { "Mapa: OSM" })).clicked() {
                        self.cfg.map_topo = !self.cfg.map_topo;
                        self.save_cfg();
                    }
                    if full {
                        let mut st = self.st.lock().unwrap();
                        let rec = st.recording;
                        let label = if rec { format!("Atura gravació ({} punts)", st.track.len()) } else { "Grava traça".to_string() };
                        let b = egui::Button::new(RichText::new(label).color(if rec { BG } else { TEXT }))
                            .fill(if rec { RED } else { PANEL.gamma_multiply(0.92) });
                        if ui.add(b).clicked() {
                            st.recording = !rec;
                            let msg = if rec { "Gravació de traça aturada" } else { "Gravació de traça iniciada" };
                            st.log(Level::Info, msg);
                        }
                        if !st.track.is_empty() {
                            if ui.add(mk("Exporta GPX")).clicked() {
                                match export_gpx(&st.track) {
                                    Ok(p) => {
                                        self.status_msg = format!("Desat: {}", p.display());
                                        st.log(Level::Ok, format!("Traça exportada a {}", p.display()));
                                    }
                                    Err(e) => st.log(Level::Error, format!("Error exportant GPX: {e}")),
                                }
                            }
                            if ui.add(mk("Esborra traça")).clicked() {
                                st.track.clear();
                            }
                        }
                    }
                });
                let _ = &self.map_follow;
            });
    }

    fn tab_map(&mut self, ui: &mut Ui) {
        if !self.status_msg.is_empty() {
            ui.label(RichText::new(&self.status_msg).color(GREEN).size(12.0));
        }
        self.map_view(ui, true);
    }

    fn tab_sky(&mut self, ui: &mut Ui) {
        let st = self.st.lock().unwrap();
        let (svinfo, predicted) = self.sky_inputs(&st);
        let avail = ui.available_size();
        let sky = (avail.y - 80.0).min(avail.x * 0.48).max(260.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(sky + 26.0, avail.y), |ui| {
                card(ui, "Vista del cel", |ui| {
                    sky_plot(ui, sky - 60.0, &SkyData { sats: &st.sats, svinfo: &svinfo, predicted: &predicted, trails: &st.sky_trail });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Cercle ple: en ús  ·  contorn: rebut però no usat  ·  puntejat: previst per l'almanac, sense senyal  ·  punt de color: sistema").size(11.5).color(MUTED));
                    });
                });
            });
            ui.allocate_ui(vec2(ui.available_width(), avail.y), |ui| {
                card(ui, "Satèl·lits", |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                        egui::Grid::new("sats").striped(true).num_columns(9).spacing([14.0, 5.0]).show(ui, |ui| {
                            for h in ["Sat", "Sistema", "Azimut", "Elev.", "Senyal", "Estat", "Efem.", "Alm.", "Salut"] {
                                ui.label(RichText::new(h).color(MUTED).strong());
                            }
                            ui.end_row();
                            let mut list: Vec<&Sat> = st.sats.iter().collect();
                            list.sort_by(|a, b| b.ss.total_cmp(&a.ss).then(a.svid.cmp(&b.svid)));
                            for s in list {
                                let f = svinfo.get(&(s.gnss, s.svid));
                                ui.label(RichText::new(s.label()).strong().color(gnss_color(s.gnss)));
                                ui.label(s.constellation());
                                ui.label(opt(s.az.filter(|_| s.el.is_some()), 0, "°"));
                                ui.label(opt(s.el, 0, "°"));
                                ui.label(RichText::new(if s.ss > 0.0 { format!("{:.0} dB-Hz", s.ss) } else { "—".into() }).color(snr_color(s.ss)));
                                ui.label(if s.used { RichText::new("en ús").color(GREEN) } else { RichText::new(f.map(|f| f.quality_text()).unwrap_or("—")) });
                                let yn = |b: bool| if b { RichText::new("sí").color(GREEN) } else { RichText::new("no").color(MUTED) };
                                ui.label(f.map(|f| yn(f.has_eph())).unwrap_or(RichText::new("—")));
                                ui.label(f.map(|f| yn(f.has_alm())).unwrap_or(RichText::new("—")));
                                ui.label(match s.health {
                                    1 => RichText::new("bona").color(GREEN),
                                    2 => RichText::new("dolenta").color(RED),
                                    _ => RichText::new("desc.").color(MUTED),
                                });
                                ui.end_row();
                            }
                        });
                        if !predicted.is_empty() {
                            ui.add_space(10.0);
                            ui.label(RichText::new("PREVISIÓ DE L'ALMANAC (GPS SOBRE L'HORITZÓ)").size(11.5).color(MUTED).strong());
                            let mut p = predicted.clone();
                            p.sort_by(|a, b| b.el.total_cmp(&a.el));
                            ui.horizontal_wrapped(|ui| {
                                for x in p {
                                    let rx = st.sats.iter().any(|s| s.gnss == 0 && s.svid == x.prn && s.ss > 0.0);
                                    chip(ui, &format!("G{} {:.0}°", x.prn, x.el), if rx { GREEN } else { MUTED });
                                }
                            });
                        }
                    });
                });
            });
        });
    }

    fn tab_signal(&mut self, ui: &mut Ui) {
        let st = self.st.lock().unwrap();
        let (svinfo, _) = self.sky_inputs(&st);
        let h = ui.available_height();
        card(ui, "Intensitat actual", |ui| {
            let w = ui.available_width();
            signal_bars(ui, vec2(w, (h * 0.4).max(200.0)), &st.sats, &svinfo);
        });
        ui.add_space(8.0);
        card(ui, "Historial del senyal (últims 15 min)", |ui| {
            let now = st.t0.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            egui_plot::Plot::new("snr")
                .legend(egui_plot::Legend::default().position(egui_plot::Corner::LeftTop))
                .include_y(0.0)
                .include_y(50.0)
                .x_axis_label("segons")
                .y_axis_label("dB-Hz")
                .allow_drag(false)
                .show(ui, |pui| {
                    for (k, v) in &st.snr_hist {
                        let pts: Vec<[f64; 2]> = v.iter().map(|(t, s)| [t - now, *s]).collect();
                        pui.line(egui_plot::Line::new(k.clone(), pts).width(1.8));
                    }
                });
        });
    }

    fn tab_survey(&mut self, ui: &mut Ui) {
        let mut st = self.st.lock().unwrap();
        let s = survey(&st.survey);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Anàlisi de la dispersió de les posicions amb el receptor quiet (estil «survey»).").color(MUTED));
            if ui.button("Reinicia").clicked() {
                st.survey.clear();
            }
        });
        let Some(s) = s else {
            card(ui, "", |ui| {
                ui.label(RichText::new("Encara no hi ha prou posicions. Calen almenys 2 fixos.").color(MUTED));
            });
            return;
        };
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(320.0, ui.available_height()), |ui| {
                card(ui, "Estadístiques", |ui| {
                    egui::Grid::new("svy").num_columns(2).spacing([12.0, 5.0]).show(ui, |ui| {
                        kv(ui, "Mostres", format!("{}", s.n));
                        kv(ui, "Latitud mitjana", format!("{:.8}°", s.lat));
                        kv(ui, "Longitud mitjana", format!("{:.8}°", s.lon));
                        kv(ui, "Altitud mitjana", opt(Some(s.alt), 2, " m"));
                        kv(ui, "σ Est", format!("{:.2} m", s.sd_e));
                        kv(ui, "σ Nord", format!("{:.2} m", s.sd_n));
                        kv(ui, "σ Vertical", opt(Some(s.sd_u), 2, " m"));
                        kv(ui, "CEP 50%", format!("{:.2} m", s.cep50));
                        kv(ui, "CEP 95%", format!("{:.2} m", s.cep95));
                        kv(ui, "2DRMS", format!("{:.2} m", s.drms2));
                    });
                    ui.add_space(6.0);
                    if ui.button("Copia la posició mitjana").clicked() {
                        ui.ctx().copy_text(format!("{:.8}, {:.8}", s.lat, s.lon));
                    }
                });
            });
            card(ui, "Dispersió horitzontal (m)", |ui| {
                let n = s.pts.len();
                let recent: Vec<[f64; 2]> = s.pts[n.saturating_sub(30)..].to_vec();
                egui_plot::Plot::new("scatter")
                    .data_aspect(1.0)
                    .legend(egui_plot::Legend::default())
                    .x_axis_label("Est (m)")
                    .y_axis_label("Nord (m)")
                    .show(ui, |pui| {
                        pui.points(egui_plot::Points::new("Posicions", s.pts.clone()).radius(2.0).color(ACCENT.gamma_multiply(0.6)));
                        pui.points(egui_plot::Points::new("Últimes 30", recent).radius(3.0).color(YELLOW));
                        pui.line(egui_plot::Line::new("CEP 50%", circle_pts(s.cep50)).color(GREEN));
                        pui.line(egui_plot::Line::new("CEP 95%", circle_pts(s.cep95)).color(ORANGE));
                        pui.points(egui_plot::Points::new("Mitjana", vec![[0.0, 0.0]]).radius(5.0).color(RED));
                    });
            });
        });
    }

    fn tab_agps(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let (busy, nalm, neph, summary, last, predicted, rx_now) = {
                let st = self.st.lock().unwrap();
                let (_, pred) = self.sky_inputs(&st);
                (
                    st.agps_busy,
                    assist_counts(&st).0,
                    assist_counts(&st).1,
                    st.agps_summary.clone(),
                    st.agps_last,
                    pred,
                    st.sats.iter().filter(|s| s.ss > 0.0).count(),
                )
            };
            card(ui, "Assistència GPS (AGPS)", |ui| {
                ui.label(
                    "Un receptor USB sense bateria comença sempre «en fred»: no sap l'hora, on és ni on són els satèl·lits, \
                     i ha de descodificar l'almanac del cel (12,5 min). L'AGPS li dona per internet l'hora exacta, una posició \
                     aproximada, l'almanac i, si n'hi ha, les efemèrides, i redueix el temps de primera posició.",
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    chip(ui, &format!("Almanac al receptor: {nalm}/32"), if nalm >= 24 { GREEN } else if nalm > 0 { YELLOW } else { RED });
                    chip(ui, &format!("Efemèrides: {neph}"), if neph >= 4 { GREEN } else if neph > 0 { YELLOW } else { MUTED });
                    chip(ui, &format!("Previstos sobre l'horitzó: {} · rebuts: {rx_now}", predicted.len()), ACCENT);
                });
                if let Some(t) = last {
                    ui.label(RichText::new(format!("Última assistència: {} — {summary}", t.format("%H:%M:%S"))).color(MUTED).size(12.5));
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let b = egui::Button::new(RichText::new("Executa AGPS ara").color(BG).strong()).fill(ACCENT);
                    if ui.add_enabled(!busy, b).clicked() {
                        self.run_agps(false);
                    }
                    if ui.add_enabled(!busy, egui::Button::new("Descarrega almanac nou i envia")).clicked() {
                        self.run_agps(true);
                    }
                    if !self.st.lock().unwrap().generation.uses_mga() && ui.button("Comprova què té el receptor").clicked() {
                        let l = self.link.clone();
                        std::thread::spawn(move || l.poll_aid());
                    }
                    if ui.button("Desa efemèrides ara").clicked() {
                        let l = self.link.clone();
                        std::thread::spawn(move || {
                            let n = assist::save_cache(&l);
                            l.state.lock().unwrap().log(Level::Info, format!("{n} efemèrides vigents desades"));
                        });
                    }
                    if busy {
                        ui.add(egui::Spinner::new().color(ACCENT));
                    }
                });
            });
            ui.add_space(8.0);
            card(ui, "Posició aproximada", |ui| {
                let lf = self.cfg.last_fix.clone();
                ui.radio_value(
                    &mut self.pos_source,
                    PosSource::LastFix,
                    match &lf {
                        Some(f) => format!(
                            "Última posició coneguda ({:.4}, {:.4} — {})",
                            f.lat,
                            f.lon,
                            chrono::DateTime::from_timestamp(f.unix, 0)
                                .map(|d| d.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string())
                                .unwrap_or_default()
                        ),
                        None => "Última posició coneguda (encara cap)".into(),
                    },
                );
                ui.radio_value(&mut self.pos_source, PosSource::Manual, "Manual (escriu-la aquí o marca-la al mapa amb «Marca on soc» o clic dret)");
                if self.pos_source == PosSource::Manual {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Lat");
                        ui.add(egui::TextEdit::singleline(&mut self.manual[0]).desired_width(90.0));
                        ui.label("Lon");
                        ui.add(egui::TextEdit::singleline(&mut self.manual[1]).desired_width(90.0));
                        ui.label("Alt (m)");
                        ui.add(egui::TextEdit::singleline(&mut self.manual[2]).desired_width(60.0));
                        if ui.button("Desa").clicked() {
                            let p = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok();
                            if let (Some(a), Some(b)) = (p(&self.manual[0]), p(&self.manual[1])) {
                                self.cfg.manual_pos = Some((a, b, p(&self.manual[2]).unwrap_or(0.0)));
                                self.cfg.manual_from_map = p(&self.manual[2]).is_none();
                                self.cfg.manual_acc_m = None;
                                self.save_cfg();
                            }
                        }
                    });
                }
                ui.radio_value(&mut self.pos_source, PosSource::Ip, "Geolocalització per IP (ipapi.co / ipwho.is, ±50 km)");
                if ui
                    .checkbox(&mut self.cfg.use_ip_geoloc, "Si no hi ha cap altra posició, permet usar la geolocalització per IP")
                    .changed()
                {
                    self.save_cfg();
                }
            });
            ui.add_space(8.0);
            card(ui, "Efemèrides (u-blox AssistNow Online)", |ui| {
                ui.label(
                    "Amb un testimoni gratuït de u-blox (Thingstream > Location Services > AssistNow) es descarreguen les \
                     efemèrides actuals i el receptor pot fixar posició en pocs segons. Sense testimoni s'envien almanac, hora i posició.",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Testimoni");
                    let r = ui.add(egui::TextEdit::singleline(&mut self.cfg.assistnow_token).password(!self.show_token).desired_width(320.0));
                    if r.lost_focus() {
                        self.save_cfg();
                    }
                    ui.checkbox(&mut self.show_token, "mostra");
                    ui.hyperlink_to("Obtenir testimoni", "https://portal.thingstream.io/");
                });
            });
            ui.add_space(8.0);
            card(ui, "Automatització", |ui| {
                let mut ch = false;
                ch |= ui.checkbox(&mut self.cfg.auto_agps, "Executa l'AGPS automàticament en connectar el receptor").changed();
                ch |= ui
                    .checkbox(&mut self.cfg.cache_eph, "Desa les efemèrides del receptor cada 10 min i restaura-les en tornar-lo a connectar (< 4 h)")
                    .changed();
                if ch {
                    self.save_cfg();
                }
            });
        });
    }

    fn tab_receiver(&mut self, ui: &mut Ui) {
        let (ver, dev, gnss, sbas, nav5, navx5, rate, generation, valcfg) = {
            let st = self.st.lock().unwrap();
            (
                st.mon_ver.clone(),
                st.device.clone(),
                st.gnss_blocks.clone(),
                st.cfg_sbas.clone(),
                st.cfg_nav5.clone(),
                st.cfg_navx5.clone(),
                st.cfg_rate.clone(),
                st.generation,
                st.valcfg.clone(),
            )
        };
        use ubx::key as K;
        let kv_get = |k: u32| valcfg.get(&k).copied();
        let vs = generation.uses_valset();
        // valors actuals, independents de la generació
        let sys_keys: [(u8, u32); 6] = [
            (0, K::SIGNAL_GPS_ENA),
            (2, K::SIGNAL_GAL_ENA),
            (3, K::SIGNAL_BDS_ENA),
            (6, K::SIGNAL_GLO_ENA),
            (5, K::SIGNAL_QZSS_ENA),
            (1, K::SIGNAL_SBAS_ENA),
        ];
        let available: Vec<u8> = if vs {
            sys_keys.iter().filter(|(_, k)| valcfg.contains_key(k)).map(|x| x.0).collect()
        } else {
            gnss.iter().map(|b| b.gnss_id).collect()
        };
        let enabled: Vec<u8> = if vs {
            sys_keys.iter().filter(|(_, k)| kv_get(*k).unwrap_or(0) != 0).map(|x| x.0).collect()
        } else {
            gnss.iter().filter(|b| b.enabled).map(|b| b.gnss_id).collect()
        };
        let sbas_cur = if vs {
            match (kv_get(K::SIGNAL_SBAS_ENA), kv_get(K::SBAS_PRNSCANMASK)) {
                (Some(0), _) => Some(SbasMode::Off),
                (Some(_), Some(0)) => Some(SbasMode::Auto),
                (Some(_), Some(_)) => Some(SbasMode::Egnos),
                _ => None,
            }
        } else {
            sbas.as_ref().map(|p| {
                if p[0] & 1 == 0 {
                    SbasMode::Off
                } else if ubx::u32le(p, 4) == 0 {
                    SbasMode::Auto
                } else {
                    SbasMode::Egnos
                }
            })
        };
        let dyn_cur: Option<u8> = if vs { kv_get(K::NAVSPG_DYNMODEL).map(|v| v as u8) } else { nav5.as_ref().map(|p| p[2]) };
        let rate_cur: Option<u16> = if vs { kv_get(K::RATE_MEAS).map(|v| v as u16) } else { rate.as_ref().map(|p| ubx::u16le(p, 0)) };
        let aop_cur: Option<bool> = if vs { kv_get(K::ANA_USE_ANA).map(|v| v != 0) } else { navx5.as_ref().map(|p| p[27] & 1 == 1) };
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            card(ui, "Connexió", |ui| {
                let running_direct = self.st.lock().unwrap().direct;
                ui.label(RichText::new(format!(
                    "Ara: {}",
                    if running_direct { "connexió directa al port sèrie" } else { "a través de gpsd" }
                )).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(&mut self.conn_saved.0, "gpsd".to_string(), "gpsd (compartit amb altres programes)");
                    ui.radio_value(&mut self.conn_saved.0, "direct".to_string(), "Directa (sense gpsd)");
                });
                if self.conn_saved.0 == "direct" {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Port:");
                        let sel = if self.conn_saved.1.is_empty() { "Automàtic".to_string() } else { self.conn_saved.1.rsplit('/').next().unwrap_or("").to_string() };
                        egui::ComboBox::from_id_salt("port").selected_text(sel).width(330.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.conn_saved.1, String::new(), "Automàtic (primer u-blox trobat)");
                            for p in self.ports.clone() {
                                let short = p.rsplit('/').next().unwrap_or("").to_string();
                                ui.selectable_value(&mut self.conn_saved.1, p, short);
                            }
                        });
                        if ui.small_button("Actualitza").clicked() {
                            self.ports = crate::gpsd::list_serial_ports();
                        }
                        ui.label("Velocitat:");
                        egui::ComboBox::from_id_salt("baud").selected_text(format!("{}", self.conn_saved.2)).show_ui(ui, |ui| {
                            for b in [4800u32, 9600, 19200, 38400, 57600, 115200, 230400] {
                                ui.selectable_value(&mut self.conn_saved.2, b, format!("{b}"));
                            }
                        });
                    });
                    ui.label(RichText::new(
                        "Per USB la velocitat no importa. Cal ser al grup «uucp» i que gpsd estigui aturat \
                         (sudo systemctl stop gpsd gpsd.socket), o es repartiran les dades.",
                    ).color(MUTED).size(12.0));
                }
                let changed = (self.conn_saved.0 == "direct") != running_direct
                    || (running_direct && self.conn_saved.1 != self.cfg.serial_device)
                    || (running_direct && self.conn_saved.2 != self.cfg.serial_baud);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new("Desa i reinicia l'aplicació").color(if changed { BG } else { TEXT }))
                        .fill(if changed { ACCENT } else { CARD });
                    if ui.add(b).clicked() {
                        self.restart(ui);
                    }
                    if changed {
                        ui.label(RichText::new("cal reiniciar per aplicar el canvi").color(YELLOW).size(12.0));
                    }
                });
            });
            ui.add_space(8.0);
            card(ui, "Informació", |ui| {
                egui::Grid::new("info").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    if let Some(d) = &dev {
                        kv(ui, "Dispositiu", d.path.rsplit('/').next().unwrap_or("").chars().take(48).collect::<String>());
                        kv(ui, "Controlador", d.driver.clone());
                        kv(ui, "Velocitat sèrie", format!("{} bps", d.bps));
                    }
                    kv(ui, "Generació", generation.label().to_string());
                    for (i, v) in ver.iter().enumerate() {
                        kv(ui, if i == 0 { "Versió" } else { "" }, v.clone());
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Torna a llegir la configuració").clicked() {
                        let l = self.link.clone();
                        std::thread::spawn(move || l.poll_config());
                    }
                });
            });
            ui.add_space(8.0);
            card(ui, "Sistemes GNSS", |ui| {
                match generation {
                    Gen::M8 | Gen::M10 => {
                        ui.label(
                            RichText::new(if generation == Gen::M8 {
                                "El u-blox M8 pot seguir fins a 3 sistemes principals alhora (p. ex. GPS + Galileo + GLONASS)."
                            } else {
                                "El u-blox M10 pot seguir fins a 4 sistemes alhora; el receptor rebutja les combinacions no vàlides."
                            })
                            .color(MUTED),
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (id, name) in [(0u8, "GPS"), (2, "Galileo"), (3, "BeiDou"), (6, "GLONASS"), (5, "QZSS"), (1, "SBAS")] {
                                if !available.contains(&id) {
                                    continue;
                                }
                                let mut on = enabled.contains(&id);
                                if ui.checkbox(&mut on, name).changed() {
                                    let mut set: Vec<u8> = enabled.iter().copied().filter(|x| *x != id).collect();
                                    if on {
                                        set.push(id);
                                    }
                                    self.set_systems(generation, &set);
                                }
                            }
                            if available.is_empty() {
                                ui.label(RichText::new("(configuració no llegida)").color(MUTED));
                            }
                        });
                    }
                    _ => {
                        ui.label(RichText::new("El u-blox 7 pot seguir GPS (amb QZSS i SBAS) o GLONASS, però no tots dos alhora.").color(MUTED));
                        let gps_on = enabled.contains(&0);
                        let glo_on = enabled.contains(&6);
                        ui.horizontal_wrapped(|ui| {
                            if ui.selectable_label(gps_on && !glo_on, "GPS + QZSS + SBAS").clicked() && !(gps_on && !glo_on) {
                                self.set_systems(generation, &[0, 1, 5]);
                            }
                            if ui.selectable_label(glo_on && !gps_on, "GLONASS").clicked() && !(glo_on && !gps_on) {
                                self.set_systems(generation, &[6]);
                            }
                            if gnss.is_empty() {
                                ui.label(RichText::new("(configuració no llegida)").color(MUTED));
                            }
                        });
                    }
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("SBAS (correccions per satèl·lit):");
                    for (m, t) in [(SbasMode::Off, "Desactivat"), (SbasMode::Auto, "Automàtic"), (SbasMode::Egnos, "EGNOS (Europa)")] {
                        if ui.selectable_label(sbas_cur == Some(m), t).clicked() && sbas_cur != Some(m) {
                            let msg = if vs { ubx::valset_sbas(m) } else { ubx::cfg_sbas(m) };
                            self.send(msg, &format!("SBAS: {t}"));
                        }
                    }
                });
            });
            ui.add_space(8.0);
            card(ui, "Navegació", |ui| {
                let models = [
                    (0u8, "Portàtil"),
                    (2, "Estacionari"),
                    (3, "A peu"),
                    (4, "Automòbil"),
                    (5, "Mar"),
                    (6, "Aeri < 1g"),
                    (7, "Aeri < 2g"),
                    (8, "Aeri < 4g"),
                ];
                let cur = dyn_cur;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Model dinàmic:");
                    egui::ComboBox::from_id_salt("dyn")
                        .selected_text(cur.and_then(|c| models.iter().find(|m| m.0 == c)).map(|m| m.1).unwrap_or("—"))
                        .show_ui(ui, |ui| {
                            for (id, t) in models {
                                if ui.selectable_label(cur == Some(id), t).clicked() && cur != Some(id) {
                                    let msg = if vs { ubx::valset(&[(K::NAVSPG_DYNMODEL, id as u64)]) } else { ubx::cfg_nav5_dyn(id) };
                                    self.send(msg, &format!("Model dinàmic: {t}"));
                                }
                            }
                        });
                    ui.label(RichText::new("«Estacionari» millora la precisió si el receptor no es mou.").color(MUTED).size(12.0));
                });
                let cur_rate = rate_cur;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Freqüència d'actualització:");
                    for (ms, t) in [(1000u16, "1 Hz"), (500, "2 Hz"), (250, "4 Hz"), (200, "5 Hz")] {
                        if ui.selectable_label(cur_rate == Some(ms), t).clicked() && cur_rate != Some(ms) {
                            let msg = if vs { ubx::valset(&[(K::RATE_MEAS, ms as u64)]) } else { ubx::cfg_rate(ms) };
                            self.send(msg, &format!("Freqüència {t}"));
                        }
                    }
                });
                if let Some(mut aop) = aop_cur {
                    if ui
                        .checkbox(&mut aop, "AssistNow Autonomous (el receptor prediu òrbites a partir de les efemèrides rebudes)")
                        .changed()
                    {
                        let label = if aop { "AOP activat" } else { "AOP desactivat" };
                        if vs {
                            self.send(ubx::valset(&[(K::ANA_USE_ANA, aop as u64)]), label);
                        } else if let Some(m) = navx5.as_deref().and_then(|p| ubx::cfg_navx5_modify(p, Some(aop), None)) {
                            self.send(m, label);
                        }
                    }
                }
            });
            ui.add_space(8.0);
            card(ui, "Reinici i memòria", |ui| {
                ui.label(RichText::new("Útil per mesurar el temps de primera posició (TTFF) amb i sense AGPS.").color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    for (k, t, d) in [
                        (Restart::Hot, "Reinici en calent", "conserva-ho tot"),
                        (Restart::Warm, "Reinici tebi", "esborra efemèrides"),
                        (Restart::Cold, "Reinici en fred", "esborra-ho tot"),
                    ] {
                        if ui.button(t).on_hover_text(d).clicked() {
                            self.send(ubx::cfg_rst(k), t);
                            let mut st = self.st.lock().unwrap();
                            st.start_ttff(t);
                            st.survey.clear();
                            if k == Restart::Cold {
                                st.rx_alm.clear();
                                st.rx_eph.clear();
                            }
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Desa la configuració al receptor").clicked() {
                        self.send(ubx::cfg_save(), "Desar configuració");
                    }
                    ui.label(
                        RichText::new("Molts receptors USB barats no tenen flash ni bateria: la configuració es perd en desconnectar-los.")
                            .color(MUTED)
                            .size(12.0),
                    );
                });
            });
        });
    }

    /// Activa exactament els sistemes indicats (gnssId) segons la generació del receptor.
    fn set_systems(&self, generation: Gen, enable: &[u8]) {
        let msg = if generation.uses_valset() {
            use ubx::key as K;
            let known = self.st.lock().unwrap().valcfg.clone();
            let items: Vec<(u32, u64)> = [
                (0u8, K::SIGNAL_GPS_ENA),
                (2, K::SIGNAL_GAL_ENA),
                (3, K::SIGNAL_BDS_ENA),
                (6, K::SIGNAL_GLO_ENA),
                (5, K::SIGNAL_QZSS_ENA),
                (1, K::SIGNAL_SBAS_ENA),
            ]
            .into_iter()
            .filter(|(_, k)| known.contains_key(k))
            .map(|(id, k)| (k, enable.contains(&id) as u64))
            .collect();
            Some(ubx::valset(&items))
        } else {
            let cur = self.st.lock().unwrap().cfg_gnss.clone();
            cur.as_deref().and_then(|p| ubx::cfg_gnss_modify(p, enable))
        };
        if let Some(m) = msg {
            self.send(m, "Canvi de sistemes GNSS");
            self.st.lock().unwrap().start_ttff("canvi de GNSS");
        }
    }

    fn tab_log(&mut self, ui: &mut Ui) {
        let mut st = self.st.lock().unwrap();
        ui.horizontal(|ui| {
            if ui.button("Esborra").clicked() {
                st.log.clear();
            }
            if ui.button("Copia-ho tot").clicked() {
                let t: String = st.log.iter().map(|l| format!("{} {}\n", l.time.format("%H:%M:%S"), l.text)).collect();
                ui.ctx().copy_text(t);
            }
        });
        card(ui, "", |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).stick_to_bottom(true).show(ui, |ui| {
                for l in st.log.iter() {
                    let c = match l.level {
                        Level::Info => TEXT,
                        Level::Ok => GREEN,
                        Level::Warn => YELLOW,
                        Level::Error => RED,
                    };
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(l.time.format("%H:%M:%S").to_string()).monospace().color(MUTED));
                        ui.add(egui::Label::new(RichText::new(&l.text).color(c)).wrap());
                    });
                }
            });
        });
    }
}
