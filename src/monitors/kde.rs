use super::Output;
use crate::tr;
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::Duration;

/// KScreen/KWin son sensibles a peticiones concurrentes. Serializamos todas
/// las llamadas a kscreen-doctor para que lectura y aplicacion no se solapen.
static KSCREEN_LOCK: Mutex<()> = Mutex::new(());

fn kscreen_lock() -> MutexGuard<'static, ()> {
    KSCREEN_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn kscreen_bin() -> String {
    crate::util::which("kscreen-doctor")
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "kscreen-doctor".to_string())
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn output_uuids() -> HashMap<String, String> {
    let Ok(result) = Command::new(kscreen_bin()).arg("-o").output() else {
        return HashMap::new();
    };
    let text = strip_ansi(&String::from_utf8_lossy(&result.stdout));
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("Output:") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let candidate = parts[3].trim_matches(|c| c == '(' || c == ')');
        if candidate.len() >= 8 && candidate.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            map.insert(parts[2].to_string(), candidate.to_string());
        }
    }
    map
}

pub fn read_outputs() -> Result<Vec<Output>, String> {
    let _guard = kscreen_lock();
    let result = Command::new(kscreen_bin()).arg("-j").output();
    let output = match result {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(tr!(
                "No se encontro kscreen-doctor (KDE Plasma/kscreen).",
                "No s'ha trobat kscreen-doctor (KDE Plasma/kscreen).",
                "Could not find kscreen-doctor (KDE Plasma/kscreen)."
            )
            .to_string())
        }
        Err(err) => {
            return Err(tr!(
                "No se pudieron leer las pantallas: {}",
                "No s'han pogut llegir les pantalles: {}",
                "Could not read the screens: {}",
                err
            ))
        }
    };
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(tr!(
            "No se pudieron leer las pantallas: {}",
            "No s'han pogut llegir les pantalles: {}",
            "Could not read the screens: {}",
            detail.trim()
        ));
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        tr!(
            "Respuesta invalida de kscreen-doctor: {}",
            "Resposta invàlida de kscreen-doctor: {}",
            "Invalid kscreen-doctor response: {}",
            e
        )
    })?;
    let uuids = output_uuids();

    let mut result = Vec::new();
    let Some(items) = json.get("outputs").and_then(|v| v.as_array()) else {
        return Ok(result);
    };
    for item in items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if name.is_empty() || name.starts_with("Writeback") {
            continue;
        }
        let connected = item
            .get("connected")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let enabled = item
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let priority = item.get("priority").and_then(|v| v.as_i64()).unwrap_or(99);
        let x = item
            .get("pos")
            .and_then(|v| v.get("x"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let y = item
            .get("pos")
            .and_then(|v| v.get("y"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let native_w = item
            .get("size")
            .and_then(|v| v.get("width"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let native_h = item
            .get("size")
            .and_then(|v| v.get("height"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let scale = item
            .get("scale")
            .and_then(|v| v.as_f64())
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0);
        let width = (native_w / scale).round().max(0.0) as i32;
        let height = (native_h / scale).round().max(0.0) as i32;

        let uuid = uuids
            .get(&name)
            .cloned()
            .or_else(|| {
                item.get("uuid")
                    .or_else(|| item.get("edidHash"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("name:{name}"));

        result.push(Output {
            uuid,
            name: name.clone(),
            selector: name,
            connected,
            enabled,
            priority,
            x,
            y,
            width,
            height,
            scale,
            primary: priority == 1,
        });
    }
    Ok(result)
}

/// Construye las operaciones minimas de kscreen-doctor para llegar al perfil.
/// Las pantallas ya encendidas y colocadas no se tocan.
fn plan_commands(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
) -> Vec<String> {
    let mut args = Vec::new();
    for output in connected {
        if !selected.contains(output.uuid.as_str()) && output.enabled {
            args.push(format!("output.{}.disable", output.name));
        }
    }
    for output in targets {
        let Some(&(x, y)) = positions.get(&output.name) else {
            continue;
        };
        if !output.enabled {
            args.push(format!("output.{}.position.{},{}", output.name, x, y));
            args.push(format!("output.{}.enable", output.name));
        } else if output.x != x || output.y != y {
            args.push(format!("output.{}.position.{},{}", output.name, x, y));
        }
    }
    args
}

/// Comprobacion ligera tras aplicar, sin volver a pedir UUIDs.
fn enabled_output_names() -> Option<HashSet<String>> {
    let _guard = kscreen_lock();
    let output = Command::new(kscreen_bin()).arg("-j").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let mut names = HashSet::new();
    for item in json.get("outputs")?.as_array()? {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or_default();
        if name.is_empty() || name.starts_with("Writeback") {
            continue;
        }
        let connected = item
            .get("connected")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let enabled = item
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if connected && enabled {
            names.insert(name.to_string());
        }
    }
    Some(names)
}

pub(super) fn apply_plan(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
) -> Result<(), String> {
    let args = plan_commands(connected, targets, positions, selected);

    // Si todo coincide ya no se llama a kscreen-doctor: reencender salidas ya
    // activas fuerza a KWin a renegociar modo/HDR y puede congelar la sesion.
    if args.is_empty() {
        return Ok(());
    }

    let result = {
        let _guard = kscreen_lock();
        Command::new(kscreen_bin()).args(&args).output()
    }
    .map_err(|e| {
        tr!(
            "No se pudo ejecutar kscreen-doctor: {}",
            "No s'ha pogut executar kscreen-doctor: {}",
            "Could not run kscreen-doctor: {}",
            e
        )
    })?;
    if !result.status.success() {
        return Err(format!(
            "kscreen-doctor: {}{}",
            String::from_utf8_lossy(&result.stdout).trim(),
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }

    let target_names: HashSet<String> = targets.iter().map(|o| o.name.clone()).collect();
    sleep(Duration::from_millis(350));
    let mut matched = false;
    for _ in 0..12 {
        match enabled_output_names() {
            Some(current) if current == target_names => {
                matched = true;
                break;
            }
            _ => sleep(Duration::from_millis(250)),
        }
    }
    if !matched {
        crate::logs::warn(
            "monitors",
            "las salidas no alcanzaron el estado pedido tras aplicar el perfil",
        );
    }
    Ok(())
}

/// Fuerza a KWin a reaplicar las salidas encendidas actuales. Las apagadas
/// siguen apagadas.
pub fn force_reconfigure(outputs: &[Output]) -> Result<(), String> {
    let enabled: Vec<&Output> = outputs
        .iter()
        .filter(|o| o.connected && o.enabled && !o.name.is_empty())
        .collect();
    if enabled.is_empty() {
        return Err(tr!(
            "No hay pantallas encendidas que reconfigurar.",
            "No hi ha pantalles enceses per reconfigurar.",
            "There are no enabled screens to reconfigure."
        )
        .to_string());
    }

    let mut args = Vec::new();
    for output in &enabled {
        args.push(format!(
            "output.{}.position.{},{}",
            output.name, output.x, output.y
        ));
        args.push(format!("output.{}.enable", output.name));
    }

    let result = {
        let _guard = kscreen_lock();
        Command::new(kscreen_bin()).args(&args).output()
    }
    .map_err(|e| {
        tr!(
            "No se pudo ejecutar kscreen-doctor: {}",
            "No s'ha pogut executar kscreen-doctor: {}",
            "Could not run kscreen-doctor: {}",
            e
        )
    })?;
    if !result.status.success() {
        return Err(format!(
            "kscreen-doctor: {}{}",
            String::from_utf8_lossy(&result.stdout).trim(),
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, uuid: &str, x: i32, y: i32, width: i32, height: i32) -> Output {
        Output {
            uuid: uuid.to_string(),
            name: name.to_string(),
            selector: name.to_string(),
            connected: true,
            enabled: true,
            priority: 99,
            x,
            y,
            width,
            height,
            scale: 1.0,
            primary: false,
        }
    }

    #[test]
    fn apply_commands_skip_screens_already_in_place() {
        let a = output("A", "a", 0, 0, 1920, 1080);
        let b = output("B", "b", 1920, 0, 1920, 1080);
        let selected: HashSet<&str> = ["a"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (0, 0));
        positions.insert("B".to_string(), (0, 0));

        let args = plan_commands(&[&a, &b], &[&a], &positions, &selected);
        assert_eq!(args, vec!["output.B.disable"]);
    }

    #[test]
    fn apply_commands_only_enable_disabled_screens() {
        let mut a = output("A", "a", 960, 0, 1920, 1080);
        let mut b = output("B", "b", 0, 0, 1920, 1080);
        a.enabled = true;
        b.enabled = false;
        let selected: HashSet<&str> = ["a", "b"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (0, 0));
        positions.insert("B".to_string(), (1920, 0));

        let args = plan_commands(&[&a, &b], &[&a, &b], &positions, &selected);
        assert_eq!(
            args,
            vec![
                "output.A.position.0,0",
                "output.B.position.1920,0",
                "output.B.enable"
            ]
        );
    }

    #[test]
    fn apply_commands_are_empty_when_nothing_changes() {
        let a = output("A", "a", 0, 0, 1920, 1080);
        let selected: HashSet<&str> = ["a"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (0, 0));

        assert!(plan_commands(&[&a], &[&a], &positions, &selected).is_empty());
    }
}
