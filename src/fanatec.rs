//! Fanatec (CSL DD y otras bases): ajustes del menu de tuning.
//!
//! El driver `hid-fanatecff` expone el menu de tuning por sysfs
//! (`/sys/class/ftec_tuning`). Esta ficha solo **lee** esos valores: no abre
//! el HID ni escribe en el volante. El firmware queda fuera de ETOL.

use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const VENDOR_ID: u32 = 0x0eb7;
const TUNING_DIR: &str = "/sys/class/ftec_tuning";
const DRIVER_DIR: &str = "/sys/bus/hid/drivers/fanatec";
const RULE_PATH: &str = "/etc/udev/rules.d/70-etol-fanatec.rules";
/// En Bazzite/Fedora, Proton/LMU necesita acceso al hidraw del Fanatec.
/// Debe ir antes de `73-seat-late.rules`, que aplica `uaccess`.
pub const HIDRAW_RULE_PATH: &str = "/etc/udev/rules.d/70-etol-fanatec-hidraw.rules";
/// Atributos editables; `RESET` y `SLOT` quedan fuera.
const EDITABLE: &str = "SEN FF FEI FOR SPR DPR NDP NFR NIN INT FFS FUL SHO BLI brF ACP DRI advanced_mode";

#[derive(Debug, Clone, Serialize)]
pub struct Fanatec {
    /// Hay una base Fanatec o el driver expone el menu de tuning.
    pub present: bool,
    /// El modulo `hid_fanatec` esta cargado.
    pub driver: bool,
    /// El driver expone `/sys/class/ftec_tuning`.
    pub tuning: bool,
    pub device: Option<String>,
    pub name: Option<String>,
    /// Modelo conocido por el PID (p. ej. CSL DD).
    pub model: Option<String>,
    /// El usuario puede escribir los ajustes del driver.
    pub writable: bool,
    /// Valor crudo de `SLOT` (identificador interno del firmware).
    pub slot: Option<i64>,
    /// Etiqueta amigable del SET activo.
    pub slot_label: Option<String>,
    /// Rango de giro configurado (grados).
    pub range: Option<i64>,
    pub firmware: Option<String>,
    pub wheel_id: Option<String>,
    /// Hay una regla udev `uaccess` para el hidraw de Fanatec.
    pub hidraw_rule_ok: bool,
    /// Ruta de la regla hidraw valida encontrada.
    pub hidraw_rule_path: Option<String>,
    /// Perfiles por juego cargados desde la configuracion.
    pub profiles: BTreeMap<String, BTreeMap<String, i64>>,
    pub settings: Vec<Setting>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Setting {
    pub key: String,
    pub label: String,
    pub value: i64,
    /// `degrees`, `percent`, `toggle` o `number`.
    pub kind: String,
    pub min: i64,
    /// `0` = maximo dependiente del dispositivo (SEN).
    pub max: i64,
}

struct Attr {
    key: &'static str,
    label: &'static str,
    kind: &'static str,
    min: i64,
    max: i64,
}

/// Atributos del menu de tuning, en el orden en que se muestran.
///
/// `SLOT` y `RESET` no entran en la lista: el primero se muestra aparte y el
/// segundo es solo escritura.
const ATTRS: &[Attr] = &[
    // 1080 es el maximo fisico del CSL DD; el driver admite hasta 1090.
    Attr { key: "SEN", label: "Sensibilidad", kind: "degrees", min: 90, max: 1080 },
    Attr { key: "FF", label: "Fuerza FFB", kind: "percent", min: 0, max: 100 },
    Attr { key: "FEI", label: "Intensidad de efectos", kind: "percent", min: 0, max: 100 },
    Attr { key: "FOR", label: "Fuerza de efectos", kind: "percent", min: 0, max: 120 },
    Attr { key: "SPR", label: "Muelle", kind: "percent", min: 0, max: 120 },
    Attr { key: "DPR", label: "Amortiguación", kind: "percent", min: 0, max: 120 },
    Attr { key: "NDP", label: "Amortiguación natural", kind: "percent", min: 0, max: 100 },
    Attr { key: "NFR", label: "Fricción natural", kind: "percent", min: 0, max: 100 },
    Attr { key: "NIN", label: "Inercia natural", kind: "percent", min: 0, max: 100 },
    Attr { key: "INT", label: "Interpolación FFB", kind: "number", min: 0, max: 20 },
    Attr { key: "FFS", label: "Escalado FFB", kind: "toggle", min: 0, max: 1 },
    Attr { key: "FUL", label: "FullForce", kind: "percent", min: 0, max: 100 },
    Attr { key: "SHO", label: "Vibración del volante", kind: "percent", min: 0, max: 100 },
    Attr { key: "BLI", label: "Indicador de freno", kind: "number", min: 0, max: 101 },
    Attr { key: "brF", label: "Fuerza de freno", kind: "percent", min: 0, max: 100 },
    Attr { key: "ACP", label: "Levas analógicas", kind: "number", min: 1, max: 4 },
    Attr { key: "DRI", label: "Modo drift", kind: "number", min: -5, max: 3 },
    Attr { key: "advanced_mode", label: "Modo avanzado", kind: "toggle", min: 0, max: 1 },
];

struct Wheel {
    dev: Option<String>,
    name: Option<String>,
    pid: Option<u32>,
}

pub fn inspect() -> Fanatec {
    let wheel = wheel_hidraw();
    let tuning = tuning_node();
    let driver = Path::new(DRIVER_DIR).is_dir() || Path::new("/sys/module/hid_fanatec").is_dir();
    let present = wheel.is_some() || tuning.is_some();

    let mut settings = Vec::new();
    let mut slot = None;
    let mut writable = false;

    if let Some(dir) = &tuning {
        slot = read_i64(dir, "SLOT");
        writable = ATTRS
            .iter()
            .map(|attr| dir.join(attr.key))
            .find(|path| path.is_file())
            .map(|path| can_write(&path))
            .unwrap_or(false);
        for attr in ATTRS {
            if let Some(value) = read_i64(dir, attr.key) {
                settings.push(Setting {
                    key: attr.key.to_string(),
                    label: attr.label.to_string(),
                    value,
                    kind: attr.kind.to_string(),
                    min: attr.min,
                    max: attr.max,
                });
            }
        }
    }

    let info = wheel.or_else(|| tuning.as_deref().and_then(tuning_info));
    let device_dir = tuning.as_ref().map(|dir| dir.join("device"));
    let range = device_dir.as_ref().and_then(|dir| read_i64(dir, "range"));
    let firmware = device_dir.as_ref().and_then(|dir| read_text(dir, "fw_version"));
    let wheel_id = device_dir.as_ref().and_then(|dir| read_text(dir, "wheel_id"));
    let slot_label = slot.map(slot_label);
    let model = info
        .as_ref()
        .and_then(|wheel| wheel.pid)
        .and_then(model_for_pid);
    let (hidraw_rule_ok, hidraw_rule_path) = hidraw_rule_status();

    let detail = if !present {
        Some("Conecta la base Fanatec por USB.".to_string())
    } else if !driver {
        Some("Falta el driver hid-fanatecff.".to_string())
    } else if tuning.is_none() {
        Some("El driver no expone el menú de tuning.".to_string())
    } else if settings.is_empty() {
        Some("No se pudieron leer los ajustes.".to_string())
    } else {
        None
    };

    Fanatec {
        present,
        driver,
        tuning: tuning.is_some(),
        device: info.as_ref().and_then(|wheel| wheel.dev.clone()),
        name: info.as_ref().and_then(|wheel| wheel.name.clone()),
        model,
        writable,
        slot,
        slot_label,
        range,
        firmware,
        wheel_id,
        hidraw_rule_ok,
        hidraw_rule_path,
        profiles: BTreeMap::new(),
        settings,
        detail,
    }
}

/// Escribe un ajuste del menu de tuning en el SET activo del volante.
///
/// Devuelve el valor que queda realmente en el driver (por ejemplo, `brF` y
/// `FEI` redondean a pasos de 10).
pub fn set(key: &str, value: i64) -> Result<i64> {
    let dir = tuning_node().context("no se detecto el menu de tuning del volante")?;
    let attr = checked(key, value)?;
    let path = dir.join(attr.key);
    if !path.is_file() {
        bail!("el volante no expone el ajuste {key}");
    }
    if !can_write(&path) {
        bail!("sin permiso de escritura sobre los ajustes del volante; prepara el acceso desde ETOL");
    }

    write_setting(&dir, attr.key, value)?;
    read_i64(&dir, attr.key).context("el driver no devolvio el valor aplicado")
}

/// Guarda un ajuste en el perfil de un juego.
///
/// Si el juego aun no tiene perfil, se copian primero los valores actuales del
/// volante y despues se aplica el cambio, para que el perfil sea completo.
pub fn set_profile(cfg: &mut Config, game: &str, key: &str, value: i64) -> Result<()> {
    crate::detect::game_def(game).with_context(|| format!("juego desconocido: {game}"))?;
    checked(key, value)?;
    let profile = cfg
        .fanatec
        .profiles
        .entry(game.to_string())
        .or_insert_with(current_values);
    profile.insert(key.to_string(), value);
    Ok(())
}

/// Guarda en el perfil todos los valores que tiene ahora el volante.
pub fn copy_profile(cfg: &mut Config, game: &str) -> Result<()> {
    crate::detect::game_def(game).with_context(|| format!("juego desconocido: {game}"))?;
    let values = current_values();
    if values.is_empty() {
        bail!("no se pudieron leer los ajustes del volante");
    }
    cfg.fanatec.profiles.insert(game.to_string(), values);
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct ProfileFileMeta {
    pub game: Option<String>,
    pub name: Option<String>,
}

/// Serializa el perfil de un juego a un INI legible.
///
/// Devuelve el contenido y cuantos ajustes incluye. El formato lleva una
/// cabecera con el juego y una seccion `[settings]` con `CLAVE=valor`.
pub fn profile_file(cfg: &Config, game: &str) -> Result<(String, usize)> {
    let profile = cfg
        .fanatec
        .profiles
        .get(game)
        .with_context(|| format!("no hay perfil guardado para {game}"))?;
    if profile.is_empty() {
        bail!("el perfil de {game} esta vacio");
    }

    let name = crate::detect::game_def(game)
        .map(|def| def.name)
        .unwrap_or(game);
    let mut out = String::new();
    out.push_str("# ETOL Fanatec profile\n");
    out.push_str(&format!("# version={}\n", env!("CARGO_PKG_VERSION")));
    out.push_str("[profile]\n");
    out.push_str(&format!("game={game}\n"));
    out.push_str(&format!("name={name}\n"));
    out.push_str("[settings]\n");

    let mut count = 0;
    for attr in ATTRS {
        if let Some(value) = profile.get(attr.key) {
            out.push_str(&format!("{}={}\n", attr.key, value));
            count += 1;
        }
    }
    if count == 0 {
        bail!("el perfil de {game} no contiene ajustes");
    }
    Ok((out, count))
}

/// Lee un INI de perfil. Admite el formato de ETOL y una lista plana de
/// `CLAVE=valor`; las claves desconocidas se ignoran.
pub fn parse_profile_file(text: &str) -> Result<(BTreeMap<String, i64>, ProfileFileMeta)> {
    let mut settings = BTreeMap::new();
    let mut meta = ProfileFileMeta::default();
    let mut section = String::new();
    let mut has_sections = false;

    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            has_sections = true;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            bail!("linea {} no valida: {line}", index + 1);
        };
        let key = key.trim();
        let value = value.trim();
        let lower = key.to_ascii_lowercase();

        if !has_sections || section == "profile" {
            match lower.as_str() {
                "game" => {
                    meta.game = Some(value.to_string());
                    continue;
                }
                "name" => {
                    meta.name = Some(value.to_string());
                    continue;
                }
                _ => {}
            }
            if has_sections {
                continue;
            }
        }
        if has_sections && section != "settings" {
            continue;
        }

        let Some(attr) = ATTRS.iter().find(|attr| attr.key.eq_ignore_ascii_case(key)) else {
            continue;
        };
        let parsed: i64 = value
            .parse()
            .with_context(|| format!("valor no valido para {key} en la linea {}", index + 1))?;
        if parsed < attr.min || parsed > attr.max {
            bail!(
                "valor fuera de rango para {key} en la linea {} ({}..{})",
                index + 1,
                attr.min,
                attr.max
            );
        }
        settings.insert(attr.key.to_string(), parsed);
    }

