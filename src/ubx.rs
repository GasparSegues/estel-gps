//! Protocol binari UBX de u-blox: construcció i anàlisi de trames.

pub const CLS_NAV: u8 = 0x01;
pub const CLS_ACK: u8 = 0x05;
pub const CLS_CFG: u8 = 0x06;
pub const CLS_MON: u8 = 0x0A;
pub const CLS_AID: u8 = 0x0B;

pub const NAV_SVINFO: u8 = 0x30;
pub const NAV_PVT: u8 = 0x07;
pub const NAV_DOP: u8 = 0x04;
pub const CFG_MSG: u8 = 0x01;
pub const ACK_NAK: u8 = 0x00;
pub const ACK_ACK: u8 = 0x01;
pub const CFG_RST: u8 = 0x04;
pub const CFG_RATE: u8 = 0x08;
pub const CFG_CFG: u8 = 0x09;
pub const CFG_SBAS: u8 = 0x16;
pub const CFG_NAVX5: u8 = 0x23;
pub const CFG_NAV5: u8 = 0x24;
pub const CFG_GNSS: u8 = 0x3E;
pub const MON_VER: u8 = 0x04;
pub const MON_HW: u8 = 0x09;
pub const AID_INI: u8 = 0x01;
pub const AID_HUI: u8 = 0x02;
pub const AID_ALM: u8 = 0x30;
pub const AID_EPH: u8 = 0x31;

#[derive(Clone, Debug)]
pub struct Msg {
    pub class: u8,
    pub id: u8,
    pub payload: Vec<u8>,
}

impl Msg {
    pub fn to_frame(&self) -> Vec<u8> {
        frame(self.class, self.id, &self.payload)
    }
}

fn checksum(data: &[u8]) -> (u8, u8) {
    let (mut a, mut b) = (0u8, 0u8);
    for &x in data {
        a = a.wrapping_add(x);
        b = b.wrapping_add(a);
    }
    (a, b)
}

pub fn frame(class: u8, id: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 8);
    f.extend_from_slice(&[0xB5, 0x62, class, id]);
    f.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    f.extend_from_slice(payload);
    let (a, b) = checksum(&f[2..]);
    f.push(a);
    f.push(b);
    f
}

pub fn name(class: u8, id: u8) -> String {
    let n = match (class, id) {
        (CLS_NAV, NAV_SVINFO) => "NAV-SVINFO",
        (CLS_NAV, NAV_PVT) => "NAV-PVT",
        (CLS_NAV, NAV_DOP) => "NAV-DOP",
        (CLS_CFG, CFG_MSG) => "CFG-MSG",
        (CLS_CFG, CFG_RST) => "CFG-RST",
        (CLS_CFG, CFG_RATE) => "CFG-RATE",
        (CLS_CFG, CFG_CFG) => "CFG-CFG",
        (CLS_CFG, CFG_SBAS) => "CFG-SBAS",
        (CLS_CFG, CFG_NAVX5) => "CFG-NAVX5",
        (CLS_CFG, CFG_NAV5) => "CFG-NAV5",
        (CLS_CFG, CFG_GNSS) => "CFG-GNSS",
        (CLS_MON, MON_VER) => "MON-VER",
        (CLS_MON, MON_HW) => "MON-HW",
        (CLS_AID, AID_INI) => "AID-INI",
        (CLS_AID, AID_HUI) => "AID-HUI",
        (CLS_AID, AID_ALM) => "AID-ALM",
        (CLS_AID, AID_EPH) => "AID-EPH",
        _ => return format!("UBX {class:02X}-{id:02X}"),
    };
    n.to_string()
}

