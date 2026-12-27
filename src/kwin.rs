//! Regla de KWin para poner los dashboards de SimHub en la capa Overlay.
//!
//! KWin 6 permite forzar la capa de una ventana con una regla de ventanas.
//! La capa Overlay (9) queda por encima incluso de un juego a pantalla
//! completa, tambien si el juego usa Wayland nativo.
//!
//! ETOL deja la regla instalada pero desactivada, y solo la activa mientras
//! hay un simulador en marcha. Asi los dashboards no tapan el escritorio
//! cuando no se esta jugando.

use anyhow::{bail, Context, Result};
use std::process::Command;

pub const RULE_ID: &str = "e701a110-0001-4000-8000-000000000001";
const DESCRIPTION: &str = "ETOL: dashboards SimHub sobre el juego";
const TITLE_REGEX: &str = r".*\(WPF Renderer\)$";
/// En CachyOS/Wine la clase es `steam_proton`; en Bazzite/Bottles es
/// `simhubwpf.exe`. Una sola regla regex cubre las dos sin detectar el WM_CLASS
/// en tiempo de ejecucion.
const WINDOW_CLASS_REGEX: &str = r"(?i)^(steam_proton|simhubwpf[.]exe)$";

const QDBUS_NAMES: &[&str] = &["qdbus6", "qdbus-qt6", "qdbus"];
const QDBUS_PATHS: &[&str] = &[
    "/usr/bin/qdbus6",
    "/usr/bin/qdbus-qt6",
    "/usr/lib64/qt6/bin/qdbus",
    "/usr/lib/qt6/bin/qdbus",
    "/usr/bin/qdbus",
];
const KWRITE_NAMES: &[&str] = &["kwriteconfig6", "kwriteconfig5"];
const KWRITE_PATHS: &[&str] = &[
    "/usr/bin/kwriteconfig6",
    "/usr/bin/kwriteconfig5",
    "/usr/lib64/qt6/bin/kwriteconfig",
    "/usr/lib/qt6/bin/kwriteconfig",
];
const KREAD_NAMES: &[&str] = &["kreadconfig6", "kreadconfig5"];
const KREAD_PATHS: &[&str] = &[
    "/usr/bin/kreadconfig6",
    "/usr/bin/kreadconfig5",
    "/usr/lib64/qt6/bin/kreadconfig",
    "/usr/lib/qt6/bin/kreadconfig",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No hay KWin (por ejemplo, otra sesion grafica).
    Unavailable,
    /// Hay KWin pero ETOL aun no ha creado su regla.
    Missing,
    Disabled,
    Enabled,
}

fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.display().to_string());
        }
    }
    None
}

fn find_tool(names: &[&str], absolute: &[&str]) -> Option<String> {
    // Preferir el binario del sistema: en ~/.local/bin puede haber wrappers
    // (por ejemplo el interceptor de Bazzite) que cambien la clase escrita.
    for path in absolute {
        if std::path::Path::new(path).is_file() {
            return Some((*path).to_string());
        }
    }
    names.iter().find_map(|name| which(name))
}