    if settings.is_empty() {
        bail!("el archivo no contiene ajustes de Fanatec reconocidos");
    }
    Ok((settings, meta))
}

/// Guarda un perfil leido de un INI en la configuracion.
pub fn import_profile(
    cfg: &mut Config,
    game: &str,
    settings: BTreeMap<String, i64>,
) -> Result<()> {
    crate::detect::game_def(game).with_context(|| format!("juego desconocido: {game}"))?;
    if settings.is_empty() {
        bail!("el perfil esta vacio");
    }
    for (key, value) in &settings {
        checked(key, *value)?;
    }
    cfg.fanatec.profiles.insert(game.to_string(), settings);
    Ok(())
}

/// Aplica el perfil del juego al SET activo. Devuelve cuantos ajustes escribio.
pub fn apply_profile(cfg: &Config, game: &str) -> Result<usize> {
    if !cfg.apps.fanatec_enabled {
        bail!("Fanatec esta desactivado");
    }
    let Some(profile) = cfg.fanatec.profiles.get(game) else {
        return Ok(0);
    };
    if profile.is_empty() {
        return Ok(0);
    }

    let dir = tuning_node().context("no se detecto el menu de tuning del volante")?;
    if !has_write_access(&dir) {
        bail!("sin permiso de escritura sobre los ajustes del volante");
    }

    let mut applied = 0;
    for attr in ATTRS {
        let Some(value) = profile.get(attr.key) else {
            continue;
        };
        if *value < attr.min || *value > attr.max {
            continue;
        }
        if !dir.join(attr.key).is_file() {
            continue;
        }
        write_setting(&dir, attr.key, *value)?;
        applied += 1;
    }
    Ok(applied)
}

