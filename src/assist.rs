//! Procés AGPS complet: temps + posició + almanac + efemèrides, i verificació posterior.
//!
//! * u-blox 7: missatges AID (AID-INI, AID-ALM, AID-EPH, AID-HUI).
//! * u-blox M8 / M10: missatges MGA (MGA-INI, MGA-GPS-ALM, AssistNow en format MGA) i
//!   memòria cau amb la base de dades de navegació del receptor (MGA-DBD).

use crate::agps::{self, ApproxPos};
use crate::config::{self, AidCache};
use crate::gpsd::Link;
use crate::state::Level;
use crate::ubx::{self, Gen, Msg};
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
        log(link, Level::Info, tr!("Descarregant almanac GPS (YUMA, USCG Navcen)…"));
        match agps::download_text(agps::YUMA_URL) {
            Ok(t) if !agps::parse_yuma(&t).is_empty() => {
                let _ = std::fs::write(&path, &t);
            }
            Ok(_) => log(link, Level::Warn, tr!("Almanac descarregat però buit o il·legible")),
            Err(e) => log(link, Level::Warn, tr!("No s'ha pogut descarregar l'almanac: {}", e)),
        }
    }
    let alm = std::fs::read_to_string(&path).map(|t| agps::parse_yuma(&t)).unwrap_or_default();
    link.state.lock().unwrap().almanac = alm.clone();
    alm
}

/// Sistemes actius per demanar a AssistNow (format del servei: gps,glo,gal,bds,qzss).
fn assistnow_gnss(link: &Link, generation: Gen) -> String {
    let st = link.state.lock().unwrap();
    let mut v: Vec<&str> = Vec::new();
    if generation.uses_valset() {
        use ubx::key::*;
        for (k, n) in [
            (SIGNAL_GPS_ENA, "gps"),
            (SIGNAL_GLO_ENA, "glo"),
            (SIGNAL_GAL_ENA, "gal"),
            (SIGNAL_BDS_ENA, "bds"),
            (SIGNAL_QZSS_ENA, "qzss"),
        ] {
            if st.valcfg.get(&k).copied().unwrap_or(0) != 0 {
                v.push(n);
            }
        }
    } else {
        for b in st.gnss_blocks.iter().filter(|b| b.enabled) {
            match b.gnss_id {
                0 => v.push("gps"),
                2 => v.push("gal"),
                3 => v.push("bds"),
                5 => v.push("qzss"),
                6 => v.push("glo"),
                _ => {}
            }
        }
    }
    if v.is_empty() {
        "gps,gal,glo,bds,qzss".into()
    } else {
        v.join(",")
    }
}

