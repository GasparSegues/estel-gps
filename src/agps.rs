//! Assistència AGPS: temps, posició aproximada, almanac (YUMA), efemèrides (memòria cau i
//! u-blox AssistNow Online) i predicció de la posició dels satèl·lits al cel.

use crate::ubx::{self, Msg};
use std::f64::consts::PI;

pub const GPS_UNIX_OFFSET: i64 = 315_964_800;
pub const LEAP_SECONDS: i64 = 18;
pub const WEEK_S: i64 = 604_800;
const MU: f64 = 3.986005e14;
const OMEGA_E: f64 = 7.2921151467e-5;

pub const YUMA_URL: &str = "https://www.navcen.uscg.gov/sites/default/files/gps/almanac/current_yuma.alm";
pub const ASSISTNOW_URL: &str = "https://online-live1.services.u-blox.com/GetOnlineData.ashx";
pub const USER_AGENT: &str = concat!("estel-gps/", env!("CARGO_PKG_VERSION"));

/// Temps GPS actual en segons (des del 6-1-1980), a partir del rellotge del sistema.
pub fn gps_now() -> f64 {
    let now = chrono::Utc::now();
    (now.timestamp() - GPS_UNIX_OFFSET + LEAP_SECONDS) as f64 + now.timestamp_subsec_nanos() as f64 * 1e-9
}

pub fn gps_week_tow(gps_s: f64) -> (i64, f64) {
    let w = (gps_s / WEEK_S as f64).floor() as i64;
    (w, gps_s - (w * WEEK_S) as f64)
}