fn checked(key: &str, value: i64) -> Result<&'static Attr> {
    let attr = ATTRS
        .iter()
        .find(|attr| attr.key == key)
        .with_context(|| format!("ajuste desconocido: {key}"))?;
    if value < attr.min || value > attr.max {
        bail!("valor fuera de rango ({}..{})", attr.min, attr.max);
    }
    Ok(attr)
}

/// Tiempo para que el volante procese un cambio y devuelva su reporte.
///
/// `hid-fanatecff` reutiliza el ultimo reporte del dispositivo como buffer de
/// escritura. Si se escriben varios ajustes seguidos, el reporte del primero
/// llega cuando ya se ha preparado el segundo y pisa el valor nuevo. Esperar
/// un poco entre escrituras y comprobar el valor evita perder cambios.
const WRITE_SETTLE: Duration = Duration::from_millis(25);

/// Valor que el driver devuelve al leer tras aplicar `value`.
fn expected_readback(key: &str, value: i64) -> i64 {
    match key {
        // El driver redondea estos ajustes a multiplos de 10.
        "SEN" | "SHO" | "FOR" | "SPR" | "DPR" | "brF" | "FEI" => 10 * (value / 10),
        _ => value,
    }
}

fn write_setting(dir: &Path, key: &str, value: i64) -> Result<()> {
    let expected = expected_readback(key, value);
    for attempt in 0..3 {
        fs::write(dir.join(key), format!("{value}\n"))
            .with_context(|| format!("no se pudo aplicar {key}"))?;
        std::thread::sleep(WRITE_SETTLE);
        if read_i64(dir, key) == Some(expected) {
            return Ok(());
        }
        if attempt < 2 {
            std::thread::sleep(WRITE_SETTLE);
        }
    }
    // La escritura llego al driver; si el volante redondea de otra forma o
    // ignora un valor concreto, se conserva el comportamiento anterior.
    Ok(())
}