/// Activa les confirmacions del receptor per als missatges d'assistència.
fn enable_ack_aiding(link: &Link, generation: Gen) {
    if generation.uses_valset() {
        let on = link.state.lock().unwrap().valcfg.get(&ubx::key::NAVSPG_ACKAIDING).copied() == Some(1);
        if !on {
            link.send(&ubx::valset(&[(ubx::key::NAVSPG_ACKAIDING, 1)]), tr!("Activar confirmació d'aiding"), true);
            std::thread::sleep(Duration::from_millis(300));
            link.send(&ubx::valget(&ubx::key::READ), "poll", false);
        }
        return;
    }
    let navx5 = link.state.lock().unwrap().cfg_navx5.clone();
    if let Some(p) = navx5 {
        if p.get(17) != Some(&1) {
            if let Some(m) = ubx::cfg_navx5_modify(&p, None, Some(true)) {
                link.send(&m, tr!("Activar confirmació d'aiding"), true);
                std::thread::sleep(Duration::from_millis(300));
                link.send(&ubx::poll(ubx::CLS_CFG, ubx::CFG_NAVX5), "poll", false);
            }
        }
    }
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
    }
    let generation = match link.generation() {
        Gen::Unknown => link.detect_gen(2000),
        g => g,
    };
    let mga = generation.uses_mga();
    log(
        &link,
        Level::Info,
        tr!("Inici de l'assistència AGPS ({}, missatges {})", generation.label(), if mga { "MGA" } else { "AID" }),
    );

    // 1. Demanar ACK per als missatges d'assistència (per poder verificar-los)
    enable_ack_aiding(&link, generation);

    // 2. Posició aproximada
    let mut pos = opts.pos;
    if pos.is_none() && opts.use_ip {
        log(&link, Level::Info, tr!("Obtenint posició aproximada per IP…"));
        match agps::ip_geolocate() {
            Ok(p) => {
                log(&link, Level::Ok, tr!("Posició IP: {:.3}, {:.3} (±50 km)", p.lat, p.lon));
                pos = Some(p);
            }
            Err(e) => log(&link, Level::Warn, tr!("Geolocalització IP fallida: {}", e)),
        }
    }

    // 3. Temps + posició
    let ntp = agps::ntp_synced();
    let tacc_s: u16 = if ntp { 1 } else { 10 };
    let mut sent = 0usize;
    let ok = if mga {
        let mut ok = link.send(&agps::mga_ini_time(tacc_s), "MGA-INI-TIME", false);
        if let Some(p) = pos {
            std::thread::sleep(Duration::from_millis(30));
            ok &= link.send(&agps::mga_ini_pos(p), "MGA-INI-POS", false);
            sent += 1;
        }
        ok
    } else {
        link.send(&agps::aid_ini(pos, tacc_s as u32 * 1000), "AID-INI", true)
    };
    if ok {
        sent += 1;
        log(
            &link,
            Level::Ok,
            match pos {
                Some(p) => tr!(
                    "Temps (±{} s{}) i posició ({:.4}, {:.4} ±{:.0} km) enviats",
                    tacc_s,
                    if ntp { ", NTP" } else { tr!(", sense NTP") },
                    p.lat,
                    p.lon,
                    p.acc_m / 1000.0
                ),
                None => tr!("Temps enviat (±{} s); cap posició aproximada disponible", tacc_s),
            },
        );
    }
    std::thread::sleep(Duration::from_millis(200));

    // 4. Efemèrides via AssistNow Online (si hi ha testimoni)
    let mut have_online = false;
    if !opts.token.trim().is_empty() {
        let gnss = if mga { assistnow_gnss(&link, generation) } else { "gps".into() };
        log(&link, Level::Info, tr!("Descarregant AssistNow Online (u-blox, {})…", gnss));
        match agps::assistnow_online(&opts.token, pos, mga, &gnss) {
            Ok(msgs) => {
                let neph = msgs
                    .iter()
                    .filter(|m| (m.class == ubx::CLS_AID && m.id == ubx::AID_EPH) || (m.class == ubx::CLS_MGA && m.payload.first() == Some(&0x01) && m.id != ubx::MGA_INI))
                    .count();
                let n = link.send_many(&msgs, !mga);
                sent += n;
                have_online = neph > 0;
                log(&link, Level::Ok, tr!("AssistNow: {} missatges enviats ({} efemèrides)", n, neph));
            }
            Err(e) => log(&link, Level::Error, format!("AssistNow Online: {e}")),
        }
    }

    // 5. Almanac GPS
    if !have_online {
        let alm = load_almanac(&link, opts.force_alm_download);
        if alm.is_empty() {
            log(&link, Level::Warn, tr!("Cap almanac disponible"));
        } else {
            let msgs: Vec<Msg> = alm.iter().map(|a| if mga { agps::mga_gps_alm(a) } else { agps::aid_alm(a) }).collect();
            let n = link.send_many(&msgs, !mga);
            sent += n;
            log(&link, Level::Ok, tr!("Almanac de {} satèl·lits enviat (setmana GPS {})", n, alm[0].week));
        }
    }

    // 6. Dades desades del receptor
    if !have_online && opts.use_cache {
        let cache = AidCache::load();
        if mga {
            let age = chrono::Utc::now().timestamp() - cache.dbd_unix;
            let hw = link.state.lock().unwrap().mon_ver.get(1).cloned().unwrap_or_default();
            if !cache.dbd.is_empty() && age < 4 * 3600 && cache.dbd_hw == hw {
                let msgs: Vec<Msg> = cache
                    .dbd
                    .iter()
                    .filter_map(|h| config::unhex(h))
                    .map(|p| Msg { class: ubx::CLS_MGA, id: ubx::MGA_DBD, payload: p })
                    .collect();
                let n = link.send_many(&msgs, false);
                sent += n;
                log(&link, Level::Ok, tr!("Base de dades de navegació restaurada ({} blocs, de fa {} min)", n, age / 60));
            } else if !cache.dbd.is_empty() {
                log(&link, Level::Info, tr!("La base de dades de navegació desada és antiga o d'un altre receptor"));
            }
        } else {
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
                log(&link, Level::Ok, tr!("{} efemèrides vigents restaurades de la memòria cau", n));
            } else if !cache.eph.is_empty() {
                log(&link, Level::Info, tr!("Les efemèrides desades ja han caducat (> 4 h)"));
            }
        }
    }

    // 7. Verificació
    std::thread::sleep(Duration::from_millis(1500));
    if !mga {
        link.poll_aid();
    }
    std::thread::sleep(Duration::from_secs(3));
    let mut st = link.state.lock().unwrap();
    let (nalm, neph) = if mga {
        let gps = st.sv.iter().filter(|s| s.gnss == 0);
        (gps.clone().filter(|s| s.alm).count(), st.sv.iter().filter(|s| s.eph).count())
    } else {
        (st.rx_alm.len(), st.rx_eph.len())
    };
    let summary = tr!(
        "{} missatges enviats · {} acceptats / {} rebutjats · al receptor: {} almanacs GPS, {} efemèrides",
        sent, st.aid_acks, st.aid_naks, nalm, neph
    );
    let lvl = if st.aid_naks > 0 { Level::Warn } else { Level::Ok };
    st.log(lvl, tr!("AGPS completat: {}", summary));
    st.agps_summary = summary;
    st.agps_last = Some(chrono::Local::now());
    st.agps_busy = false;
    if !st.fix.has_fix() {
        st.start_ttff(tr!("després d'AGPS"));
    }
}

/// Desa les dades de navegació del receptor per restaurar-les a la propera connexió.
/// u-blox 7: efemèrides (AID-EPH) vigents. M8/M10: base de dades de navegació (MGA-DBD).
pub fn save_cache(link: &Link) -> usize {
    let mga = link.generation().uses_mga();
    link.poll_aid();
    std::thread::sleep(Duration::from_secs(4));
    let mut st = link.state.lock().unwrap();
    let mut cache = AidCache::load();
    if mga {
        st.dbd_collect = false;
        let n = st.dbd.len();
        if n > 0 {
            cache.dbd = st.dbd.iter().map(|p| config::hex(p)).collect();
            cache.dbd_unix = chrono::Utc::now().timestamp();
            cache.dbd_hw = st.mon_ver.get(1).cloned().unwrap_or_default();
            cache.save();
        }
        return n;
    }
    let eph: Vec<String> = st.rx_eph.values().filter(|p| agps::eph_usable(p)).map(|p| config::hex(p)).collect();
    let n = eph.len();
    if n > 0 {
        cache.saved_unix = chrono::Utc::now().timestamp();
        cache.eph = eph;
        cache.hui = st.rx_hui.as_deref().map(config::hex);
        cache.save();
    }
    n
}