/// Comprova si el rellotge del sistema està sincronitzat per NTP.
pub fn ntp_synced() -> bool {
    std::process::Command::new("timedatectl")
        .args(["show", "-p", "NTPSynchronized", "--value"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "yes")
        .unwrap_or(false)
}

#[derive(Clone, Copy, Debug)]
pub struct ApproxPos {
    pub lat: f64,
    pub lon: f64,
    pub alt: Option<f64>,
    pub acc_m: f64,
}

/// UBX-AID-INI: posició aproximada i temps.
pub fn aid_ini(pos: Option<ApproxPos>, time_acc_ms: u32) -> Msg {
    let (wn, tow) = gps_week_tow(gps_now());
    let tow_ms = (tow * 1000.0).floor();
    let tow_ns = ((tow * 1000.0 - tow_ms) * 1e6) as i32;
    let mut p = Vec::with_capacity(48);
    let mut flags: u32 = 0x02; // temps vàlid
    match pos {
        Some(ps) => {
            flags |= 0x01 | 0x20; // posició vàlida, en format LLA
            p.extend_from_slice(&((ps.lat * 1e7).round() as i32).to_le_bytes());
            p.extend_from_slice(&((ps.lon * 1e7).round() as i32).to_le_bytes());
            match ps.alt {
                Some(a) => p.extend_from_slice(&((a * 100.0).round() as i32).to_le_bytes()),
                None => {
                    flags |= 0x40; // alçada no vàlida
                    p.extend_from_slice(&0i32.to_le_bytes());
                }
            }
            p.extend_from_slice(&((ps.acc_m * 100.0).min(u32::MAX as f64) as u32).to_le_bytes());
        }
        None => p.extend_from_slice(&[0u8; 16]),
    }
    p.extend_from_slice(&0u16.to_le_bytes()); // tmCfg
    p.extend_from_slice(&(wn as u16).to_le_bytes());
    p.extend_from_slice(&(tow_ms as u32).to_le_bytes());
    p.extend_from_slice(&tow_ns.to_le_bytes());
    p.extend_from_slice(&time_acc_ms.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes()); // tAccNs
    p.extend_from_slice(&0i32.to_le_bytes()); // clkD
    p.extend_from_slice(&0u32.to_le_bytes()); // clkDAcc
    p.extend_from_slice(&flags.to_le_bytes());
    Msg { class: ubx::CLS_AID, id: ubx::AID_INI, payload: p }
}

// ---------------- Almanac YUMA ----------------

#[derive(Clone, Debug)]
pub struct Almanac {
    pub prn: u32,
    pub health: u32,
    pub e: f64,
    pub toa: f64,
    pub i0: f64,       // rad
    pub omega_dot: f64, // rad/s
    pub sqrt_a: f64,
    pub omega0: f64, // rad
    pub w: f64,      // rad
    pub m0: f64,     // rad
    pub af0: f64,
    pub af1: f64,
    pub week: i64, // setmana GPS completa
}

pub fn parse_yuma(text: &str) -> Vec<Almanac> {
    let current_week = gps_week_tow(gps_now()).0;
    let mut out = Vec::new();
    let mut cur: Option<Almanac> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("****") {
            if let Some(a) = cur.take() {
                out.push(a);
            }
            cur = Some(Almanac {
                prn: 0, health: 0, e: 0.0, toa: 0.0, i0: 0.0, omega_dot: 0.0, sqrt_a: 0.0,
                omega0: 0.0, w: 0.0, m0: 0.0, af0: 0.0, af1: 0.0, week: 0,
            });
            continue;
        }
        let (Some(a), Some((k, v))) = (cur.as_mut(), line.split_once(':')) else { continue };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        let f = v.parse::<f64>().unwrap_or(0.0);
        if k.starts_with("id") {
            a.prn = f as u32;
        } else if k.starts_with("health") {
            a.health = v.parse::<u32>().unwrap_or(0);
        } else if k.starts_with("eccentricity") {
            a.e = f;
        } else if k.starts_with("time of applicability") {
            a.toa = f;
        } else if k.starts_with("orbital inclination") {
            a.i0 = f;
        } else if k.starts_with("rate of right ascen") {
            a.omega_dot = f;
        } else if k.starts_with("sqrt(a)") {
            a.sqrt_a = f;
        } else if k.starts_with("right ascen at week") {
            a.omega0 = f;
        } else if k.starts_with("argument of perigee") {
            a.w = f;
        } else if k.starts_with("mean anom") {
            a.m0 = f;
        } else if k.starts_with("af0") {
            a.af0 = f;
        } else if k.starts_with("af1") {
            a.af1 = f;
        } else if k.starts_with("week") {
            // la setmana YUMA és mòdul 1024: tria la setmana completa més propera a l'actual
            let w = f as i64 % 1024;
            let base = current_week - current_week.rem_euclid(1024);
            a.week = [base - 1024 + w, base + w, base + 1024 + w]
                .into_iter()
                .min_by_key(|c| (c - current_week).abs())
                .unwrap();
        }
    }
    if let Some(a) = cur {
        out.push(a);
    }
    out.retain(|a| (1..=32).contains(&a.prn) && a.sqrt_a > 1000.0);
    out
}

fn field(value: f64, scale_pow2: i32, bits: u32) -> u32 {
    let raw = (value / 2f64.powi(scale_pow2)).round() as i64;
    (raw as u64 & ((1u64 << bits) - 1)) as u32
}

/// Codifica un almanac com a UBX-AID-ALM (paraules 3-10 de la pàgina de la subtrama 4/5).
pub fn aid_alm(a: &Almanac) -> Msg {
    let sc = |rad: f64| rad / PI; // radians → semicercles
    let w3 = (1 << 22) | ((a.prn & 0x3F) << 16) | field(a.e, -21, 16);
    let w4 = (field(a.toa, 12, 8) << 16) | field(sc(a.i0) - 0.30, -19, 16);
    let w5 = (field(sc(a.omega_dot), -38, 16) << 8) | (a.health & 0xFF);
    let w6 = field(a.sqrt_a, -11, 24);
    let w7 = field(sc(a.omega0), -23, 24);
    let w8 = field(sc(a.w), -23, 24);
    let w9 = field(sc(a.m0), -23, 24);
    let af0 = field(a.af0, -20, 11);
    let af1 = field(a.af1, -38, 11);
    let w10 = ((af0 >> 3) << 16) | (af1 << 5) | ((af0 & 0x7) << 2);
    let mut p = Vec::with_capacity(40);
    p.extend_from_slice(&a.prn.to_le_bytes());
    p.extend_from_slice(&(a.week as u32).to_le_bytes());
    for w in [w3, w4, w5, w6, w7, w8, w9, w10] {
        p.extend_from_slice(&w.to_le_bytes());
    }
    Msg { class: ubx::CLS_AID, id: ubx::AID_ALM, payload: p }
}

