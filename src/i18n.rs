//! Traduccions de la interfície: català (idioma base), castellà i anglès.
//!
//! La clau de cada text és el mateix text en català, escrit amb `tr!`:
//!
//! ```ignore
//! tr!("Sense posició")                       // -> &'static str
//! tr!("Almanac al receptor: {}/32", nalm)    // -> String
//! ```
//!
//! Les traduccions són a `translations.rs`. Els marcadors admesos són `{}`, `{0}`
//! (posicional, per si una traducció ha de canviar l'ordre) i especificacions
//! d'amplada i precisió com `{:.1}`, `{:>5}` o `{:02}`.
//! El test `every_key_is_translated` comprova que no falti cap traducció.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ca = 0,
    Es = 1,
    En = 2,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::Ca, Lang::Es, Lang::En];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Ca => "ca",
            Lang::Es => "es",
            Lang::En => "en",
        }
    }

    /// Nom de l'idioma en el mateix idioma (per al selector).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Ca => "Català",
            Lang::Es => "Español",
            Lang::En => "English",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code)
    }

    /// Idioma per a un valor de locale (`ca_ES.UTF-8`, `es`, `en_GB`…).
    fn from_locale(loc: &str) -> Option<Lang> {
        let l = loc.trim();
        if l.is_empty() || l == "C" || l == "POSIX" || l.starts_with("C.") {
            return None;
        }
        let base: String = l.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_lowercase();
        Some(match base.as_str() {
            "ca" => Lang::Ca,
            // gallec i basc: el castellà és més proper per a la majoria d'usuaris
            "es" | "gl" | "eu" => Lang::Es,
            _ => Lang::En,
        })
    }
}

static LANG: AtomicU8 = AtomicU8::new(Lang::Ca as u8);

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Es,
        2 => Lang::En,
        _ => Lang::Ca,
    }
}

pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Ordering::Relaxed);
}

/// Aplica l'idioma desat a la configuració ("" = el del sistema).
pub fn apply(code: &str) {
    set_lang(Lang::from_code(code).unwrap_or_else(system_lang));
}

/// Idioma del sistema segons LANGUAGE, LC_ALL, LC_MESSAGES i LANG (en aquest ordre).
pub fn system_lang() -> Lang {
    let get = |k: &str| std::env::var(k).unwrap_or_default();
    // LANGUAGE és una llista de preferència ("ca:es:en"): s'agafa el primer idioma conegut
    for part in get("LANGUAGE").split(':') {
        let base: String = part.chars().take(2).collect::<String>().to_lowercase();
        if let Some(l) = Lang::from_code(&base) {
            return l;
        }
    }
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(l) = Lang::from_locale(&get(k)) {
            return l;
        }
    }
    Lang::En
}

fn table() -> &'static HashMap<&'static str, [&'static str; 2]> {
    static T: OnceLock<HashMap<&'static str, [&'static str; 2]>> = OnceLock::new();
    T.get_or_init(|| crate::translations::TEXTS.iter().map(|&(ca, es, en)| (ca, [es, en])).collect())
}

