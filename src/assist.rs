//! Procés AGPS complet: temps + posició + almanac + efemèrides, i verificació posterior.

use crate::agps::{self, ApproxPos};
use crate::config::{self, AidCache};
use crate::gpsd::Link;
use crate::state::Level;
use crate::ubx::{self, Msg};
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub pos: Option<ApproxPos>,
    pub use_ip: bool,
    pub token: String,
    pub use_cache: bool,
    pub force_alm_download: bool,
}

fn log(link: &Link, l: Level, t: impl Into<String>) {
    link.state.lock().unwrap().log(l, t);
}

/// Obté l'almanac YUMA (memòria cau de menys de 24 h, si no el descarrega).
pub fn load_almanac(link: &Link, force: bool) -> Vec<agps::Almanac> {
    let path = config::yuma_path();
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(24 * 3600))
        .unwrap_or(false);
    if force || !fresh {
        log(link, Level::Info, "Descarregant almanac GPS (YUMA, USCG Navcen)…");
        match agps::download_text(agps::YUMA_URL) {
            Ok(t) if !agps::parse_yuma(&t).is_empty() => {
                let _ = std::fs::write(&path, &t);
            }
            Ok(_) => log(link, Level::Warn, "Almanac descarregat però buit o il·legible"),
            Err(e) => log(link, Level::Warn, format!("No s'ha pogut descarregar l'almanac: {e}")),
        }
    }
    let alm = std::fs::read_to_string(&path).map(|t| agps::parse_yuma(&t)).unwrap_or_default();
    link.state.lock().unwrap().almanac = alm.clone();
    alm
}

pub fn run(link: Link, opts: Options) {
    {
        let mut st = link.state.lock().unwrap();
        if st.agps_busy {
            return;
        }
        st.agps_busy = true;
        st.aid_acks = 0;
        st.aid_naks = 0;
        st.log(Level::Info, "Inici de l'assistència AGPS");
    }

    // 1. Demanar ACK per als missatges AID (per poder verificar-los)
    let navx5 = link.state.lock().unwrap().cfg_navx5.clone();
    if let Some(p) = navx5 {
        if p.get(17) != Some(&1) {
            if let Some(m) = ubx::cfg_navx5_modify(&p, None, Some(true)) {
                link.send(&m, "Activar confirmació d'aiding", true);
                std::thread::sleep(Duration::from_millis(300));
                link.send(&ubx::poll(ubx::CLS_CFG, ubx::CFG_NAVX5), "poll", false);
            }
        }
    }

    // 2. Posició aproximada
    let mut pos = opts.pos;
    if pos.is_none() && opts.use_ip {
        log(&link, Level::Info, "Obtenint posició aproximada per IP…");
        match agps::ip_geolocate() {
            Ok(p) => {
                log(&link, Level::Ok, format!("Posició IP: {:.3}, {:.3} (±50 km)", p.lat, p.lon));
                pos = Some(p);
            }
            Err(e) => log(&link, Level::Warn, format!("Geolocalització IP fallida: {e}")),
        }
    }

    // 3. Temps + posició
    let ntp = agps::ntp_synced();
    let tacc = if ntp { 1000 } else { 10_000 };
    let mut sent = 0usize;
    if link.send(&agps::aid_ini(pos, tacc), "AID-INI", true) {
        sent += 1;
        log(
            &link,
            Level::Ok,
            match pos {
                Some(p) => format!(
                    "Temps (±{} s{}) i posició ({:.4}, {:.4} ±{:.0} km) enviats",
                    tacc / 1000,
                    if ntp { ", NTP" } else { ", sense NTP" },
                    p.lat,
                    p.lon,
                    p.acc_m / 1000.0
                ),
                None => format!("Temps enviat (±{} s); cap posició aproximada disponible", tacc / 1000),
            },
        );
    }
    std::thread::sleep(Duration::from_millis(200));

    // 4. Efemèrides via AssistNow Online (si hi ha testimoni)
    let mut have_online = false;
    if !opts.token.trim().is_empty() {
        log(&link, Level::Info, "Descarregant AssistNow Online (u-blox)…");
        match agps::assistnow_online(&opts.token, pos) {
            Ok(msgs) => {
                let neph = msgs.iter().filter(|m| m.id == ubx::AID_EPH).count();
                let n = link.send_many(&msgs, true);
                sent += n;
                have_online = neph > 0;
                log(&link, Level::Ok, format!("AssistNow: {n} missatges enviats ({neph} efemèrides)"));
            }
            Err(e) => log(&link, Level::Error, format!("AssistNow Online: {e}")),
        }
    }

    // 5. Almanac
    if !have_online {
        let alm = load_almanac(&link, opts.force_alm_download);
        if alm.is_empty() {
            log(&link, Level::Warn, "Cap almanac disponible");
        } else {
            let msgs: Vec<Msg> = alm.iter().map(agps::aid_alm).collect();
            let n = link.send_many(&msgs, true);
            sent += n;
            log(&link, Level::Ok, format!("Almanac de {n} satèl·lits enviat (setmana GPS {})", alm[0].week));
        }
    }

    // 6. Efemèrides desades
    if !have_online && opts.use_cache {
        let cache = AidCache::load();
        let msgs: Vec<Msg> = cache
            .eph
            .iter()
            .filter_map(|h| config::unhex(h))
            .filter(|p| agps::eph_usable(p))
            .map(|p| Msg { class: ubx::CLS_AID, id: ubx::AID_EPH, payload: p })
            .collect();
        if !msgs.is_empty() {
            if let Some(h) = cache.hui.as_deref().and_then(config::unhex) {
                link.send(&Msg { class: ubx::CLS_AID, id: ubx::AID_HUI, payload: h }, "AID-HUI", true);
            }
            let n = link.send_many(&msgs, true);
            sent += n;
            log(&link, Level::Ok, format!("{n} efemèrides vigents restaurades de la memòria cau"));
        } else if !cache.eph.is_empty() {
            log(&link, Level::Info, "Les efemèrides desades ja han caducat (> 4 h)");
        }
    }

    // 7. Verificació
    std::thread::sleep(Duration::from_millis(1500));
    link.poll_aid();
    std::thread::sleep(Duration::from_secs(3));
    let mut st = link.state.lock().unwrap();
    let summary = format!(
        "{} missatges enviats · {} ACK / {} NAK · al receptor: {} almanacs, {} efemèrides",
        sent,
        st.aid_acks,
        st.aid_naks,
        st.rx_alm.len(),
        st.rx_eph.len()
    );
    let lvl = if st.aid_naks > 0 { Level::Warn } else { Level::Ok };
    st.log(lvl, format!("AGPS completat: {summary}"));
    st.agps_summary = summary;
    st.agps_last = Some(chrono::Local::now());
    st.agps_busy = false;
    if !st.fix.has_fix() {
        st.start_ttff("després d'AGPS");
    }
}

/// Llegeix les efemèrides del receptor i desa les vigents a disc (per a la propera arrencada).
pub fn save_cache(link: &Link) -> usize {
    link.poll_aid();
    std::thread::sleep(Duration::from_secs(4));
    let st = link.state.lock().unwrap();
    let eph: Vec<String> = st
        .rx_eph
        .values()
        .filter(|p| agps::eph_usable(p))
        .map(|p| config::hex(p))
        .collect();
    let n = eph.len();
    if n > 0 {
        AidCache { saved_unix: chrono::Utc::now().timestamp(), eph, hui: st.rx_hui.as_deref().map(config::hex) }
            .save();
    }
    n
}