// ---------------- Assistència MGA (u-blox M8 / M10) ----------------

/// UBX-MGA-INI-TIME_UTC: hora UTC del sistema.
pub fn mga_ini_time(time_acc_s: u16) -> Msg {
    use chrono::{Datelike, Timelike};
    let t = chrono::Utc::now();
    let mut p = vec![0x10, 0x00, 0x00, LEAP_SECONDS as u8];
    p.extend_from_slice(&(t.year() as u16).to_le_bytes());
    p.extend_from_slice(&[t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8, 0]);
    p.extend_from_slice(&t.timestamp_subsec_nanos().to_le_bytes());
    p.extend_from_slice(&time_acc_s.to_le_bytes());
    p.extend_from_slice(&[0, 0]);
    p.extend_from_slice(&0u32.to_le_bytes());
    Msg { class: ubx::CLS_MGA, id: ubx::MGA_INI, payload: p }
}

/// UBX-MGA-INI-POS_LLH: posició aproximada.
pub fn mga_ini_pos(pos: ApproxPos) -> Msg {
    let mut p = vec![0x01, 0x00, 0, 0];
    p.extend_from_slice(&((pos.lat * 1e7).round() as i32).to_le_bytes());
    p.extend_from_slice(&((pos.lon * 1e7).round() as i32).to_le_bytes());
    p.extend_from_slice(&((pos.alt.unwrap_or(0.0) * 100.0).round() as i32).to_le_bytes());
    // sense alçada coneguda s'amplia la incertesa
    let acc = if pos.alt.is_some() { pos.acc_m } else { pos.acc_m.max(2_000.0) };
    p.extend_from_slice(&((acc * 100.0).min(u32::MAX as f64) as u32).to_le_bytes());
    Msg { class: ubx::CLS_MGA, id: ubx::MGA_INI, payload: p }
}

/// UBX-MGA-GPS-ALM: almanac d'un satèl·lit GPS.
pub fn mga_gps_alm(a: &Almanac) -> Msg {
    let sc = |rad: f64| rad / PI;
    let raw = |v: f64, pow: i32| (v / 2f64.powi(pow)).round() as i64;
    let mut p = vec![0x02, 0x00, a.prn as u8, a.health as u8];
    p.extend_from_slice(&(raw(a.e, -21) as u16).to_le_bytes());
    p.push((a.week & 0xFF) as u8);
    p.push(raw(a.toa, 12) as u8);
    p.extend_from_slice(&(raw(sc(a.i0) - 0.30, -19) as i16).to_le_bytes());
    p.extend_from_slice(&(raw(sc(a.omega_dot), -38) as i16).to_le_bytes());
    p.extend_from_slice(&(raw(a.sqrt_a, -11) as u32).to_le_bytes());
    p.extend_from_slice(&(raw(sc(a.omega0), -23) as i32).to_le_bytes());
    p.extend_from_slice(&(raw(sc(a.w), -23) as i32).to_le_bytes());
    p.extend_from_slice(&(raw(sc(a.m0), -23) as i32).to_le_bytes());
    p.extend_from_slice(&(raw(a.af0, -20) as i16).to_le_bytes());
    p.extend_from_slice(&(raw(a.af1, -38) as i16).to_le_bytes());
    p.extend_from_slice(&[0, 0, 0, 0]);
    Msg { class: ubx::CLS_MGA, id: ubx::MGA_GPS, payload: p }
}

// ---------------- Efemèrides ----------------

/// Retorna (setmana mòdul 1024, toe en segons) d'un missatge AID-EPH complet.
pub fn eph_week_toe(payload: &[u8]) -> Option<(i64, f64)> {
    if payload.len() < 104 {
        return None;
    }
    let sf1w3 = ubx::u32le(payload, 8) & 0xFF_FFFF;
    let sf2w10 = ubx::u32le(payload, 8 + 32 + 28) & 0xFF_FFFF;
    let week10 = ((sf1w3 >> 14) & 0x3FF) as i64;
    let toe = ((sf2w10 >> 8) & 0xFFFF) as f64 * 16.0;
    Some((week10, toe))
}

