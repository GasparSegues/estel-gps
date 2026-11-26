//! Estat compartit entre els fils de comunicació i la interfície.

use crate::ubx::{Gen, GnssBlock, MonHw, SvStatus};
use chrono::{DateTime, Local};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Sat {
    pub gnss: u8,
    pub svid: u32,
    pub prn: i32,
    pub az: Option<f64>,
    pub el: Option<f64>,
    pub ss: f64,
    pub used: bool,
    pub health: u8,
    pub qual: u8,
}

impl Sat {
    pub fn constellation(&self) -> &'static str {
        match self.gnss {
            0 => "GPS",
            1 => "SBAS",
            2 => "Galileo",
            3 => "BeiDou",
            5 => "QZSS",
            6 => "GLONASS",
            _ => "?",
        }
    }
    pub fn label(&self) -> String {
        match self.gnss {
            0 => format!("G{}", self.svid),
            1 => format!("S{}", self.svid),
            2 => format!("E{}", self.svid),
            3 => format!("C{}", self.svid),
            5 => format!("J{}", self.svid),
            6 => format!("R{}", self.svid),
            _ => format!("{}", self.prn),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fix {
    pub mode: u8, // 0/1 = sense fix, 2 = 2D, 3 = 3D
    pub status: u8, // 2 = DGPS
    pub time: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_msl: Option<f64>,
    pub alt_hae: Option<f64>,
    pub speed: Option<f64>,
    pub track: Option<f64>,
    pub climb: Option<f64>,
    pub eph: Option<f64>,
    pub epv: Option<f64>,
    pub eps: Option<f64>,
    pub ept: Option<f64>,
    pub sep: Option<f64>,
    pub geoid_sep: Option<f64>,
}

impl Fix {
    pub fn has_fix(&self) -> bool {
        self.mode >= 2 && self.lat.is_some() && self.lon.is_some()
    }
    pub fn mode_text(&self) -> &'static str {
        match (self.mode, self.status) {
            (3, 2) => "3D + DGPS",
            (2, 2) => "2D + DGPS",
            (3, _) => "3D",
            (2, _) => "2D",
            _ => tr!("SENSE FIX"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Dops {
    pub hdop: Option<f64>,
    pub vdop: Option<f64>,
    pub pdop: Option<f64>,
    pub gdop: Option<f64>,
    pub tdop: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    pub path: String,
    pub driver: String,
    pub subtype: String,
    pub subtype1: String,
    pub bps: u32,
    pub cycle: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: DateTime<Local>,
    pub level: Level,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct TrackPoint {
    pub t: DateTime<chrono::Utc>,
    pub lat: f64,
    pub lon: f64,
    pub alt: Option<f64>,
    pub speed: Option<f64>,
    pub eph: Option<f64>,
}

#[derive(Default)]
pub struct State {
    /// Connexió directa al port sèrie (sense gpsd)
    pub direct: bool,
    pub json_connected: bool,
    pub raw_connected: bool,
    pub last_data: Option<Instant>,
    pub device: Option<DeviceInfo>,
    pub mon_ver: Vec<String>,
    pub fix: Fix,
    pub dops: Dops,
    pub sats: Vec<Sat>,
    /// Estat per satèl·lit (NAV-SVINFO a u-blox 7, NAV-SAT a M8/M10)
    pub sv: Vec<SvStatus>,
    pub has_nav_sat: bool,
    pub generation: Gen,
    /// Configuració per claus llegida (M10/F9)
    pub valcfg: BTreeMap<u32, u64>,
    /// Base de dades de navegació (MGA-DBD) recollida del receptor
    pub dbd: Vec<Vec<u8>>,
    pub dbd_collect: bool,
    pub monhw: Option<MonHw>,
    pub log: VecDeque<LogEntry>,

    pub track: Vec<TrackPoint>,
    pub recording: bool,
    pub survey: VecDeque<(f64, f64, f64)>, // lat, lon, alt
    pub snr_hist: BTreeMap<String, VecDeque<(f64, f64)>>, // etiqueta → (t, dB-Hz)
    pub sky_trail: HashMap<String, VecDeque<(f64, f64)>>, // etiqueta → (az, el)
    pub t0: Option<Instant>,

    pub ttff_start: Option<Instant>,
    pub ttff: Option<Duration>,
    pub ttff_label: String,

    // Configuració llegida del receptor
    pub cfg_nav5: Option<Vec<u8>>,
    pub cfg_navx5: Option<Vec<u8>>,
    pub cfg_gnss: Option<Vec<u8>>,
    pub gnss_blocks: Vec<GnssBlock>,
    pub cfg_sbas: Option<Vec<u8>>,
    pub cfg_rate: Option<Vec<u8>>,

    // Dades d'assistència que té el receptor (respostes a peticions AID)
    pub rx_alm: BTreeMap<u32, Vec<u8>>,
    pub rx_eph: BTreeMap<u32, Vec<u8>>,
    pub rx_hui: Option<Vec<u8>>,
    pub aid_acks: u32,
    pub aid_naks: u32,
    pub pending: VecDeque<(u8, u8, String, Instant)>,
    pub agps_busy: bool,
    pub agps_last: Option<DateTime<Local>>,
    pub agps_summary: String,
    pub almanac: Vec<crate::agps::Almanac>,
    /// desfasament entre l'hora GPS i la del sistema
    pub clock: crate::clock::ClockOffset,
    /// s'està ajustant l'hora del sistema (diàleg de contrasenya obert)
    pub clock_busy: bool,
    /// ordre per ajustar l'hora a mà, si no s'ha pogut fer des de l'aplicació
    pub clock_cmd: Option<String>,
}

impl State {
    pub fn log(&mut self, level: Level, text: impl Into<String>) {
        self.log.push_back(LogEntry { time: Local::now(), level, text: text.into() });
        while self.log.len() > 2000 {
            self.log.pop_front();
        }
    }

    pub fn elapsed(&mut self) -> f64 {
        self.t0.get_or_insert_with(Instant::now).elapsed().as_secs_f64()
    }

    pub fn start_ttff(&mut self, label: &str) {
        self.ttff_start = Some(Instant::now());
        self.ttff = None;
        self.ttff_label = label.to_string();
    }

    pub fn alive(&self) -> bool {
        self.json_connected && self.last_data.map(|t| t.elapsed().as_secs() < 5).unwrap_or(false)
    }

    /// Aplica una nova solució de navegació (TTFF, mostres de precisió, traça).
    pub fn apply_fix(&mut self, fix: Fix) {
        self.last_data = Some(Instant::now());
        if fix.has_fix() {
            let (lat, lon) = (fix.lat.unwrap(), fix.lon.unwrap());
            if let Some(t) = &fix.time {
                self.clock.add(t);
            }
            if self.ttff.is_none() {
                if let Some(t0) = self.ttff_start {
                    let d = t0.elapsed();
                    self.ttff = Some(d);
                    let lbl = self.ttff_label.clone();
                    self.log(Level::Ok, tr!("Primera posició ({}) en {:.1} s", lbl, d.as_secs_f64()));
                }
            }
            self.survey.push_back((lat, lon, fix.alt_msl.unwrap_or(f64::NAN)));
            while self.survey.len() > 3600 {
                self.survey.pop_front();
            }
            if self.recording {
                self.track.push(TrackPoint {
                    t: chrono::Utc::now(),
                    lat,
                    lon,
                    alt: fix.alt_msl,
                    speed: fix.speed,
                    eph: fix.eph,
                });
            }
        }
        self.fix = fix;
    }

    /// Aplica la llista de satèl·lits (historial de senyal i traces al cel).
    pub fn apply_sats(&mut self, sats: Vec<Sat>) {
        self.last_data = Some(Instant::now());
        let t = self.elapsed();
        for s in &sats {
            let key = s.label();
            if s.ss > 0.0 {
                let h = self.snr_hist.entry(key.clone()).or_default();
                h.push_back((t, s.ss));
                while h.front().map(|x| t - x.0 > 900.0).unwrap_or(false) {
                    h.pop_front();
                }
            }
            if let (Some(az), Some(el)) = (s.az, s.el) {
                if el > 0.0 && s.ss > 0.0 {
                    let tr = self.sky_trail.entry(key).or_default();
                    if tr.back().map(|p| (p.0 - az).abs() + (p.1 - el).abs() > 0.5).unwrap_or(true) {
                        tr.push_back((az, el));
                        if tr.len() > 300 {
                            tr.pop_front();
                        }
                    }
                }
            }
        }
        self.sats = sats;
    }
}
