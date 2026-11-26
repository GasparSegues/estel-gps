# Estel GPS

Monitor GNSS i assistent AGPS per a receptors u-blox (provat amb u-blox 7, USB `1546:01a7`), escrit en Rust (egui).
Dos modes de connexió (pestanya **Receptor → Connexió**, o `--gpsd` / `--direct[=/dev/ttyACM0]` per línia d'ordres):

- **gpsd** (`127.0.0.1:2947`): llegeix la posició i els satèl·lits en JSON i parla UBX amb el receptor a través de
  `?DEVICE={"hexdata":…}`, de manera que altres programes poden continuar usant el GPS alhora.
- **Directa**: obre el port sèrie i parla UBX directament (activa NAV-PVT, NAV-DOP i NAV-SVINFO); no cal gpsd.
  Cal ser al grup `uucp` i que gpsd estigui aturat (`sudo systemctl stop gpsd gpsd.socket`); el port es detecta
  automàticament (primer u-blox de `/dev/serial/by-id`) i es reconnecta sol si es desendolla.

## Funcions

- **Tauler**: vista del cel, barres de senyal (amb indicador d'efemèride/almanac per satèl·lit) i mapa.
- **Mapa** (OpenStreetMap / OpenTopoMap): posició, cercle de precisió, rumb, gravació de traça i exportació GPX
  (a `~/Documents/Estel GPS/`).
- **Cel**: satèl·lits rebuts + **previsió dels satèl·lits GPS sobre l'horitzó** calculada a partir de l'almanac
  (serveix per veure si l'antena veu el cel encara que no hi hagi senyal).
- **Senyal**: historial de 15 min del senyal (dB-Hz) per satèl·lit.
- **Precisió**: anàlisi estàtica (σ E/N/U, CEP50, CEP95, 2DRMS, núvol de punts).
- **AGPS**:
  - hora del sistema (NTP) + posició aproximada → `UBX-AID-INI`
  - almanac GPS descarregat de USCG Navcen (YUMA) i codificat a `UBX-AID-ALM`
  - efemèrides d'u-blox **AssistNow Online** si hi poses un testimoni (gratuït a Thingstream)
  - **memòria cau d'efemèrides**: cada 10 min desa les del receptor i les restaura en reconnectar-lo (< 4 h)
  - verificació: confirmacions ACK i lectura del que realment té el receptor
  - execució automàtica en connectar el receptor
- **Receptor**: GPS ⇄ GLONASS, SBAS/EGNOS, model dinàmic, freqüència 1–5 Hz, AssistNow Autonomous,
  reinici calent/tebi/fred amb mesura del **TTFF**, desar configuració.
- Indicadors de maquinari (MON-HW): AGC, soroll, interferència i estat de l'antena.

## Compilar i instal·lar

```sh
cargo build --release
install -Dm755 target/release/estel-gps ~/.local/bin/estel-gps
```

Prova per terminal (sense interfície): `estel-gps --agps-test` o `estel-gps --monitor [--direct] [--secs=30]`. Obrir directament una pestanya: `estel-gps --tab=agps`.

Fitxers: configuració a `~/.config/estel-gps/config.json`; almanac, efemèrides i tessel·les a `~/.cache/estel-gps/`.

## Requisits del sistema

- Mode gpsd: `gpsd` en marxa amb el receptor (`/etc/default/gpsd`, `GPSD_OPTIONS="-n"`).
- Mode directe: accés al port sèrie (grup `uucp` a Arch, `dialout` a Debian/Ubuntu).

Dependències de sistema per compilar a Linux: les habituals d'egui/wgpu (Wayland o X11, `libxkbcommon`, Vulkan o OpenGL).

## Llicència

[MIT](LICENSE). Les dades de mapa són © col·laboradors d'OpenStreetMap (ODbL) i OpenTopoMap (CC-BY-SA);
cal respectar la [política d'ús de tessel·les d'OSM](https://operations.osmfoundation.org/policies/tiles/).
L'almanac GPS prové de l'US Coast Guard Navigation Center (domini públic).
