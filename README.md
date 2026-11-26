# Estel GPS

Monitor GNSS i assistent AGPS per a receptors u-blox, escrit en Rust (egui).

| Receptor | Configuració | Assistència | Satèl·lits / RF | Estat |
|---|---|---|---|---|
| u-blox 7 | missatges CFG clàssics | AID (AID-INI/ALM/EPH) | NAV-SVINFO, MON-HW | provat amb maquinari real |
| u-blox M8 | missatges CFG clàssics | MGA (MGA-INI, MGA-GPS-ALM, MGA-DBD) | NAV-SAT, MON-HW | segons especificació |
| u-blox M10 / F9 | claus CFG-VALSET/VALGET | MGA | NAV-SAT, MON-RF | segons especificació |

La generació es detecta automàticament amb MON-VER.
Dos modes de connexió (pestanya **Receptor → Connexió**, o `--gpsd` / `--direct[=/dev/ttyACM0]` per línia d'ordres):

- **gpsd** (`127.0.0.1:2947`): llegeix la posició i els satèl·lits en JSON i parla UBX amb el receptor a través de
  `?DEVICE={"hexdata":…}`, de manera que altres programes poden continuar usant el GPS alhora.
- **Directa**: obre el port sèrie i parla UBX directament (activa NAV-PVT, NAV-DOP i NAV-SVINFO); no cal gpsd.
  Cal ser al grup `uucp` i que gpsd estigui aturat (`sudo systemctl stop gpsd gpsd.socket`); el port es detecta
  automàticament (primer u-blox de `/dev/serial/by-id`) i es reconnecta sol si es desendolla.

## Funcions

- **Idiomes**: català, castellà i anglès. Per defecte s'agafa l'idioma del sistema (`LANGUAGE`, `LC_ALL`,
  `LC_MESSAGES`, `LANG`) i es pot canviar al selector de la barra superior. Les traduccions són a
  `src/translations.rs` (`cargo test` comprova que no en falti cap).

- **Tauler**: vista del cel, barres de senyal (amb indicador d'efemèride/almanac per satèl·lit) i mapa.
- **Mapa** (OpenStreetMap / OpenTopoMap): posició, cercle de precisió, rumb, gravació de traça i exportació GPX
  (a `~/Documents/Estel GPS/`).
  Amb **«Marca on soc»** (o clic dret) es marca la posició aproximada per a l'AGPS; la incertesa depèn del zoom
  i, si el receptor encara no té posició, l'assistència s'envia immediatament.
- **Cel**: satèl·lits rebuts + **previsió dels satèl·lits GPS sobre l'horitzó** calculada a partir de l'almanac
  (serveix per veure si l'antena veu el cel encara que no hi hagi senyal).
- **Senyal**: historial de 15 min del senyal (dB-Hz) per satèl·lit.
- **Precisió**: anàlisi estàtica (σ E/N/U, CEP50, CEP95, 2DRMS, núvol de punts).
- **Hora del sistema** (pestanya Receptor): compara l'hora GPS amb la del sistema i, amb un clic, ajusta el
  rellotge (i el de maquinari) amb `pkexec`. Útil en equips sense connexió a internet. Si no hi ha cap agent
  de polkit per demanar la contrasenya, l'aplicació mostra l'ordre equivalent amb `sudo` per copiar-la a una
  terminal. Precisió d'unes dècimes de segon (retard USB/gpsd); si el desfasament passa de 2 s, apareix un
  avís a la barra superior.
- **AGPS**:
  - hora del sistema (NTP) + posició aproximada → `UBX-AID-INI`
  - almanac GPS descarregat de USCG Navcen (YUMA) i codificat a `UBX-AID-ALM`
  - efemèrides d'u-blox **AssistNow Online** si hi poses un testimoni (gratuït a Thingstream)
  - **memòria cau**: cada 10 min desa les efemèrides (u-blox 7) o la base de dades de navegació MGA-DBD (M8/M10)
    i les restaura en reconnectar el receptor (< 4 h)
  - verificació: confirmacions ACK i lectura del que realment té el receptor
  - execució automàtica en connectar el receptor
- **Receptor**: sistemes GNSS (u-blox 7: GPS ⇄ GLONASS; M8/M10: GPS, Galileo, BeiDou, GLONASS, QZSS i SBAS
  combinables), SBAS/EGNOS, model dinàmic, freqüència 1–5 Hz, AssistNow Autonomous,
  reinici calent/tebi/fred amb mesura del **TTFF**, desar configuració.
- Indicadors de maquinari (MON-HW): AGC, soroll, interferència i estat de l'antena.

## Descarregar (AppImage)

La manera més fàcil és baixar l'AppImage de la pàgina de
[versions](https://github.com/GasparSegues/estel-gps/releases/latest). Funciona en qualsevol Linux x86_64
amb glibc 2.28 o posterior (Ubuntu 20.04+, Debian 10+, Fedora 29+…):

```sh
chmod +x Estel-GPS-*-x86_64.AppImage
./Estel-GPS-*-x86_64.AppImage
```

Si dona un error de FUSE (Ubuntu 22.04+ sense `libfuse2`), instal·leu `libfuse2` o executeu-la amb
`--appimage-extract-and-run`. Per a la connexió directa al port sèrie cal ser al grup `dialout`
(Debian/Ubuntu) o `uucp` (Arch).

Per generar-la: `packaging/build-appimage.sh` (cal `cargo-zigbuild`; compila contra glibc 2.28).
La versió surt de `Cargo.toml` i de git (`packaging/version.sh`). Si hi ha canvis sense commit o el codi ha
canviat des de l'etiqueta `vX.Y.Z` publicada, l'AppImage es marca com a versió de desenvolupament
(p. ex. `0.2.0+g1a2b3c4.dirty`). Amb `--release`, el script s'atura en aquests casos. La versió es veu a la
barra superior de l'aplicació i amb `estel-gps --version`.

Per publicar una versió nova: puja `version` a `Cargo.toml`, fes el commit, genera-la amb
`packaging/build-appimage.sh --release` i crea la versió `vX.Y.Z` a GitHub amb l'AppImage.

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