/// Antiguitat (s) d'una efemèride respecte a ara. Positiu = toe en el passat.
pub fn eph_age(payload: &[u8]) -> Option<f64> {
    let (w10, toe) = eph_week_toe(payload)?;
    let now = gps_now();
    let cur_week = gps_week_tow(now).0;
    let base = cur_week - cur_week.rem_euclid(1024);
    let best = [base - 1024 + w10, base + w10]
        .into_iter()
        .map(|w| now - (w * WEEK_S) as f64 - toe)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))?;
    Some(best)
}

/// Efemèride usable si el toe és a menys de 4 h (validesa típica ±2 h, amb marge).
pub fn eph_usable(payload: &[u8]) -> bool {
    eph_age(payload).map(|a| a.abs() < 4.0 * 3600.0).unwrap_or(false)
}

// ---------------- Descàrregues ----------------

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

pub fn download_text(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())
}

pub fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    agent()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Posició aproximada a partir de l'adreça IP pública (precisió de l'ordre de desenes de km).
pub fn ip_geolocate() -> Result<ApproxPos, String> {
    let try_one = |url: &str, lat_k: &str, lon_k: &str| -> Result<ApproxPos, String> {
        let t = download_text(url)?;
        let v: serde_json::Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
        let lat = v[lat_k].as_f64().ok_or(tr!("sense latitud"))?;
        let lon = v[lon_k].as_f64().ok_or(tr!("sense longitud"))?;
        Ok(ApproxPos { lat, lon, alt: None, acc_m: 50_000.0 })
    };
    try_one("https://ipapi.co/json/", "latitude", "longitude")
        .or_else(|_| try_one("https://ipwho.is/", "latitude", "longitude"))
}

/// Descarrega dades AssistNow Online (format AID per a u-blox 7 i anteriors).
/// `mga`: format MGA (M8/M10) amb tots els sistemes indicats; si no, format AID (u-blox 7, només GPS).
pub fn assistnow_online(token: &str, pos: Option<ApproxPos>, mga: bool, gnss: &str) -> Result<Vec<Msg>, String> {
    let mut url = if mga {
        format!("{ASSISTNOW_URL}?token={};gnss={gnss};datatype=eph,alm,aux,pos;format=mga", token.trim())
    } else {
        format!("{ASSISTNOW_URL}?token={};gnss=gps;datatype=eph,alm,aux,pos;format=aid", token.trim())
    };
    if let Some(p) = pos {
        url += &format!(";lat={:.4};lon={:.4};pacc={:.0}", p.lat, p.lon, p.acc_m.max(1000.0));
        if let Some(a) = p.alt {
            url += &format!(";alt={a:.0}");
        }
    }
    let bytes = download_bytes(&url)?;
    let msgs = ubx::Parser::default().push(&bytes);
    if msgs.is_empty() {
        let txt = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_string();
        return Err(tr!("resposta sense dades UBX: {}", txt));
    }
    Ok(msgs)
}

// ---------------- Predicció de satèl·lits ----------------

pub fn geodetic_to_ecef(lat: f64, lon: f64, h: f64) -> [f64; 3] {
    let a = 6_378_137.0;
    let e2 = 6.694_379_990_14e-3;
    let (sl, cl) = lat.to_radians().sin_cos();
    let (so, co) = lon.to_radians().sin_cos();
    let n = a / (1.0 - e2 * sl * sl).sqrt();
    [(n + h) * cl * co, (n + h) * cl * so, (n * (1.0 - e2) + h) * sl]
}