/// Analitzador incremental: accepta bytes barrejats (JSON, NMEA, UBX) i extreu trames UBX vàlides.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    pub fn push(&mut self, data: &[u8]) -> Vec<Msg> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut i = 0;
        loop {
            // cerca sincronisme
            while i + 1 < self.buf.len() && !(self.buf[i] == 0xB5 && self.buf[i + 1] == 0x62) {
                i += 1;
            }
            if i + 6 > self.buf.len() {
                break;
            }
            let len = u16::from_le_bytes([self.buf[i + 4], self.buf[i + 5]]) as usize;
            if len > 2048 {
                i += 1;
                continue;
            }
            if i + 8 + len > self.buf.len() {
                break;
            }
            let (a, b) = checksum(&self.buf[i + 2..i + 6 + len]);
            if a == self.buf[i + 6 + len] && b == self.buf[i + 7 + len] {
                out.push(Msg {
                    class: self.buf[i + 2],
                    id: self.buf[i + 3],
                    payload: self.buf[i + 6..i + 6 + len].to_vec(),
                });
                i += 8 + len;
            } else {
                i += 1;
            }
        }
        self.buf.drain(..i.min(self.buf.len()));
        if self.buf.len() > 65536 {
            self.buf.clear();
        }
        out
    }
}

pub fn u16le(p: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([p[o], p[o + 1]])
}
pub fn i16le(p: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([p[o], p[o + 1]])
}
pub fn u32le(p: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}

// ---------- Missatges de configuració ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Restart {
    Hot,
    Warm,
    Cold,
}

pub fn cfg_rst(kind: Restart) -> Msg {
    let mask: u16 = match kind {
        Restart::Hot => 0x0000,
        Restart::Warm => 0x0001,
        Restart::Cold => 0xFFFF,
    };
    let mut p = mask.to_le_bytes().to_vec();
    p.push(0x02); // reinici controlat només del motor GNSS (no talla l'USB)
    p.push(0);
    Msg { class: CLS_CFG, id: CFG_RST, payload: p }
}

pub fn poll(class: u8, id: u8) -> Msg {
    Msg { class, id, payload: vec![] }
}

pub fn cfg_rate(meas_ms: u16) -> Msg {
    let mut p = meas_ms.to_le_bytes().to_vec();
    p.extend_from_slice(&1u16.to_le_bytes());
    p.extend_from_slice(&1u16.to_le_bytes()); // referència temps GPS
    Msg { class: CLS_CFG, id: CFG_RATE, payload: p }
}

pub fn cfg_nav5_dyn(model: u8) -> Msg {
    let mut p = vec![0u8; 36];
    p[0] = 0x01; // màscara: només model dinàmic
    p[2] = model;
    Msg { class: CLS_CFG, id: CFG_NAV5, payload: p }
}

