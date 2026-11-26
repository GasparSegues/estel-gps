#![allow(dead_code)]
#[macro_use]
mod i18n;
mod agps;
mod app;
mod assist;
mod clock;
mod config;
mod gpsd;
mod state;
mod translations;
mod ubx;

use std::sync::{Arc, Mutex};

/// Versió completa: la de packaging/version.sh si es compila amb ESTEL_VERSION, si no la de Cargo.toml.
pub const VERSION: &str = match option_env!("ESTEL_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("estel-gps {VERSION}");
        return Ok(());
    }
    let mut cfg = config::Config::load();
    i18n::apply(&cfg.language);
    // --direct[=/dev/ttyACM0] o --gpsd forcen el mode de connexió (sense desar-lo)
    for a in &args {
        if a == "--gpsd" {
            cfg.connection = "gpsd".into();
        } else if a == "--direct" {
            cfg.connection = "direct".into();
        } else if let Some(p) = a.strip_prefix("--direct=") {
            cfg.connection = "direct".into();
            cfg.serial_device = p.into();
        }
    }
    let st = Arc::new(Mutex::new(state::State::default()));

    // Mode de prova per terminal: executa l'AGPS i mostra el resultat
    if args.iter().any(|a| a == "--monitor") {
        // Mode text: mostra l'estat cada 2 s (útil per provar la connexió)
        let _link = gpsd::Link::start(st.clone(), cfg.conn(), Arc::new(|| {}));
        let secs: u64 = args.iter().find_map(|a| a.strip_prefix("--secs=")?.parse().ok()).unwrap_or(20);
        let mut shown = 0;
        for _ in 0..secs / 2 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let s = st.lock().unwrap();
            for l in s.log.iter().skip(shown) {
                println!("{} [{:?}] {}", l.time.format("%H:%M:%S"), l.level, l.text);
            }
            shown = s.log.len();
            let rx = s.sats.iter().filter(|x| x.ss > 0.0).count();
            println!(
                "  fix={} temps={:?} lat={:?} lon={:?} sats={} rebuts={} hdop={:?} dispositiu={:?} ver={:?} agc={:?}",
                s.fix.mode_text(), s.fix.time, s.fix.lat, s.fix.lon, s.sats.len(), rx, s.dops.hdop,
                s.device.as_ref().map(|d| d.path.rsplit('/').next().unwrap_or("").to_string()),
                s.mon_ver.first(), s.monhw.as_ref().map(|h| h.agc)
            );
            println!("  generació={:?} sv={} navsat={}", s.generation, s.sv.len(), s.has_nav_sat
            );
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--agps-test") {
        let link = gpsd::Link::start(st.clone(), cfg.conn(), Arc::new(|| {}));
        std::thread::sleep(std::time::Duration::from_secs(4));
        let pos = cfg.last_fix.as_ref().map(|f| agps::ApproxPos { lat: f.lat, lon: f.lon, alt: f.alt, acc_m: 1000.0 });
        assist::run(
            link,
            assist::Options {
                pos,
                use_ip: args.iter().any(|a| a == "--ip"),
                token: cfg.assistnow_token.clone(),
                use_cache: cfg.cache_eph,
                force_alm_download: false,
            },
        );
        for l in &st.lock().unwrap().log {
            println!("{} [{:?}] {}", l.time.format("%H:%M:%S"), l.level, l.text);
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Estel GPS")
            .with_app_id("estel-gps")
            .with_inner_size([1440.0, 920.0])
            .with_min_inner_size([1000.0, 680.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Estel GPS",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let link = gpsd::Link::start(st.clone(), cfg.conn(), Arc::new(move || ctx.request_repaint()));
            Ok(Box::new(app::App::new(cc, st, link, cfg)))
        }),
    )
}