fn kwrite_file(file: &str, group: &str, key: &str, value: &str) -> Result<()> {
    let tool = find_tool(KWRITE_NAMES, KWRITE_PATHS)
        .context("no se encontro kwriteconfig6/kwriteconfig5")?;
    let output = Command::new(tool)
        .args(["--file", file, "--group", group, "--key", key, value])
        .output()
        .context("no se pudo ejecutar kwriteconfig")?;
    if !output.status.success() {
        bail!(
            "kwriteconfig fallo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn kwrite(group: &str, key: &str, value: &str) -> Result<()> {
    kwrite_file("kwinrulesrc", group, key, value)
}

fn kread_file(file: &str, group: &str, key: &str) -> Option<String> {
    let tool = find_tool(KREAD_NAMES, KREAD_PATHS)?;
    let output = Command::new(tool)
        .args(["--file", file, "--group", group, "--key", key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn kread(group: &str, key: &str) -> Option<String> {
    kread_file("kwinrulesrc", group, key)
}

/// Lee una clave de un fichero de configuracion de KDE (`kwinrulesrc`, `kwinrc`).
pub fn get_value(file: &str, group: &str, key: &str) -> Option<String> {
    kread_file(file, group, key)
}

/// Escribe una clave en un fichero de configuracion de KDE.
pub fn set_value(file: &str, group: &str, key: &str, value: &str) -> Result<()> {
    kwrite_file(file, group, key, value)
}

/// Borra una clave de un fichero de configuracion de KDE.
pub fn delete_value(file: &str, group: &str, key: &str) -> Result<()> {
    let tool = find_tool(KWRITE_NAMES, KWRITE_PATHS)
        .context("no se encontro kwriteconfig6/kwriteconfig5")?;
    let output = Command::new(tool)
        .args(["--file", file, "--group", group, "--key", key, "--delete"])
        .output()
        .context("no se pudo ejecutar kwriteconfig")?;
    if !output.status.success() {
        bail!(
            "kwriteconfig --delete fallo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Ejecuta una llamada a qdbus contra KWin.
pub fn qdbus(args: &[&str]) -> Result<String> {
    let tool = find_tool(QDBUS_NAMES, QDBUS_PATHS)
        .context("no se encontro qdbus6/qdbus-qt6/qdbus")?;
    let output = Command::new(tool)
        .args(args)
        .output()
        .context("no se pudo ejecutar qdbus")?;
    if !output.status.success() {
        bail!(
            "qdbus fallo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Hay una sesion KWin viva a la que pedirle la recarga.
pub fn available() -> bool {
    let Some(tool) = find_tool(QDBUS_NAMES, QDBUS_PATHS) else {
        return false;
    };
    Command::new(tool)
        .args(["org.kde.KWin", "/KWin", "supportInformation"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

pub fn reconfigure() -> Result<()> {
    qdbus(&["org.kde.KWin", "/KWin", "reconfigure"]).map(|_| ())
}

/// Nombre de la salida activa de KWin, si hay una sesion viva.
pub fn active_output_name() -> Option<String> {
    let raw = qdbus(&["org.kde.KWin", "/KWin", "activeOutputName"]).ok()?;
    let name = raw.trim().trim_matches('"').trim().to_string();
    (!name.is_empty()).then_some(name)
}

fn ensure_order() -> Result<()> {
    let current = kread("General", "Order").unwrap_or_default();
    if current
        .split(',')
        .any(|item| item.trim() == RULE_ID)
    {
        return Ok(());
    }
    let value = if current.trim().is_empty() {
        RULE_ID.to_string()
    } else {
        format!("{current},{RULE_ID}")
    };
    kwrite("General", "Order", &value)
}

/// KWin lee el interruptor de una regla con la clave `Enabled` (mayuscula).
/// Versiones anteriores de ETOL escribian `enabled`, que KWin ignora y deja la
/// regla activa por defecto; se borra esa clave heredada al tocar la regla.
pub const ENABLED_KEY: &str = "Enabled";
pub const LEGACY_ENABLED_KEY: &str = "enabled";

/// Borra la clave `enabled` heredada si existe.
pub fn remove_legacy_enabled(group: &str) {
    if kread(group, LEGACY_ENABLED_KEY).is_some() {
        let _ = delete_value("kwinrulesrc", group, LEGACY_ENABLED_KEY);
    }
}

/// Crea la regla si falta y asegura sus valores. No toca `Enabled`.
pub fn ensure_rule() -> Result<()> {
    if !available() {
        return Ok(());
    }
    kwrite(RULE_ID, "Description", DESCRIPTION)?;
    kwrite(RULE_ID, "layer", "9")?;
    kwrite(RULE_ID, "layerrule", "2")?;
    kwrite(RULE_ID, "title", TITLE_REGEX)?;
    kwrite(RULE_ID, "titlematch", "3")?;
    kwrite(RULE_ID, "wmclass", WINDOW_CLASS_REGEX)?;
    kwrite(RULE_ID, "wmclassmatch", "3")?;
    kwrite(RULE_ID, "wmclasscomplete", "false")?;
    if kread(RULE_ID, ENABLED_KEY).is_none() {
        kwrite(RULE_ID, ENABLED_KEY, "false")?;
    }
    remove_legacy_enabled(RULE_ID);
    ensure_order()
}

/// Activa o desactiva la regla y recarga KWin.
pub fn set_enabled(enabled: bool) -> Result<()> {
    if !available() {
        bail!("no hay una sesion KWin disponible");
    }
    ensure_rule()?;
    kwrite(RULE_ID, ENABLED_KEY, if enabled { "true" } else { "false" })?;
    reconfigure()
}

/// Desactiva la regla solo si existe y esta activa (para salir limpio).
pub fn disable_if_exists() {
    if !available() {
        return;
    }
    if status() != Status::Enabled {
        return;
    }
    if let Err(error) = set_enabled(false) {
        eprintln!("kwin: no se pudo desactivar la regla: {error:#}");
    }
}

pub fn status() -> Status {
    if !available() {
        return Status::Unavailable;
    }
    // Una regla sin clave `Enabled` esta activa por defecto en KWin.
    let exists = kread(RULE_ID, "Description").is_some() || kread(RULE_ID, "layer").is_some();
    if !exists {
        return Status::Missing;
    }
    match kread(RULE_ID, ENABLED_KEY).as_deref() {
        Some("false") => Status::Disabled,
        _ => Status::Enabled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_tool_prefers_an_absolute_path() {
        let dir = std::env::temp_dir().join(format!("etol-kwin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("kwriteconfig6");
        std::fs::write(&tool, b"#!/bin/sh\n").unwrap();
        let path = tool.to_string_lossy().to_string();
        let found = find_tool(&["no-existe-xyz"], &[&path]);
        assert_eq!(found.as_deref(), Some(path.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Prueba manual en una sesion KWin real. No activa la regla; solo
    /// reescribe sus valores como hace ETOL al usarla.
    #[test]
    #[ignore]
    fn writes_the_window_rule() {
        if !available() {
            eprintln!("sin KWin; se omite");
            return;
        }
        ensure_rule().unwrap();
        assert_eq!(
            kread(RULE_ID, "wmclass").as_deref(),
            Some(WINDOW_CLASS_REGEX)
        );
        assert_eq!(kread(RULE_ID, "wmclassmatch").as_deref(), Some("3"));
        assert_eq!(kread(RULE_ID, "wmclasscomplete").as_deref(), Some("false"));
    }
}
