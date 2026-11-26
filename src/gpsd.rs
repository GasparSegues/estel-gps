//! Connexió amb el receptor, en dos modes:
//!
//! * **gpsd**: un canal JSON (posició, satèl·lits) i un canal en brut (UBX) que també serveix
//!   per enviar ordres al receptor amb `?DEVICE={"hexdata":...}`. Altres programes poden usar el GPS.
//! * **directe**: s'obre el port sèrie (`/dev/ttyACM0`…) i es parla UBX directament, sense gpsd.
//!   L'aplicació activa ella mateixa els missatges NAV-PVT, NAV-DOP i NAV-SVINFO.

use crate::state::{DeviceInfo, Fix, Level, Sat, State};
use crate::ubx::{self, Msg};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Shared = Arc<Mutex<State>>;
type Notify = Arc<dyn Fn() + Send + Sync>;
type Writer = Box<dyn Write + Send>;

#[derive(Clone, Debug)]
pub enum Conn {
    Gpsd { host: String, port: u16 },
    /// `path` buit = detecció automàtica
    Direct { path: String, baud: u32 },
}

#[derive(Clone)]
pub struct Link {
    pub state: Shared,
    writer: Arc<Mutex<Option<Writer>>>,
    conn: Conn,
    notify: Notify,
}

/// Ports sèrie candidats: primer els u-blox per identificador estable, després ttyACM/ttyUSB.
pub fn list_serial_ports() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/dev/serial/by-id") {
        let mut ids: Vec<String> = rd.flatten().map(|e| e.path().display().to_string()).collect();
        ids.sort_by_key(|p| !p.to_lowercase().contains("u-blox"));
        v.extend(ids);
    }
    if let Ok(rd) = std::fs::read_dir("/dev") {
        let mut tty: Vec<String> = rd
            .flatten()
            .map(|e| e.path().display().to_string())
            .filter(|p| p.starts_with("/dev/ttyACM") || p.starts_with("/dev/ttyUSB"))
            .collect();
        tty.sort();
        v.extend(tty);
    }
    v
}

fn gpsd_running() -> bool {
    TcpStream::connect_timeout(&"127.0.0.1:2947".parse().unwrap(), Duration::from_millis(300)).is_ok()
}

impl Link {
    pub fn start(state: Shared, conn: Conn, notify: Notify) -> Self {
        state.lock().unwrap().direct = matches!(conn, Conn::Direct { .. });
        let link = Link { state, writer: Arc::new(Mutex::new(None)), conn: conn.clone(), notify };
        match conn {
            Conn::Gpsd { .. } => {
                let l = link.clone();
                std::thread::spawn(move || l.json_loop());
                let l = link.clone();
                std::thread::spawn(move || l.raw_loop());
            }
            Conn::Direct { .. } => {
                let l = link.clone();
                std::thread::spawn(move || l.serial_loop());
            }
        }
        let l = link.clone();
        std::thread::spawn(move || l.poll_loop());
        link
    }

    pub fn is_direct(&self) -> bool {
        matches!(self.conn, Conn::Direct { .. })
    }

    fn addr(&self) -> String {
        match &self.conn {
            Conn::Gpsd { host, port } => format!("{host}:{port}"),
            Conn::Direct { .. } => String::new(),
        }
    }

    pub fn device_path(&self) -> Option<String> {
        self.state.lock().unwrap().device.as_ref().map(|d| d.path.clone())
    }

    /// Envia un missatge UBX al receptor. `ack`: esperar ACK/NAK del receptor.
    pub fn send(&self, msg: &Msg, label: &str, ack: bool) -> bool {
        let Some(path) = self.device_path() else {
            self.state.lock().unwrap().log(Level::Error, format!("{label}: cap receptor connectat"));
            return false;
        };
        let bytes = match self.conn {
            Conn::Gpsd { .. } => format!(
                "?DEVICE={{\"path\":\"{}\",\"hexdata\":\"{}\"}};\n",
                path,
                crate::config::hex(&msg.to_frame())
            )
            .into_bytes(),
            Conn::Direct { .. } => msg.to_frame(),
        };
        let mut w = self.writer.lock().unwrap();
        let ok = match w.as_mut() {
            Some(s) => s.write_all(&bytes).and_then(|_| s.flush()).is_ok(),
            None => false,
        };
        drop(w);
        let mut st = self.state.lock().unwrap();
        if !ok {
            st.log(Level::Error, format!("{label}: no s'ha pogut escriure al receptor"));
            return false;
        }
        if ack {
            st.pending.push_back((msg.class, msg.id, label.to_string(), Instant::now()));
        }
        true
    }