/// Tradueix un text català a l'idioma actiu (si no hi ha traducció, es queda en català).
pub fn tr(ca: &'static str) -> &'static str {
    match lang() {
        Lang::Ca => ca,
        l => table().get(ca).map(|t| t[l as usize - 1]).unwrap_or(ca),
    }
}

/// Omple els marcadors `{}` d'un text traduït.
pub fn fmt(pat: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pat.len() + 16);
    let mut it = pat.chars().peekable();
    let mut next = 0usize;
    while let Some(c) = it.next() {
        match c {
            '{' if it.peek() == Some(&'{') => {
                it.next();
                out.push('{');
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
                out.push('}');
            }
            '{' => {
                let mut spec = String::new();
                for c in it.by_ref() {
                    if c == '}' {
                        break;
                    }
                    spec.push(c);
                }
                let (idx, fs) = spec.split_once(':').unwrap_or((&spec, ""));
                let i = idx.trim().parse::<usize>().unwrap_or_else(|_| {
                    next += 1;
                    next - 1
                });
                match args.get(i) {
                    Some(a) => out += &format_one(*a, fs),
                    None => {
                        out.push('{');
                        out += &spec;
                        out.push('}');
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Aplica una especificació de format ([[farciment]alineació][0][amplada][.precisió]).
fn format_one(a: &dyn Display, spec: &str) -> String {
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let mut fill = ' ';
    let mut align = None;
    if chars.len() >= 2 && matches!(chars[1], '<' | '>' | '^') {
        fill = chars[0];
        align = Some(chars[1]);
        i = 2;
    } else if !chars.is_empty() && matches!(chars[0], '<' | '>' | '^') {
        align = Some(chars[0]);
        i = 1;
    }
    let mut zero = false;
    if chars.get(i) == Some(&'0') {
        zero = true;
        i += 1;
    }
    let num = |i: &mut usize| {
        let s: String = chars[*i..].iter().take_while(|c| c.is_ascii_digit()).collect();
        *i += s.len();
        s.parse::<usize>().ok()
    };
    let width = num(&mut i);
    let prec = if chars.get(i) == Some(&'.') {
        i += 1;
        num(&mut i)
    } else {
        None
    };
    let mut s = String::new();
    let _ = match prec {
        Some(p) => write!(s, "{a:.p$}"),
        None => write!(s, "{a}"),
    };
    let len = s.chars().count();
    let Some(w) = width.filter(|w| *w > len) else { return s };
    let pad = w - len;
    if zero && align.is_none() {
        let (sign, rest) = if s.starts_with(['-', '+']) { s.split_at(1) } else { ("", s.as_str()) };
        return format!("{sign}{}{rest}", "0".repeat(pad));
    }
    let f = |n: usize| fill.to_string().repeat(n);
    match align {
        Some('<') => s + &f(pad),
        Some('^') => f(pad / 2) + &s + &f(pad - pad / 2),
        // com a Rust: els números a la dreta i la resta a l'esquerra (aquí tot són valors: a la dreta)
        _ => f(pad) + &s,
    }
}

/// `tr!("text")` → `&'static str`; `tr!("text {}", x)` → `String`.
macro_rules! tr {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($a:expr),+ $(,)?) => {
        $crate::i18n::fmt($crate::i18n::tr($s), &[$(&$a as &dyn std::fmt::Display),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &[(&str, &str)] = &[
        ("agps.rs", include_str!("agps.rs")),
        ("app.rs", include_str!("app.rs")),
        ("assist.rs", include_str!("assist.rs")),
        ("clock.rs", include_str!("clock.rs")),
        ("config.rs", include_str!("config.rs")),
        ("gpsd.rs", include_str!("gpsd.rs")),
        ("main.rs", include_str!("main.rs")),
        ("state.rs", include_str!("state.rs")),
        ("ubx.rs", include_str!("ubx.rs")),
    ];

    /// Extreu els literals de `tr!("…")` d'un fitxer font, amb els escapaments de Rust resolts.
    fn keys_in(src: &str) -> Vec<String> {
        let mut keys = Vec::new();
        let mut rest = src;
        while let Some(p) = rest.find("tr!(") {
            rest = &rest[p + 4..];
            let t = rest.trim_start();
            let Some(body) = t.strip_prefix('"') else { continue };
            let mut key = String::new();
            let mut chars = body.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => key.push('\n'),
                        Some('t') => key.push('\t'),
                        Some('"') => key.push('"'),
                        Some('\\') => key.push('\\'),
                        Some('\'') => key.push('\''),
                        // continuació de línia: es salta el salt i els espais següents
                        Some('\n') => {
                            let s = chars.as_str().trim_start();
                            chars = s.chars();
                        }
                        Some(o) => {
                            key.push('\\');
                            key.push(o);
                        }
                        None => break,
                    },
                    c => key.push(c),
                }
            }
            keys.push(key);
        }
        keys
    }

    fn placeholders(s: &str) -> usize {
        s.replace("{{", "").matches('{').count()
    }

    #[test]
    fn every_key_is_translated() {
        let t = table();
        let mut missing = Vec::new();
        for (file, src) in SOURCES {
            for k in keys_in(src) {
                if !t.contains_key(k.as_str()) && !missing.iter().any(|(_, m)| m == &k) {
                    missing.push((*file, k));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "{} textos sense traducció:\n{}",
            missing.len(),
            missing.iter().map(|(f, k)| format!("  {f}: {k:?}")).collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn no_unused_or_duplicate_entries() {
        let used: std::collections::HashSet<String> = SOURCES.iter().flat_map(|(_, s)| keys_in(s)).collect();
        let mut seen = std::collections::HashSet::new();
        for (ca, _, _) in crate::translations::TEXTS {
            assert!(seen.insert(*ca), "entrada duplicada: {ca:?}");
            assert!(used.contains(*ca), "entrada que ja no es fa servir: {ca:?}");
        }
    }

    #[test]
    fn placeholders_match() {
        for (ca, es, en) in crate::translations::TEXTS {
            let n = placeholders(ca);
            assert_eq!(placeholders(es), n, "marcadors diferents (es): {ca:?} → {es:?}");
            assert_eq!(placeholders(en), n, "marcadors diferents (en): {ca:?} → {en:?}");
            assert!(!es.trim().is_empty() && !en.trim().is_empty(), "traducció buida: {ca:?}");
        }
    }

    #[test]
    fn formatting() {
        assert_eq!(fmt("{} de {}", &[&3, &"x"]), "3 de x");
        assert_eq!(fmt("{:.1} s", &[&2.345]), "2.3 s");
        assert_eq!(fmt("{1} {0}", &[&"a", &"b"]), "b a");
        assert_eq!(fmt("{:>5}|{:<3}|{:02}", &[&"ab", &1, &7]), "   ab|1  |07");
        assert_eq!(fmt("{{literal}} {}", &[&1]), "{literal} 1");
        assert_eq!(fmt("{:05.2}", &[&-1.5]), "-1.50");
    }

    #[test]
    fn locale_detection() {
        assert_eq!(Lang::from_locale("ca_ES.UTF-8"), Some(Lang::Ca));
        assert_eq!(Lang::from_locale("es_ES.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_locale("en_GB.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_locale("de_DE.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_locale("C.UTF-8"), None);
        assert_eq!(Lang::from_locale(""), None);
    }

    #[test]
    fn translation_switches_with_language() {
        set_lang(Lang::En);
        assert_eq!(tr("Sense posició"), "No position");
        set_lang(Lang::Es);
        assert_eq!(tr("Sense posició"), "Sin posición");
        set_lang(Lang::Ca);
        assert_eq!(tr("Sense posició"), "Sense posició");
    }
}