/// Posició ECEF del satèl·lit a partir de l'almanac, al temps GPS `t` (s).
pub fn sat_ecef(a: &Almanac, t: f64) -> [f64; 3] {
    let tk = t - (a.week * WEEK_S) as f64 - a.toa;
    let aa = a.sqrt_a * a.sqrt_a;
    let n = (MU / (aa * aa * aa)).sqrt();
    let m = a.m0 + n * tk;
    let mut e = m;
    for _ in 0..10 {
        e = m + a.e * e.sin();
    }
    let nu = ((1.0 - a.e * a.e).sqrt() * e.sin()).atan2(e.cos() - a.e);
    let phi = nu + a.w;
    let r = aa * (1.0 - a.e * e.cos());
    let (xp, yp) = (r * phi.cos(), r * phi.sin());
    let om = a.omega0 + (a.omega_dot - OMEGA_E) * tk - OMEGA_E * a.toa;
    let (so, co) = om.sin_cos();
    let (si, ci) = a.i0.sin_cos();
    [xp * co - yp * ci * so, xp * so + yp * ci * co, yp * si]
}

/// (azimut, elevació) en graus del satèl·lit vist des de l'observador.
pub fn az_el(obs_lat: f64, obs_lon: f64, obs_h: f64, sat: [f64; 3]) -> (f64, f64) {
    let o = geodetic_to_ecef(obs_lat, obs_lon, obs_h);
    let d = [sat[0] - o[0], sat[1] - o[1], sat[2] - o[2]];
    let (sl, cl) = obs_lat.to_radians().sin_cos();
    let (so, co) = obs_lon.to_radians().sin_cos();
    let e = -so * d[0] + co * d[1];
    let n = -sl * co * d[0] - sl * so * d[1] + cl * d[2];
    let u = cl * co * d[0] + cl * so * d[1] + sl * d[2];
    let az = e.atan2(n).to_degrees().rem_euclid(360.0);
    let el = u.atan2((e * e + n * n).sqrt()).to_degrees();
    (az, el)
}

#[derive(Clone, Debug)]
pub struct Predicted {
    pub prn: u32,
    pub az: f64,
    pub el: f64,
    pub healthy: bool,
}