    pub fn send_many(&self, msgs: &[Msg], ack: bool) -> usize {
        let mut n = 0;
        for m in msgs {
            if self.send(m, &ubx::name(m.class, m.id), ack) {
                n += 1;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        n
    }

    pub fn poll_config(&self) {
        for id in [ubx::CFG_NAV5, ubx::CFG_NAVX5, ubx::CFG_GNSS, ubx::CFG_SBAS, ubx::CFG_RATE] {
            self.send(&ubx::poll(ubx::CLS_CFG, id), "poll", false);
            std::thread::sleep(Duration::from_millis(60));
        }
        self.send(&ubx::poll(ubx::CLS_MON, ubx::MON_VER), "poll", false);
    }

    /// Demana al receptor l'almanac, les efemèrides i les dades HUI que té.
    pub fn poll_aid(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.rx_alm.clear();
            st.rx_eph.clear();
        }
        for id in [ubx::AID_ALM, ubx::AID_EPH, ubx::AID_HUI] {
            self.send(&ubx::poll(ubx::CLS_AID, id), "poll", false);
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    // ------------------------- mode directe -------------------------

    fn serial_loop(self) {
        let Conn::Direct { path, baud } = self.conn.clone() else { return };
        let mut last_err = String::new();
        if gpsd_running() {
            self.state.lock().unwrap().log(
                Level::Warn,
                "gpsd està en marxa i també llegeix el receptor: les dades es repartiran entre tots dos. \
                 Atura'l amb: sudo systemctl stop gpsd gpsd.socket",
            );
        }
        loop {
            let candidates = if path.is_empty() { list_serial_ports() } else { vec![path.clone()] };
            let mut opened = None;
            let mut errors = Vec::new();
            for p in &candidates {
                match serialport::new(p, baud).timeout(Duration::from_millis(500)).open() {
                    Ok(port) => {
                        opened = Some((p.clone(), port));
                        break;
                    }
                    Err(e) => errors.push(format!("{p}: {e}")),
                }
            }
            match opened {
                Some((p, mut port)) => {
                    last_err.clear();
                    *self.writer.lock().unwrap() = port.try_clone().ok().map(|w| Box::new(w) as Writer);
                    {
                        let mut st = self.state.lock().unwrap();
                        st.device = Some(DeviceInfo {
                            path: p.clone(),
                            driver: "u-blox (connexió directa)".into(),
                            subtype: String::new(),
                            subtype1: String::new(),
                            bps: baud,
                            cycle: 1.0,
                        });
                        st.json_connected = true;
                        st.raw_connected = true;
                        st.log(Level::Ok, format!("Port obert en mode directe: {p} ({baud} bps)"));
                    }
                    (self.notify)();
                    // activa els missatges que necessitem (gpsd ho feia per nosaltres)
                    for (c, i) in [(ubx::CLS_NAV, ubx::NAV_PVT), (ubx::CLS_NAV, ubx::NAV_DOP), (ubx::CLS_NAV, ubx::NAV_SVINFO)] {
                        self.send(&ubx::cfg_msg(c, i, 1), &format!("Activar {}", ubx::name(c, i)), true);
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    let mut parser = ubx::Parser::default();
                    let mut buf = [0u8; 4096];
                    loop {
                        match port.read(&mut buf) {
                            Ok(0) => {}
                            Ok(n) => {
                                for m in parser.push(&buf[..n]) {
                                    self.handle_ubx(&m);
                                }
                                (self.notify)();
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            Err(e) => {
                                self.state.lock().unwrap().log(Level::Warn, format!("Receptor desconnectat ({e})"));
                                break;
                            }
                        }
                    }
                    *self.writer.lock().unwrap() = None;
                    let mut st = self.state.lock().unwrap();
                    st.device = None;
                    st.json_connected = false;
                    st.raw_connected = false;
                }
                None => {
                    let msg = if candidates.is_empty() {
                        "No s'ha trobat cap port sèrie de GPS (connecta el receptor)".to_string()
                    } else {
                        let mut m = format!("No es pot obrir el port: {}", errors.join("; "));
                        if m.to_lowercase().contains("permission") || m.to_lowercase().contains("denegat") {
                            m += " — cal ser al grup «uucp» (sudo usermod -aG uucp $USER i tornar a iniciar sessió)";
                        }
                        m
                    };
                    if msg != last_err {
                        self.state.lock().unwrap().log(Level::Error, msg.clone());
                        last_err = msg;
                    }
                }
            }
            (self.notify)();
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn apply_pvt(st: &mut State, p: &ubx::Pvt) {
        let mode = if !p.fix_ok {
            1
        } else {
            match p.fix_type {
                2 => 2,
                3 | 4 => 3,
                _ => 1,
            }
        };
        let has = mode >= 2;
        let fix = Fix {
            mode,
            status: if p.diff { 2 } else { 1 },
            time: p.time.clone(),
            lat: has.then_some(p.lat),
            lon: has.then_some(p.lon),
            alt_msl: (mode == 3).then_some(p.hmsl),
            alt_hae: (mode == 3).then_some(p.height),
            speed: has.then_some(p.g_speed),
            track: (has && p.g_speed > 0.3).then_some(p.heading),
            climb: (mode == 3).then_some(-p.vel_d),
            eph: has.then_some(p.h_acc),
            epv: (mode == 3).then_some(p.v_acc),
            eps: has.then_some(p.s_acc),
            ept: Some(p.t_acc),
            sep: None,
            geoid_sep: (mode == 3).then_some(p.height - p.hmsl),
        };
        st.dops.pdop = (p.pdop < 99.0).then_some(p.pdop);
        st.apply_fix(fix);
    }

    fn sats_from_svinfo(sv: &[ubx::SvInfo]) -> Vec<Sat> {
        sv.iter()
            .filter(|s| s.svid > 0)
            .map(|s| {
                let id = s.svid as u32;
                let (gnss, svid) = match id {
                    1..=32 => (0, id),
                    65..=96 => (6, id - 64),
                    120..=158 => (1, id),
                    193..=197 => (5, id - 192),
                    _ => (255, id),
                };
                let orbit = s.flags & 0x04 != 0;
                Sat {
                    gnss,
                    svid,
                    prn: id as i32,
                    az: orbit.then_some(s.azim as f64),
                    el: orbit.then_some(s.elev as f64),
                    ss: s.cno as f64,
                    used: s.flags & 0x01 != 0,
                    health: if s.flags & 0x10 != 0 { 2 } else if orbit { 1 } else { 0 },
                    qual: s.quality,
                }
            })
            .collect()
    }

    // ------------------------- mode gpsd -------------------------

    fn json_loop(self) {
        let mut announced = false;
        loop {
            match TcpStream::connect(self.addr()) {
                Ok(mut s) => {
                    let _ = s.write_all(b"?WATCH={\"enable\":true,\"json\":true};\n");
                    {
                        let mut st = self.state.lock().unwrap();
                        st.json_connected = true;
                        st.log(Level::Ok, format!("Connectat a gpsd ({})", self.addr()));
                    }
                    announced = false;
                    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                    let reader = BufReader::new(s);
                    for line in reader.lines() {
                        let Ok(line) = line else { break };
                        if let Ok(v) = serde_json::from_str::<Value>(&line) {
                            self.handle_json(&v);
                            (self.notify)();
                        }
                    }
                    let mut st = self.state.lock().unwrap();
                    st.json_connected = false;
                    st.log(Level::Warn, "Connexió amb gpsd perduda; reintentant…");
                }
                Err(e) => {
                    if !announced {
                        self.state.lock().unwrap().log(
                            Level::Error,
                            format!("No es pot connectar a gpsd ({}): {e}. Prova el mode de connexió directa.", self.addr()),
                        );
                        announced = true;
                    }
                }
            }
            (self.notify)();
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn raw_loop(self) {
        loop {
            if let Ok(mut s) = TcpStream::connect(self.addr()) {
                let _ = s.write_all(b"?WATCH={\"enable\":true,\"raw\":2};\n");
                *self.writer.lock().unwrap() = s.try_clone().ok().map(|w| Box::new(w) as Writer);
                self.state.lock().unwrap().raw_connected = true;
                let mut parser = ubx::Parser::default();
                let mut buf = [0u8; 8192];
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                loop {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            for m in parser.push(&buf[..n]) {
                                self.handle_ubx(&m);
                            }
                            (self.notify)();
                        }
                    }
                }
                *self.writer.lock().unwrap() = None;
                self.state.lock().unwrap().raw_connected = false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    fn poll_loop(self) {
        let mut had_device = false;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let has_dev = self.device_path().is_some() && self.writer.lock().unwrap().is_some();
            if has_dev && !had_device {
                std::thread::sleep(Duration::from_millis(500));
                self.poll_config();
            }
            had_device = has_dev;
            if has_dev {
                self.send(&ubx::poll(ubx::CLS_MON, ubx::MON_HW), "poll", false);
            }
            // ACK pendents caducats
            let mut st = self.state.lock().unwrap();
            while let Some((c, i, label, t)) = st.pending.front().cloned() {
                if t.elapsed() < Duration::from_secs(4) {
                    break;
                }
                st.pending.pop_front();
                if c != ubx::CLS_AID {
                    st.log(Level::Warn, format!("{label} ({}): sense confirmació del receptor", ubx::name(c, i)));
                }
            }
        }
    }

    fn handle_json(&self, v: &Value) {
        let f = |k: &str| v.get(k).and_then(Value::as_f64);
        let mut st = self.state.lock().unwrap();
        match v.get("class").and_then(Value::as_str) {
            Some("DEVICES") => {
                if let Some(devs) = v["devices"].as_array() {
                    let pick = devs.iter().find(|d| d["driver"].as_str() == Some("u-blox")).or(devs.first());
                    st.device = pick.map(parse_device);
                }
            }
            Some("DEVICE") => {
                let d = parse_device(v);
                let activated = v.get("activated").and_then(Value::as_str).is_some();
                let new = st.device.as_ref().map(|o| o.path != d.path).unwrap_or(true);
                if v.get("activated").map(|a| a.as_f64() == Some(0.0)).unwrap_or(false) {
                    st.log(Level::Warn, format!("Dispositiu desconnectat: {}", d.path));
                    st.device = None;
                    return;
                }
                if !d.driver.is_empty() || st.device.is_none() {
                    if new && activated {
                        st.log(Level::Ok, format!("Receptor actiu: {} ({})", d.path, d.driver));
                    }
                    let mut d = d;
                    if let Some(old) = &st.device {
                        if d.driver.is_empty() {
                            d.driver = old.driver.clone();
                            d.subtype = old.subtype.clone();
                            d.subtype1 = old.subtype1.clone();
                        }
                    }
                    st.device = Some(d);
                }
            }
            Some("TPV") => {
                let fix = Fix {
                    mode: v["mode"].as_u64().unwrap_or(0) as u8,
                    status: v["status"].as_u64().unwrap_or(0) as u8,
                    time: v["time"].as_str().map(str::to_string),
                    lat: f("lat"),
                    lon: f("lon"),
                    alt_msl: f("altMSL").or(f("alt")),
                    alt_hae: f("altHAE"),
                    speed: f("speed"),
                    track: f("track"),
                    climb: f("climb"),
                    eph: f("eph"),
                    epv: f("epv"),
                    eps: f("eps"),
                    ept: f("ept"),
                    sep: f("sep"),
                    geoid_sep: f("geoidSep"),
                };
                st.apply_fix(fix);
            }
            Some("SKY") => {
                st.last_data = Some(Instant::now());
                st.dops.hdop = f("hdop").or(st.dops.hdop);
                st.dops.vdop = f("vdop").or(st.dops.vdop);
                st.dops.pdop = f("pdop").or(st.dops.pdop);
                st.dops.gdop = f("gdop").or(st.dops.gdop);
                st.dops.tdop = f("tdop").or(st.dops.tdop);
                if let Some(arr) = v["satellites"].as_array() {
                    let sats: Vec<Sat> = arr
                        .iter()
                        .map(|s| Sat {
                            gnss: s["gnssid"].as_u64().unwrap_or(0) as u8,
                            svid: s["svid"].as_u64().unwrap_or(0) as u32,
                            prn: s["PRN"].as_i64().unwrap_or(0) as i32,
                            az: s["az"].as_f64(),
                            el: s["el"].as_f64(),
                            ss: s["ss"].as_f64().unwrap_or(0.0),
                            used: s["used"].as_bool().unwrap_or(false),
                            health: s["health"].as_u64().unwrap_or(0) as u8,
                            qual: s["qual"].as_u64().unwrap_or(0) as u8,
                        })
                        .collect();
                    st.apply_sats(sats);
                }
            }
            Some("ERROR") => {
                let m = v["message"].as_str().unwrap_or("?").to_string();
                st.log(Level::Error, format!("gpsd: {m}"));
            }
            _ => {}
        }
    }

    fn handle_ubx(&self, m: &Msg) {
        let direct = self.is_direct();
        let mut st = self.state.lock().unwrap();
        let p = &m.payload;
        match (m.class, m.id) {
            (ubx::CLS_ACK, id @ (ubx::ACK_ACK | ubx::ACK_NAK)) if p.len() >= 2 => {
                let ok = id == ubx::ACK_ACK;
                if let Some(pos) = st.pending.iter().position(|x| x.0 == p[0] && x.1 == p[1]) {
                    let (_, _, label, _) = st.pending.remove(pos).unwrap();
                    if p[0] == ubx::CLS_AID {
                        if ok { st.aid_acks += 1 } else { st.aid_naks += 1 }
                    } else if ok {
                        st.log(Level::Ok, format!("{label}: acceptat pel receptor"));
                    } else {
                        st.log(Level::Error, format!("{label}: REBUTJAT pel receptor (NAK)"));
                    }
                } else if p[0] == ubx::CLS_AID {
                    if ok { st.aid_acks += 1 } else { st.aid_naks += 1 }
                }
            }
            (ubx::CLS_NAV, ubx::NAV_SVINFO) => {
                st.svinfo = ubx::parse_svinfo(p);
                if direct {
                    let sats = Self::sats_from_svinfo(&st.svinfo);
                    st.apply_sats(sats);
                }
            }
            (ubx::CLS_NAV, ubx::NAV_PVT) if direct => {
                if let Some(pvt) = ubx::parse_pvt(p) {
                    Self::apply_pvt(&mut st, &pvt);
                }
            }
            (ubx::CLS_NAV, ubx::NAV_DOP) if direct => {
                if let Some([g, pd, t, v, h]) = ubx::parse_dop(p) {
                    // 99,99 = el receptor no té solució: no és un valor vàlid
                    let ok = |x: f64| (x < 99.0).then_some(x);
                    st.dops.gdop = ok(g);
                    st.dops.pdop = ok(pd);
                    st.dops.tdop = ok(t);
                    st.dops.vdop = ok(v);
                    st.dops.hdop = ok(h);
                }
            }
            (ubx::CLS_MON, ubx::MON_HW) => st.monhw = ubx::parse_monhw(p),
            (ubx::CLS_MON, ubx::MON_VER) => {
                st.mon_ver = ubx::parse_mon_ver(p);
                if direct {
                    let sub = st.mon_ver.iter().take(2).cloned().collect::<Vec<_>>().join(",");
                    if let Some(d) = st.device.as_mut() {
                        d.subtype = sub;
                    }
                }
            }
            (ubx::CLS_CFG, ubx::CFG_NAV5) if p.len() >= 36 => st.cfg_nav5 = Some(p.clone()),
            (ubx::CLS_CFG, ubx::CFG_NAVX5) if p.len() >= 40 => st.cfg_navx5 = Some(p.clone()),
            (ubx::CLS_CFG, ubx::CFG_GNSS) if p.len() >= 4 => {
                st.gnss_blocks = ubx::parse_cfg_gnss(p).map(|x| x.1).unwrap_or_default();
                st.cfg_gnss = Some(p.clone());
            }
            (ubx::CLS_CFG, ubx::CFG_SBAS) if p.len() >= 8 => st.cfg_sbas = Some(p.clone()),
            (ubx::CLS_CFG, ubx::CFG_RATE) if p.len() >= 6 => st.cfg_rate = Some(p.clone()),
            (ubx::CLS_AID, ubx::AID_ALM) if p.len() >= 8 => {
                let sv = ubx::u32le(p, 0);
                if p.len() >= 40 { st.rx_alm.insert(sv, p.clone()); } else { st.rx_alm.remove(&sv); }
            }
            (ubx::CLS_AID, ubx::AID_EPH) if p.len() >= 8 => {
                let sv = ubx::u32le(p, 0);
                if p.len() >= 104 { st.rx_eph.insert(sv, p.clone()); } else { st.rx_eph.remove(&sv); }
            }
            (ubx::CLS_AID, ubx::AID_HUI) if p.len() >= 72 => st.rx_hui = Some(p.clone()),
            _ => {}
        }
    }
}

fn parse_device(d: &Value) -> DeviceInfo {
    DeviceInfo {
        path: d["path"].as_str().unwrap_or("").to_string(),
        driver: d["driver"].as_str().unwrap_or("").to_string(),
        subtype: d["subtype"].as_str().unwrap_or("").to_string(),
        subtype1: d["subtype1"].as_str().unwrap_or("").to_string(),
        bps: d["bps"].as_u64().unwrap_or(0) as u32,
        cycle: d["cycle"].as_f64().unwrap_or(1.0),
    }
}