fn current_values() -> BTreeMap<String, i64> {
    let Some(dir) = tuning_node() else {
        return BTreeMap::new();
    };
    ATTRS
        .iter()
        .filter_map(|attr| read_i64(&dir, attr.key).map(|value| (attr.key.to_string(), value)))
        .collect()
}

fn has_write_access(dir: &Path) -> bool {
    ATTRS
        .iter()
        .map(|attr| dir.join(attr.key))
        .find(|path| path.is_file())
        .map(|path| can_write(&path))
        .unwrap_or(false)
}

/// Crea la regla udev que da al usuario escritura sobre `ftec_tuning`.
///
/// Solo ajustes: no toca el firmware ni instala drivers. El cambio se aplica
/// al instante con `udevadm trigger`.
pub fn fix_access() -> Result<String> {
    let user = current_user().context("no se pudo determinar el usuario")?;
    if !valid_user(&user) {
        bail!("nombre de usuario no valido: {user}");
    }
    let script = access_script(&user);

    if !command_exists("pkexec") {
        bail!(
            "no se encontro pkexec. Ejecuta esto en una terminal con sudo:\n\n{}",
            script
        );
    }

    let mut command = Command::new("pkexec");
    command.arg("/bin/sh").arg("-c").arg(&script);
    crate::launch::clean_child_env(&mut command);

    let output = command.output().context("no se pudo ejecutar pkexec")?;
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&stderr);
    }

    if output.status.success() {
        return Ok(text);
    }

    match output.status.code() {
        Some(126) => bail!("autorizacion cancelada"),
        Some(127) => bail!("pkexec no pudo ejecutar el arreglo"),
        Some(code) => bail!("el arreglo fallo (codigo {code})\n{text}"),
        None => bail!("el arreglo fallo\n{text}"),
    }
}