pub fn predict_visible(alm: &[Almanac], lat: f64, lon: f64, h: f64) -> Vec<Predicted> {
    let t = gps_now();
    alm.iter()
        .map(|a| {
            let (az, el) = az_el(lat, lon, h, sat_ecef(a, t));
            Predicted { prn: a.prn, az, el, healthy: a.health == 0 }
        })
        .filter(|p| p.el > 0.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_checksum() {
        // MON-VER poll conegut
        assert_eq!(ubx::frame(0x0A, 0x04, &[]), vec![0xB5, 0x62, 0x0A, 0x04, 0, 0, 0x0E, 0x34]);
    }

    #[test]
    fn alm_fields_roundtrip() {
        let a = Almanac {
            prn: 5, health: 0, e: 0.005, toa: 405504.0, i0: 0.96, omega_dot: -7.7e-9,
            sqrt_a: 5153.6, omega0: 1.2, w: 0.8, m0: -2.0, af0: 1.2e-4, af1: 3.6e-12, week: 2390,
        };
        let m = aid_alm(&a);
        assert_eq!(m.payload.len(), 40);
        let w = |k: usize| ubx::u32le(&m.payload, 8 + 4 * k);
        assert_eq!((w(0) >> 22) & 3, 1);
        assert_eq!((w(0) >> 16) & 0x3F, 5);
        assert!(((w(0) & 0xFFFF) as f64 * 2f64.powi(-21) - 0.005).abs() < 1e-6);
        assert_eq!((w(1) >> 16) * 4096, 405504);
        assert!(((w(3) as f64) * 2f64.powi(-11) - 5153.6).abs() < 1e-3);
        let m0 = ((w(6) as i32) << 8 >> 8) as f64 * 2f64.powi(-23) * PI;
        assert!((m0 + 2.0).abs() < 1e-6);
        let af0 = (((w(7) >> 16) << 3) | ((w(7) >> 2) & 7)) as i32;
        let af0 = (af0 << 21 >> 21) as f64 * 2f64.powi(-20);
        assert!((af0 - 1.2e-4).abs() < 1e-6);
    }

    #[test]
    fn mga_lengths() {
        let a = Almanac {
            prn: 7, health: 0, e: 0.01, toa: 61440.0, i0: 0.95, omega_dot: -8e-9,
            sqrt_a: 5153.7, omega0: -2.5, w: 1.1, m0: 0.4, af0: -3e-5, af1: 0.0, week: 2446,
        };
        let m = mga_gps_alm(&a);
        assert_eq!(m.payload.len(), 36);
        assert_eq!(m.payload[2], 7);
        assert_eq!(m.payload[6], (2446 & 0xFF) as u8);
        assert_eq!(m.payload[7], 15); // 61440 / 4096
        let m0 = i32::from_le_bytes(m.payload[24..28].try_into().unwrap()) as f64 * 2f64.powi(-23) * PI;
        assert!((m0 - 0.4).abs() < 1e-6);
        assert_eq!(mga_ini_time(2).payload.len(), 24);
        assert_eq!(mga_ini_pos(ApproxPos { lat: 41.0, lon: 2.0, alt: None, acc_m: 1000.0 }).payload.len(), 20);
    }

    #[test]
    fn gen_detection() {
        let v = |hw: &str, pv: &str| vec!["SW x".to_string(), format!("HW {hw}"), pv.to_string()];
        assert_eq!(ubx::Gen::from_mon_ver(&v("00070000", "PROTVER 14.00")), ubx::Gen::G7);
        assert_eq!(ubx::Gen::from_mon_ver(&v("00080000", "PROTVER=18.00")), ubx::Gen::M8);
        assert_eq!(ubx::Gen::from_mon_ver(&v("000A0000", "PROTVER=34.10")), ubx::Gen::M10);
        assert_eq!(ubx::Gen::from_mon_ver(&v("????", "PROTVER=34.10")), ubx::Gen::M10);
    }

    #[test]
    fn valset_roundtrip() {
        let m = ubx::valset(&[(ubx::key::RATE_MEAS, 200), (ubx::key::SIGNAL_GLO_ENA, 1)]);
        assert_eq!(m.payload.len(), 4 + 4 + 2 + 4 + 1);
        let mut resp = vec![1u8, 0, 0, 0];
        resp.extend_from_slice(&m.payload[4..]);
        let v = ubx::parse_valget(&resp);
        assert_eq!(v, vec![(ubx::key::RATE_MEAS, 200), (ubx::key::SIGNAL_GLO_ENA, 1)]);
    }

    #[test]
    fn nav_sat_parse() {
        // 2 satèl·lits: G5 en ús amb efemèride; E11 sense òrbita
        let mut p = vec![0, 0, 0, 0, 1, 2, 0, 0];
        let f1: u32 = 0x7 | (1 << 3) | (1 << 4) | (1 << 8) | (1 << 11) | (1 << 12);
        p.extend_from_slice(&[0, 5, 42, 37]);
        p.extend_from_slice(&123i16.to_le_bytes());
        p.extend_from_slice(&0i16.to_le_bytes());
        p.extend_from_slice(&f1.to_le_bytes());
        p.extend_from_slice(&[2, 11, 0, 0x91u8]); // elev -111 → desconeguda
        p.extend_from_slice(&0i16.to_le_bytes());
        p.extend_from_slice(&0i16.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        let v = ubx::parse_nav_sat(&p);
        assert_eq!(v.len(), 2);
        assert!(v[0].used && v[0].eph && v[0].alm && v[0].gnss == 0 && v[0].svid == 5);
        assert_eq!((v[0].cno, v[0].elev, v[0].azim), (42, Some(37), Some(123)));
        assert_eq!((v[1].gnss, v[1].svid, v[1].elev), (2, 11, None));
    }

    #[test]
    fn mon_rf_parse() {
        let mut p = vec![0u8, 1, 0, 0];
        let mut b = vec![0u8; 24];
        b[1] = 0x01; // jamming: ok
        b[2] = 2; // antena correcta
        b[3] = 1; // alimentada
        b[12..14].copy_from_slice(&88u16.to_le_bytes());
        b[14..16].copy_from_slice(&5000u16.to_le_bytes());
        b[16] = 7;
        p.extend_from_slice(&b);
        let h = ubx::parse_mon_rf(&p).unwrap();
        assert_eq!((h.noise, h.agc, h.antenna_status, h.antenna_power, h.jam_ind), (88, 5000, 2, 1, 7));
    }

    #[test]
    fn ini_len() {
        assert_eq!(aid_ini(None, 1000).payload.len(), 48);
    }
}
