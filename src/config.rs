//! Configuració persistent i memòria cau de dades d'assistència.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LastFix {
    pub lat: f64,
    pub lon: f64,
    pub alt: Option<f64>,
    pub unix: i64,
}

impl Default for LastFix {
    fn default() -> Self {
        Self { lat: 0.0, lon: 0.0, alt: None, unix: 0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub gpsd_host: String,
    pub gpsd_port: u16,
    /// "gpsd" o "direct"
    pub connection: String,
    /// buit = detecció automàtica
    pub serial_device: String,
    pub serial_baud: u32,
    pub auto_agps: bool,
    pub use_ip_geoloc: bool,
    pub assistnow_token: String,
    pub manual_pos: Option<(f64, f64, f64)>,
    /// la posició manual s'ha marcat al mapa (alçada desconeguda)
    pub manual_from_map: bool,
    /// incertesa de la posició manual (m)
    pub manual_acc_m: Option<f64>,
    pub last_fix: Option<LastFix>,
    pub map_topo: bool,
    pub cache_eph: bool,
    /// idioma de la interfície: "ca", "es", "en" o buit (el del sistema)
    pub language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            gpsd_host: "127.0.0.1".into(),
            gpsd_port: 2947,
            connection: "gpsd".into(),
            serial_device: String::new(),
            serial_baud: 9600,
            auto_agps: true,
            use_ip_geoloc: false,
            assistnow_token: String::new(),
            manual_pos: None,
            manual_from_map: false,
            manual_acc_m: None,
            last_fix: None,
            map_topo: false,
            cache_eph: true,
            language: String::new(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    let d = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("estel-gps");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn cache_dir() -> PathBuf {
    let d = dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("estel-gps");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Config {
    pub fn conn(&self) -> crate::gpsd::Conn {
        if self.connection == "direct" {
            crate::gpsd::Conn::Direct { path: self.serial_device.clone(), baud: self.serial_baud.max(4800) }
        } else {
            crate::gpsd::Conn::Gpsd { host: self.gpsd_host.clone(), port: self.gpsd_port }
        }
    }

    pub fn load() -> Self {
        std::fs::read_to_string(config_dir().join("config.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(config_dir().join("config.json"), s);
        }
    }
}

/// Dades AID desades del receptor (efemèrides i HUI), en hexadecimal.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AidCache {
    pub saved_unix: i64,
    pub eph: Vec<String>,
    pub hui: Option<String>,
    /// Base de dades de navegació MGA-DBD (u-blox M8/M10)
    pub dbd: Vec<String>,
    pub dbd_unix: i64,
    /// Versió de maquinari del receptor que ha generat la DBD
    pub dbd_hw: String,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

impl AidCache {
    fn path() -> PathBuf {
        cache_dir().join("aid_cache.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }
}

pub fn yuma_path() -> PathBuf {
    cache_dir().join("almanac_yuma.alm")
}