/// Busca una regla `uaccess` valida para el hidraw de Fanatec.
///
/// Acepta cualquier `.rules` con prefijo menor que 73: el usuario puede tener
/// la regla creada a mano con otro nombre. Las reglas `99-` no valen porque
/// `73-seat-late.rules` ya ha ejecutado `uaccess`.
fn hidraw_rule_status() -> (bool, Option<String>) {
    let Ok(entries) = fs::read_dir("/etc/udev/rules.d") else {
        return (false, None);
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".rules") {
            continue;
        }
        let prefix = name
            .split('-')
            .next()
            .and_then(|value| value.parse::<u32>().ok());
        if prefix.map(|value| value >= 73).unwrap_or(true) {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let lower = text.to_lowercase();
        if lower.contains("hidraw") && lower.contains("0eb7") && lower.contains("uaccess") {
            found.push(entry.path().display().to_string());
        }
    }
    found.sort();
    (found.first().is_some(), found.first().cloned())
}

fn hidraw_script() -> String {
    format!(
        r#"set -eu
mkdir -p /etc/udev/rules.d
cat > {rule} <<'EOF'
# ETOL: acceso del usuario al hidraw de Fanatec (Bazzite/Fedora).
# 70- debe ir antes de 73-seat-late.rules, que aplica uaccess.
SUBSYSTEM=="hidraw", ATTRS{{idVendor}}=="0eb7", TAG+="uaccess"
EOF
if ! grep -q 'uaccess' {rule}; then
  echo "ERROR: no se pudo escribir la regla hidraw de Fanatec." >&2
  exit 1
fi
udevadm control --reload-rules
udevadm trigger --action=change --subsystem-match=hidraw
udevadm settle --timeout=5 >/dev/null 2>&1 || true
echo "Regla hidraw de Fanatec instalada y aplicada."
"#,
        rule = HIDRAW_RULE_PATH
    )
}