/// Modifica una còpia de CFG-NAVX5 (llegida del receptor) per activar AOP i/o ACK d'aiding.
pub fn cfg_navx5_modify(polled: &[u8], aop: Option<bool>, ack_aiding: Option<bool>) -> Option<Msg> {
    if polled.len() < 40 {
        return None;
    }
    let mut p = polled[..40].to_vec();
    let mut mask: u16 = 0;
    if let Some(a) = aop {
        mask |= 1 << 14;
        p[27] = (p[27] & !1) | a as u8;
    }
    if let Some(a) = ack_aiding {
        mask |= 1 << 10;
        p[17] = a as u8;
    }
    p[2..4].copy_from_slice(&mask.to_le_bytes());
    Some(Msg { class: CLS_CFG, id: CFG_NAVX5, payload: p })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SbasMode {
    Off,
    Auto,
    Egnos,
}

pub fn cfg_sbas(mode: SbasMode) -> Msg {
    let (m, usage, scan1): (u8, u8, u32) = match mode {
        SbasMode::Off => (0, 0, 0),
        SbasMode::Auto => (1, 0x07, 0),
        // EGNOS: PRN 120, 123, 124, 126, 136
        SbasMode::Egnos => (1, 0x07, (1 << 0) | (1 << 3) | (1 << 4) | (1 << 6) | (1 << 16)),
    };
    let mut p = vec![m, usage, 3, 0];
    p.extend_from_slice(&scan1.to_le_bytes());
    Msg { class: CLS_CFG, id: CFG_SBAS, payload: p }
}

/// Bloc de configuració de CFG-GNSS
#[derive(Clone, Debug)]
pub struct GnssBlock {
    pub gnss_id: u8,
    pub res_trk: u8,
    pub max_trk: u8,
    pub enabled: bool,
}

pub fn parse_cfg_gnss(p: &[u8]) -> Option<(u8, Vec<GnssBlock>)> {
    if p.len() < 4 {
        return None;
    }
    let n = p[3] as usize;
    let mut v = Vec::new();
    for k in 0..n {
        let o = 4 + 8 * k;
        if o + 8 > p.len() {
            break;
        }
        v.push(GnssBlock {
            gnss_id: p[o],
            res_trk: p[o + 1],
            max_trk: p[o + 2],
            enabled: u32le(p, o + 4) & 1 != 0,
        });
    }
    Some((p[1], v))
}

/// Modifica una còpia de CFG-GNSS per activar els sistemes indicats (la resta es desactiven).
pub fn cfg_gnss_modify(polled: &[u8], enable: &[u8]) -> Option<Msg> {
    if polled.len() < 4 {
        return None;
    }
    let mut p = polled.to_vec();
    let n = p[3] as usize;
    for k in 0..n {
        let o = 4 + 8 * k;
        if o + 8 > p.len() {
            break;
        }
        let mut flags = u32le(&p, o + 4);
        if enable.contains(&p[o]) {
            flags |= 1;
        } else {
            flags &= !1;
        }
        p[o + 4..o + 8].copy_from_slice(&flags.to_le_bytes());
    }
    Some(Msg { class: CLS_CFG, id: CFG_GNSS, payload: p })
}

pub fn cfg_save() -> Msg {
    let mut p = Vec::new();
    p.extend_from_slice(&0u32.to_le_bytes());
    p.extend_from_slice(&0x061Fu32.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    p.push(0x17); // BBR + flash + EEPROM + SPI flash
    Msg { class: CLS_CFG, id: CFG_CFG, payload: p }
}

// ---------- Missatges de navegació / monitor ----------

#[derive(Clone, Debug, Default)]
pub struct SvInfo {
    pub svid: u8,
    pub flags: u8,
    pub quality: u8,
    pub cno: u8,
    pub elev: i8,
    pub azim: i16,
}

impl SvInfo {
    pub fn used(&self) -> bool {
        self.flags & 0x01 != 0
    }
    pub fn has_eph(&self) -> bool {
        self.flags & 0x08 != 0
    }
    pub fn has_alm(&self) -> bool {
        self.flags & 0x20 != 0
    }
    pub fn has_aop(&self) -> bool {
        self.flags & 0x40 != 0
    }
    pub fn quality_text(&self) -> &'static str {
        match self.quality {
            0 => "inactiu",
            1 => "cercant",
            2 => "adquirit",
            3 => "inutilitzable",
            4 => "codi enganxat",
            _ => "codi+portadora",
        }
    }
}

pub fn parse_svinfo(p: &[u8]) -> Vec<SvInfo> {
    if p.len() < 8 {
        return vec![];
    }
    let n = p[4] as usize;
    (0..n)
        .filter_map(|k| {
            let o = 8 + 12 * k;
            (o + 12 <= p.len()).then(|| SvInfo {
                svid: p[o + 1],
                flags: p[o + 2],
                quality: p[o + 3] & 0x0F,
                cno: p[o + 4],
                elev: p[o + 5] as i8,
                azim: i16le(p, o + 6),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct MonHw {
    pub noise: u16,
    pub agc: u16,
    pub antenna_status: u8,
    pub antenna_power: u8,
    pub jam_ind: u8,
    pub jam_state: u8,
}

impl MonHw {
    pub fn antenna_text(&self) -> &'static str {
        match self.antenna_status {
            0 => "inicialitzant",
            2 => "correcta",
            3 => "curtcircuit",
            4 => "oberta",
            _ => "integrada / desconeguda",
        }
    }
}

pub fn parse_monhw(p: &[u8]) -> Option<MonHw> {
    if p.len() < 46 {
        return None;
    }
    Some(MonHw {
        noise: u16le(p, 16),
        agc: u16le(p, 18),
        antenna_status: p[20],
        antenna_power: p[21],
        jam_state: (p[22] >> 2) & 0x03,
        jam_ind: p[45],
    })
}

pub fn parse_mon_ver(p: &[u8]) -> Vec<String> {
    let s = |b: &[u8]| String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or(&[])).trim().to_string();
    let mut v = Vec::new();
    if p.len() >= 40 {
        v.push(format!("SW {}", s(&p[0..30])));
        v.push(format!("HW {}", s(&p[30..40])));
        let mut o = 40;
        while o + 30 <= p.len() {
            v.push(s(&p[o..o + 30]));
            o += 30;
        }
    }
    v
}

// ---------- Mode directe (sense gpsd) ----------

/// CFG-MSG: freqüència d'un missatge al port actual (1 = cada solució).
pub fn cfg_msg(class: u8, id: u8, rate: u8) -> Msg {
    Msg { class: CLS_CFG, id: CFG_MSG, payload: vec![class, id, rate] }
}

pub fn i32le(p: &[u8], o: usize) -> i32 {
    i32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}

/// Solució de navegació (UBX-NAV-PVT, 84 bytes a u-blox 7, 92 a M8/M10).
#[derive(Clone, Debug, Default)]
pub struct Pvt {
    pub time: Option<String>,
    pub fix_type: u8,
    pub fix_ok: bool,
    pub diff: bool,
    pub num_sv: u8,
    pub lat: f64,
    pub lon: f64,
    pub height: f64,
    pub hmsl: f64,
    pub h_acc: f64,
    pub v_acc: f64,
    pub vel_d: f64,
    pub g_speed: f64,
    pub heading: f64,
    pub s_acc: f64,
    pub t_acc: f64,
    pub pdop: f64,
}

pub fn parse_pvt(p: &[u8]) -> Option<Pvt> {
    if p.len() < 84 {
        return None;
    }
    let valid = p[11];
    let time = (valid & 0x03 == 0x03).then(|| {
        let ms = (i32le(p, 16).max(0) / 1_000_000).min(999);
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            u16le(p, 4), p[6], p[7], p[8], p[9], p[10], ms
        )
    });
    Some(Pvt {
        time,
        fix_type: p[20],
        fix_ok: p[21] & 0x01 != 0,
        diff: p[21] & 0x02 != 0,
        num_sv: p[23],
        lon: i32le(p, 24) as f64 * 1e-7,
        lat: i32le(p, 28) as f64 * 1e-7,
        height: i32le(p, 32) as f64 / 1000.0,
        hmsl: i32le(p, 36) as f64 / 1000.0,
        h_acc: u32le(p, 40) as f64 / 1000.0,
        v_acc: u32le(p, 44) as f64 / 1000.0,
        vel_d: i32le(p, 56) as f64 / 1000.0,
        g_speed: i32le(p, 60) as f64 / 1000.0,
        heading: i32le(p, 64) as f64 * 1e-5,
        s_acc: u32le(p, 68) as f64 / 1000.0,
        t_acc: u32le(p, 12) as f64 * 1e-9,
        pdop: u16le(p, 76) as f64 * 0.01,
    })
}

/// (gdop, pdop, tdop, vdop, hdop)
pub fn parse_dop(p: &[u8]) -> Option<[f64; 5]> {
    if p.len() < 18 {
        return None;
    }
    let d = |o| u16le(p, o) as f64 * 0.01;
    Some([d(4), d(6), d(8), d(10), d(12)])
}
