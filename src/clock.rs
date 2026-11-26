//! Ajust del rellotge del sistema amb l'hora del GPS.
//!
//! El desfasament (hora GPS − hora del sistema) es mesura en rebre cada solució.
//! El missatge arriba una mica després de l'instant que descriu (retard de sèrie/USB
//! i de gpsd), de manera que cada mostra subestima el desfasament real; per això
//! s'agafa el màxim de les últimes mostres, que és la de menys retard.
//!
//! Canviar l'hora requereix permisos d'administrador: s'usa `pkexec` (diàleg de
//! contrasenya del polkit) i, si no hi ha agent de polkit, es proposa una ordre
//! per executar amb `sudo` a la terminal. En tots dos casos l'hora es calcula en el
//! moment d'aplicar-la (hora actual + desfasament), no en el moment de fer clic.

use std::collections::VecDeque;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Mostres que es guarden (una per segon a 1 Hz).
const SAMPLES: usize = 10;
/// Mínim de mostres per donar el desfasament per bo.
const MIN_SAMPLES: usize = 3;

#[derive(Debug, Default, Clone)]
pub struct ClockOffset {
    samples: VecDeque<f64>,
    last: Option<Instant>,
}

impl ClockOffset {
    /// Afegeix una mostra a partir de l'hora GPS d'una solució (ISO 8601, UTC).
    pub fn add(&mut self, gps_time: &str) {
        let Ok(t) = chrono::DateTime::parse_from_rfc3339(gps_time) else { return };
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else { return };
        let gps = t.timestamp() as f64 + t.timestamp_subsec_nanos() as f64 * 1e-9;
        let off = gps - now.as_secs_f64();
        // si el rellotge ha saltat (s'ha ajustat), les mostres antigues ja no valen
        if self.samples.iter().any(|s| (s - off).abs() > 2.0) {
            self.samples.clear();
        }
        self.samples.push_back(off);
        while self.samples.len() > SAMPLES {
            self.samples.pop_front();
        }
        self.last = Some(Instant::now());
    }

    /// Desfasament (s) hora GPS − hora del sistema, si hi ha mostres recents.
    pub fn get(&self) -> Option<f64> {
        let fresh = self.last.map(|t| t.elapsed().as_secs() < 5).unwrap_or(false);
        (fresh && self.samples.len() >= MIN_SAMPLES).then(|| self.samples.iter().copied().fold(f64::MIN, f64::max))
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.last = None;
    }
}

/// Script de shell que posa el rellotge a (hora actual + desfasament) i ho desa al rellotge de maquinari.
pub fn script(offset_s: f64) -> String {
    let off_ns = (offset_s * 1e9).round() as i64;
    format!(
        "t=$(( $(date +%s%N) + ({off_ns}) )); s=$(( t / 1000000000 )); n=$(( t % 1000000000 )); \
         date -u -s \"@$s.$(printf %09d $n)\" >/dev/null && \
         {{ command -v hwclock >/dev/null 2>&1 && hwclock --systohc >/dev/null 2>&1; true; }}"
    )
}

/// Ordre per executar a mà en una terminal.
pub fn manual_command(offset_s: f64) -> String {
    format!("sudo sh -c '{}'", script(offset_s))
}

#[derive(Debug)]
pub enum SetError {
    /// L'usuari ha cancel·lat el diàleg o no té permís.
    Cancelled,
    /// No hi ha `pkexec` o cap agent de polkit que pugui demanar la contrasenya.
    NoAgent,
    Failed(String),
}

/// Ajusta l'hora del sistema (bloqueja mentre es mostra el diàleg de contrasenya).
pub fn set_system_time(offset_s: f64) -> Result<(), SetError> {
    let out = std::process::Command::new("pkexec")
        .args(["/bin/sh", "-c", &script(offset_s)])
        .output()
        .map_err(|_| SetError::NoAgent)?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    match out.status.code() {
        // 126: diàleg cancel·lat o autorització denegada
        Some(126) => Err(SetError::Cancelled),
        // 127: no s'ha pogut autenticar (sovint perquè no hi ha cap agent de polkit)
        Some(127) => Err(SetError::NoAgent),
        _ if err.to_lowercase().contains("agent") => Err(SetError::NoAgent),
        _ => Err(SetError::Failed(if err.is_empty() { format!("{}", out.status) } else { err })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_uses_least_delayed_sample() {
        let mut c = ClockOffset::default();
        let now = chrono::Utc::now();
        for delay_ms in [300, 120, 250] {
            // hora GPS 10 s per davant del sistema, rebuda amb cert retard
            let t = now + chrono::Duration::seconds(10) - chrono::Duration::milliseconds(delay_ms);
            c.add(&t.to_rfc3339());
        }
        let off = c.get().unwrap();
        assert!((off - 9.88).abs() < 0.05, "{off}");
    }

    #[test]
    fn needs_enough_samples_and_resets_on_jump() {
        let mut c = ClockOffset::default();
        let now = chrono::Utc::now();
        c.add(&(now + chrono::Duration::seconds(30)).to_rfc3339());
        c.add(&(now + chrono::Duration::seconds(30)).to_rfc3339());
        assert!(c.get().is_none());
        // salt del rellotge: es descarten les mostres anteriors
        c.add(&now.to_rfc3339());
        assert_eq!(c.samples.len(), 1);
    }

    #[test]
    fn script_is_shell_safe() {
        let s = script(-1.5);
        assert!(s.contains("(-1500000000)"));
        assert!(!s.contains('\''));
        assert!(manual_command(2.0).starts_with("sudo sh -c '"));
    }
}