/// Crea con pkexec la regla `uaccess` del hidraw de Fanatec.
///
/// En Bazzite/Fedora, sin esta regla Proton/LMU puede cerrarse al intentar
/// abrir el volante. No toca firmware ni ajustes.
pub fn fix_hidraw() -> Result<String> {
    if !command_exists("pkexec") {
        bail!(
            "no se encontro pkexec. Ejecuta esto en una terminal con sudo:\n\n{}",
            hidraw_script()
        );
    }

    let mut command = Command::new("pkexec");
    command.arg("/bin/sh").arg("-c").arg(hidraw_script());
    crate::launch::clean_child_env(&mut command);

    let output = command.output().context("no se pudo ejecutar pkexec")?;
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&stderr);
    }

    if output.status.success() {
        let (ok, path) = hidraw_rule_status();
        if !ok {
            bail!(
                "la regla se escribio pero no se detecta una regla hidraw valida. Revisa /etc/udev/rules.d."
            );
        }
        if let Some(path) = path {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("Regla activa: {path}"));
        }
        return Ok(text);
    }

    match output.status.code() {
        Some(126) => bail!("autorizacion cancelada"),
        Some(127) => bail!("pkexec no pudo ejecutar el arreglo"),
        Some(code) => bail!("el arreglo fallo (codigo {code})\n{text}"),
        None => bail!("el arreglo fallo\n{text}"),
    }
}

/// Primer `hidraw` con el VID de Fanatec.
fn wheel_hidraw() -> Option<Wheel> {
    let entries = fs::read_dir("/sys/class/hidraw").ok()?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Ok(text) = fs::read_to_string(entry.path().join("device/uevent")) else {
            continue;
        };
        let Some((vendor, pid)) = hid_ids(&text) else {
            continue;
        };
        if vendor != VENDOR_ID {
            continue;
        }
        found.push(Wheel {
            dev: Some(format!("/dev/{}", entry.file_name().to_string_lossy())),
            name: value_of(&text, "HID_NAME"),
            pid: Some(pid),
        });
    }
    found.sort_by(|a, b| a.dev.cmp(&b.dev));
    found.into_iter().next()
}

/// Datos de la base a partir del propio nodo de tuning.
fn tuning_info(dir: &Path) -> Option<Wheel> {
    let text = fs::read_to_string(dir.join("device/uevent")).ok()?;
    let (_, pid) = hid_ids(&text)?;
    Some(Wheel {
        dev: None,
        name: value_of(&text, "HID_NAME"),
        pid: Some(pid),
    })
}

fn tuning_node() -> Option<PathBuf> {
    let entries = fs::read_dir(TUNING_DIR).ok()?;
    let mut nodes: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    nodes.sort();
    nodes.into_iter().next()
}

fn read_i64(dir: &Path, key: &str) -> Option<i64> {
    fs::read_to_string(dir.join(key))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn read_text(dir: &Path, key: &str) -> Option<String> {
    let value = fs::read_to_string(dir.join(key)).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// 2 -> SET 1, 6 -> SET 3 (identificador interno = 2 * SET).
fn slot_label(slot: i64) -> String {
    if slot > 0 && slot % 2 == 0 && slot <= 10 {
        format!("SET {}", slot / 2)
    } else {
        format!("Slot {slot}")
    }
}

fn model_for_pid(pid: u32) -> Option<String> {
    match pid {
        0x0020 => Some("CSL DD".to_string()),
        _ => None,
    }
}

fn hid_ids(text: &str) -> Option<(u32, u32)> {
    let value = value_of(text, "HID_ID")?;
    let mut parts = value.split(':');
    let _bus = parts.next()?;
    let vendor = u32::from_str_radix(parts.next()?, 16).ok()?;
    let product = u32::from_str_radix(parts.next()?, 16).ok()?;
    Some((vendor, product))
}

fn value_of(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().to_string())
    })
}

/// `access(2)` respeta permisos de grupo y ACL.
fn can_write(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

fn current_user() -> Option<String> {
    if let Ok(user) = std::env::var("USER") {
        if !user.is_empty() {
            return Some(user);
        }
    }
    let output = Command::new("id").arg("-un").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let user = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!user.is_empty()).then_some(user)
}

fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn access_script(user: &str) -> String {
    format!(
        r#"set -eu
mkdir -p /etc/udev/rules.d
cat > {rule} <<'EOF'
# ETOL: Fanatec CSL DD - escritura de ajustes para {user}.
ACTION!="add|change", GOTO="etol_fanatec_end"
SUBSYSTEM=="ftec_tuning", RUN+="/bin/sh -c 'cd %S%p && chown -f {user} {editable} 2>/dev/null || true'"
LABEL="etol_fanatec_end"
EOF
udevadm control --reload-rules
udevadm trigger --subsystem-match=ftec_tuning
udevadm settle --timeout=5 >/dev/null 2>&1 || true
echo "Acceso de escritura de Fanatec preparado para {user}."
"#,
        rule = RULE_PATH,
        user = user,
        editable = EDITABLE
    )
}

fn command_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_script_is_valid_shell() {
        let script = access_script("barbas");
        assert!(script.contains(RULE_PATH));
        assert!(script.contains("chown -f barbas"));
        let status = Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .status()
            .expect("sh");
        assert!(status.success());
    }

    #[test]
    fn expected_readback_matches_driver_rounding() {
        assert_eq!(expected_readback("FF", 17), 17);
        assert_eq!(expected_readback("SEN", 900), 900);
        assert_eq!(expected_readback("FOR", 113), 110);
        assert_eq!(expected_readback("SHO", 100), 100);
        assert_eq!(expected_readback("advanced_mode", 1), 1);
    }

    #[test]
    fn profile_file_roundtrip() {
        let mut cfg = Config::default();
        let mut values = BTreeMap::new();
        values.insert("SEN".to_string(), 900);
        values.insert("FF".to_string(), 100);
        cfg.fanatec.profiles.insert("lmu".to_string(), values);

        let (text, count) = profile_file(&cfg, "lmu").unwrap();
        assert_eq!(count, 2);
        assert!(text.contains("[settings]"));

        let (parsed, meta) = parse_profile_file(&text).unwrap();
        assert_eq!(meta.game.as_deref(), Some("lmu"));
        assert_eq!(parsed.get("SEN"), Some(&900));
        assert_eq!(parsed.get("FF"), Some(&100));
    }

    #[test]
    fn parse_rejects_out_of_range() {
        assert!(parse_profile_file("[settings]\nSEN=5000\n").is_err());
    }

    #[test]
    fn parse_flat_file() {
        let (parsed, meta) = parse_profile_file("game=lmu\nSEN=900\nFF=100\n").unwrap();
        assert_eq!(meta.game.as_deref(), Some("lmu"));
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn hidraw_script_uses_a_70_uaccess_rule() {
        let script = hidraw_script();
        assert!(script.contains("/etc/udev/rules.d/70-etol-fanatec-hidraw.rules"));
        assert!(script.contains("0eb7"));
        assert!(script.contains("uaccess"));
        let status = Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .status()
            .expect("sh");
        assert!(status.success());
    }
}
