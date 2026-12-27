use super::{niri_state_path, write_atomic, Output};
use crate::tr;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::Duration;

/// Serialize niri IPC reads and applies so they never overlap.
static NIRI_LOCK: Mutex<()> = Mutex::new(());

fn niri_lock() -> MutexGuard<'static, ()> {
    NIRI_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct MonitorConfig {
    #[serde(default)]
    name: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    scale: Option<f64>,
    #[serde(default)]
    transform: Option<String>,
    #[serde(default)]
    vrr: Option<bool>,
}

fn state_version() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct NiriState {
    #[serde(default = "state_version")]
    version: u32,
    #[serde(default)]
    monitors: BTreeMap<String, MonitorConfig>,
}

impl Default for NiriState {
    fn default() -> Self {
        Self {
            version: state_version(),
            monitors: BTreeMap::new(),
        }
    }
}

fn load_state() -> NiriState {
    std::fs::read_to_string(niri_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<NiriState>(&text).ok())
        .unwrap_or_default()
}

fn save_state(state: &NiriState) {
    match serde_json::to_string_pretty(state) {
        Ok(text) => {
            if let Err(err) = write_atomic(&niri_state_path(), &text) {
                crate::logs::warn(
                    "monitors",
                    format!("no se pudo guardar el estado de niri: {err}"),
                );
            }
        }
        Err(err) => crate::logs::warn(
            "monitors",
            format!("no se pudo serializar el estado de niri: {err}"),
        ),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawOutput {
    #[serde(default)]
    name: String,
    #[serde(default)]
    make: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    serial: Option<String>,
    #[serde(default)]
    modes: Vec<RawMode>,
    #[serde(default)]
    current_mode: Option<usize>,
    #[serde(default)]
    vrr_supported: bool,
    #[serde(default)]
    vrr_enabled: bool,
    #[serde(default)]
    logical: Option<RawLogical>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct RawMode {
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default)]
    refresh_rate: i64,
    #[serde(default)]
    is_preferred: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawLogical {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    transform: String,
}

fn default_scale() -> f64 {
    1.0
}

fn run_niri(args: &[&str]) -> Result<String, String> {
    let result = {
        let _guard = niri_lock();
        Command::new("niri").args(args).output()
    };
    let output = match result {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(tr!(
                "No se encuentra niri. Instala niri (paquete niri).",
                "No es troba niri. Instal·la niri (paquet niri).",
                "Could not find niri. Install niri (niri package)."
            )
            .to_string())
        }
        Err(err) => return Err(format!("niri: {err}")),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!("niri msg: {detail}"));
    }
    Ok(stdout)
}

fn query_outputs() -> Result<BTreeMap<String, RawOutput>, String> {
    let stdout = run_niri(&["msg", "--json", "outputs"])?;
    serde_json::from_str(&stdout).map_err(|e| {
        tr!(
            "No se pudo leer la configuración de pantallas: {}",
            "No s'ha pogut llegir la configuració de pantalles: {}",
            "Could not read the display configuration: {}",
            e
        )
    })
}

fn query_focused_output() -> Option<String> {
    let stdout = run_niri(&["msg", "--json", "focused-output"]).ok()?;
    let value: serde_json::Value = serde_json::from_str(&stdout).ok()?;
    value
        .get("name")
        .and_then(|name| name.as_str())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

fn mode_string(mode: &RawMode) -> String {
    format!(
        "{}x{}@{:.3}",
        mode.width,
        mode.height,
        mode.refresh_rate as f64 / 1000.0
    )
}

fn transform_from_ipc(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => "normal",
        "90" => "90",
        "180" => "180",
        "270" => "270",
        "flipped" => "flipped",
        "flipped90" | "flipped-90" => "flipped-90",
        "flipped180" | "flipped-180" => "flipped-180",
        "flipped270" | "flipped-270" => "flipped-270",
        _ => "normal",
    }
    .to_string()
}

fn normalize_transform(value: &str) -> String {
    transform_from_ipc(value)
}

fn is_rotated_transform(transform: &str) -> bool {
    matches!(transform, "90" | "270" | "flipped-90" | "flipped-270")
}

fn fmt_num(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        let text = format!("{value:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn edid_id_for(name: &str) -> Option<String> {
    let drm = std::path::Path::new("/sys/class/drm");
    let suffix = format!("-{name}");
    for entry in std::fs::read_dir(drm).ok()?.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !(file_name.starts_with("card") && file_name.ends_with(&suffix)) {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path().join("edid")) else {
            continue;
        };
        if bytes.len() < 128
            || !bytes.starts_with(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00])
        {
            continue;
        }
        // Same digest as KDE/libkscreen, Hyprland and GNOME so profiles keep
        // matching the same physical monitor across compositors and ports.
        let digest = Md5::digest(&bytes);
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        return Some(hex);
    }
    None
}

fn stable_id(output: &RawOutput) -> String {
    if let Some(id) = edid_id_for(output.name.trim()) {
        return id;
    }
    let make = output.make.trim();
    let model = output.model.trim();
    let serial = output.serial.as_deref().unwrap_or("").trim();
    if !make.is_empty() || !model.is_empty() || !serial.is_empty() {
        return format!("desc:{make}|{model}|{serial}");
    }
    format!("name:{}", output.name.trim())
}

fn choose_mode_index(output: &RawOutput, saved: Option<&str>) -> Option<usize> {
    if let Some(saved) = saved {
        if let Some(index) = output
            .modes
            .iter()
            .position(|mode| mode_string(mode) == saved)
        {
            return Some(index);
        }
    }
    if let Some(index) = output
        .current_mode
        .filter(|index| *index < output.modes.len())
    {
        return Some(index);
    }
    output
        .modes
        .iter()
        .position(|mode| mode.is_preferred)
        .or_else(|| (!output.modes.is_empty()).then_some(0))
}

pub fn read_outputs() -> Result<Vec<Output>, String> {
    let outputs = query_outputs()?;
    let focused = query_focused_output();
    let mut state = load_state();
    let mut state_changed = false;
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut result = Vec::new();

    for output in outputs.values() {
        if output.name.is_empty() {
            continue;
        }
        let enabled = output.logical.is_some() && output.current_mode.is_some();
        let mut uuid = stable_id(output);
        if !seen_ids.insert(uuid.clone()) {
            uuid = format!("{uuid}@{}", output.name);
            seen_ids.insert(uuid.clone());
        }

        if enabled {
            if let (Some(index), Some(logical)) = (output.current_mode, output.logical.as_ref()) {
                let config = MonitorConfig {
                    name: output.name.clone(),
                    mode: output.modes.get(index).map(mode_string),
                    scale: Some(if logical.scale > 0.0 {
                        logical.scale
                    } else {
                        1.0
                    }),
                    transform: Some(transform_from_ipc(&logical.transform)),
                    vrr: Some(output.vrr_enabled),
                };
                if state.monitors.get(&uuid) != Some(&config) {
                    state.monitors.insert(uuid.clone(), config);
                    state_changed = true;
                }
            }
        }

        let (x, y, width, height, scale) = if enabled {
            let logical = output.logical.as_ref().expect("enabled output has logical");
            (
                logical.x,
                logical.y,
                logical.width.max(1),
                logical.height.max(1),
                if logical.scale > 0.0 {
                    logical.scale
                } else {
                    1.0
                },
            )
        } else {
            let saved = state.monitors.get(&uuid);
            let mode_index = choose_mode_index(output, saved.and_then(|c| c.mode.as_deref()));
            let (native_w, native_h) = mode_index
                .and_then(|index| output.modes.get(index))
                .map(|mode| (mode.width, mode.height))
                .unwrap_or((0, 0));
            let scale = saved
                .and_then(|config| config.scale)
                .filter(|scale| scale.is_finite() && *scale > 0.0 && *scale <= 10.0)
                .unwrap_or(1.0);
            let transform = saved
                .and_then(|config| config.transform.as_deref())
                .map(normalize_transform)
                .unwrap_or_else(|| "normal".to_string());
            let (w, h) = if is_rotated_transform(&transform) {
                (native_h, native_w)
            } else {
                (native_w, native_h)
            };
            (
                0,
                0,
                ((w.max(0) as f64) / scale).round().max(1.0) as i32,
                ((h.max(0) as f64) / scale).round().max(1.0) as i32,
                scale,
            )
        };

        let is_focused = focused.as_deref() == Some(output.name.as_str());
        result.push(Output {
            uuid,
            name: output.name.clone(),
            selector: output.name.clone(),
            connected: true,
            enabled,
            priority: if is_focused { 1 } else { 99 },
            x,
            y,
            width,
            height,
            scale,
            primary: is_focused,
        });
    }

    if state_changed {
        save_state(&state);
    }
    Ok(result)
}

#[derive(Clone, Debug, Default, PartialEq)]
struct EnableConfig {
    mode: Option<String>,
    scale: Option<f64>,
    transform: Option<String>,
    vrr: Option<bool>,
}

fn enable_config_for_disabled(output: &RawOutput, saved: Option<&MonitorConfig>) -> EnableConfig {
    let mode = saved
        .and_then(|config| config.mode.as_deref())
        .filter(|saved_mode| {
            output
                .modes
                .iter()
                .any(|mode| mode_string(mode) == *saved_mode)
        })
        .map(str::to_string)
        .or_else(|| {
            output
                .modes
                .iter()
                .find(|mode| mode.is_preferred)
                .map(mode_string)
        })
        .or_else(|| output.modes.first().map(mode_string));
    let scale = saved
        .and_then(|config| config.scale)
        .filter(|scale| scale.is_finite() && *scale > 0.0 && *scale <= 10.0);
    let transform = saved
        .and_then(|config| config.transform.as_deref())
        .map(normalize_transform);
    let vrr = if output.vrr_supported {
        saved.and_then(|config| config.vrr)
    } else {
        None
    };
    EnableConfig {
        mode,
        scale,
        transform,
        vrr,
    }
}

fn config_from_raw(output: &RawOutput) -> EnableConfig {
    let logical = output.logical.as_ref();
    let mode = output
        .current_mode
        .and_then(|index| output.modes.get(index))
        .map(mode_string)
        .or_else(|| {
            output
                .modes
                .iter()
                .find(|mode| mode.is_preferred)
                .map(mode_string)
        });
    let scale = logical
        .map(|logical| logical.scale)
        .filter(|scale| scale.is_finite() && *scale > 0.0 && *scale <= 10.0);
    let transform = logical.map(|logical| transform_from_ipc(&logical.transform));
    let vrr = output.vrr_supported.then_some(output.vrr_enabled);
    EnableConfig {
        mode,
        scale,
        transform,
        vrr,
    }
}

fn config_commands(name: &str, config: &EnableConfig) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    if let Some(mode) = &config.mode {
        commands.push(vec![name.to_string(), "mode".to_string(), mode.clone()]);
    }
    if let Some(scale) = config.scale {
        commands.push(vec![
            name.to_string(),
            "scale".to_string(),
            fmt_num(scale),
        ]);
    }
    if let Some(transform) = &config.transform {
        commands.push(vec![
            name.to_string(),
            "transform".to_string(),
            transform.clone(),
        ]);
    }
    if let Some(vrr) = config.vrr {
        commands.push(vec![
            name.to_string(),
            "vrr".to_string(),
            if vrr { "on" } else { "off" }.to_string(),
        ]);
    }
    commands
}

fn position_command(name: &str, (x, y): (i32, i32)) -> Vec<String> {
    vec![
        name.to_string(),
        "position".to_string(),
        "set".to_string(),
        x.to_string(),
        y.to_string(),
    ]
}

fn enable_commands(name: &str, config: &EnableConfig, position: (i32, i32)) -> Vec<Vec<String>> {
    let mut commands = vec![vec![name.to_string(), "on".to_string()]];
    commands.extend(config_commands(name, config));
    commands.push(position_command(name, position));
    commands
}

fn plan_commands(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
    raw_outputs: &BTreeMap<String, RawOutput>,
    state: &NiriState,
) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    for output in connected {
        if !selected.contains(output.uuid.as_str()) && output.enabled {
            commands.push(vec![output.name.clone(), "off".to_string()]);
        }
    }
    for output in targets {
        let Some(&(x, y)) = positions.get(&output.name) else {
            continue;
        };
        if !output.enabled {
            let raw = raw_outputs.get(&output.name);
            let saved = state.monitors.get(&output.uuid);
            let config = raw
                .map(|raw| enable_config_for_disabled(raw, saved))
                .unwrap_or_default();
            commands.extend(enable_commands(&output.name, &config, (x, y)));
        } else if output.x != x || output.y != y {
            commands.push(position_command(&output.name, (x, y)));
        }
    }
    commands
}

fn run_output_command(args: &[String]) -> Result<(), String> {
    crate::logs::info("monitors", format!("niri msg output {}", args.join(" ")));
    let mut full = vec!["msg", "output"];
    full.extend(args.iter().map(String::as_str));
    run_niri(&full).map(|_| ())
}

fn expected_state_matches(
    raw: &BTreeMap<String, RawOutput>,
    expected: &HashMap<String, (i32, i32)>,
) -> bool {
    let active = raw
        .values()
        .filter(|output| output.logical.is_some() && output.current_mode.is_some())
        .count();
    if active != expected.len() {
        return false;
    }
    expected.iter().all(|(name, (x, y))| {
        raw.get(name)
            .and_then(|output| output.logical.as_ref())
            .map(|logical| logical.x == *x && logical.y == *y)
            .unwrap_or(false)
    })
}

pub(super) fn apply_plan(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
) -> Result<(), String> {
    let raw_outputs = query_outputs()?;
    let state = load_state();
    let commands = plan_commands(
        connected,
        targets,
        positions,
        selected,
        &raw_outputs,
        &state,
    );
    if commands.is_empty() {
        crate::logs::info(
            "monitors",
            "niri: las pantallas ya coinciden; no hace falta reconfigurar",
        );
        return Ok(());
    }

    for command in &commands {
        run_output_command(command)?;
    }

    let expected: HashMap<String, (i32, i32)> = targets
        .iter()
        .filter_map(|output| positions.get(&output.name).map(|pos| (output.name.clone(), *pos)))
        .collect();
    sleep(Duration::from_millis(350));
    let mut matched = false;
    for _ in 0..12 {
        if let Ok(raw) = query_outputs() {
            if expected_state_matches(&raw, &expected) {
                matched = true;
                break;
            }
        }
        sleep(Duration::from_millis(250));
    }
    if !matched {
        crate::logs::warn(
            "monitors",
            "las salidas de niri no alcanzaron el estado pedido tras aplicar el perfil",
        );
    }
    Ok(())
}

pub fn force_reconfigure(outputs: &[Output]) -> Result<(), String> {
    let enabled: Vec<&Output> = outputs
        .iter()
        .filter(|output| output.connected && output.enabled && !output.name.is_empty())
        .collect();
    if enabled.is_empty() {
        return Err(tr!(
            "No hay pantallas encendidas que reconfigurar.",
            "No hi ha pantalles enceses per reconfigurar.",
            "There are no enabled screens to reconfigure."
        )
        .to_string());
    }

    let raw_outputs = query_outputs()?;
    let mut commands = Vec::new();
    for output in enabled {
        let Some(raw) = raw_outputs.get(&output.name) else {
            continue;
        };
        let config = config_from_raw(raw);
        commands.extend(config_commands(&output.name, &config));
        commands.push(position_command(&output.name, (output.x, output.y)));
    }
    if commands.is_empty() {
        return Ok(());
    }
    for command in &commands {
        run_output_command(command)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, uuid: &str, x: i32, y: i32, enabled: bool) -> Output {
        Output {
            uuid: uuid.to_string(),
            name: name.to_string(),
            selector: name.to_string(),
            connected: true,
            enabled,
            priority: 99,
            x,
            y,
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: false,
        }
    }

    fn raw_output(name: &str, mode: RawMode, enabled: bool) -> RawOutput {
        RawOutput {
            name: name.to_string(),
            modes: vec![mode],
            current_mode: enabled.then_some(0),
            vrr_supported: true,
            logical: enabled.then(|| RawLogical {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 1.0,
                transform: "Normal".to_string(),
            }),
            ..RawOutput::default()
        }
    }

    fn mode(width: i32, height: i32, refresh_rate: i64) -> RawMode {
        RawMode {
            width,
            height,
            refresh_rate,
            is_preferred: true,
        }
    }

    #[test]
    fn parses_niri_outputs_json_and_formats_modes() {
        let raw = r#"{
            "DP-1": {
                "name": "DP-1",
                "make": "Samsung Electric Company",
                "model": "LC32G5xT",
                "serial": "HNTTC02083",
                "modes": [
                    {"width": 2560, "height": 1440, "refresh_rate": 144000, "is_preferred": true},
                    {"width": 1920, "height": 1080, "refresh_rate": 59951, "is_preferred": false}
                ],
                "current_mode": 1,
                "is_custom_mode": false,
                "vrr_supported": true,
                "vrr_enabled": false,
                "logical": {"x": 10, "y": 20, "width": 1920, "height": 1080, "scale": 1.0, "transform": "90"}
            }
        }"#;
        let outputs: BTreeMap<String, RawOutput> = serde_json::from_str(raw).unwrap();
        let output = &outputs["DP-1"];
        assert_eq!(mode_string(&output.modes[0]), "2560x1440@144.000");
        assert_eq!(mode_string(&output.modes[1]), "1920x1080@59.951");
        assert_eq!(transform_from_ipc("90"), "90");
        assert_eq!(transform_from_ipc("Flipped270"), "flipped-270");
        assert_eq!(output.logical.as_ref().unwrap().x, 10);
    }

    #[test]
    fn plan_disables_unselected_and_reenables_with_saved_settings() {
        let a = output("A", "a", 0, 0, true);
        let b = output("B", "b", 1920, 0, true);
        let c = output("C", "c", 0, 0, false);
        let selected: HashSet<&str> = ["a", "c"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (0, 0));
        positions.insert("C".to_string(), (1920, 0));

        let raw = BTreeMap::from([
            ("A".to_string(), raw_output("A", mode(1920, 1080, 60000), true)),
            ("B".to_string(), raw_output("B", mode(1920, 1080, 60000), true)),
            ("C".to_string(), raw_output("C", mode(1920, 1080, 60000), false)),
        ]);
        let mut state = NiriState::default();
        state.monitors.insert(
            "c".to_string(),
            MonitorConfig {
                name: "C".to_string(),
                mode: Some("1920x1080@60.000".to_string()),
                scale: Some(1.0),
                transform: Some("90".to_string()),
                vrr: Some(false),
            },
        );

        let commands = plan_commands(&[&a, &b, &c], &[&a, &c], &positions, &selected, &raw, &state);
        assert_eq!(commands[0], vec!["B", "off"]);
        assert_eq!(commands[1], vec!["C", "on"]);
        assert_eq!(commands[2], vec!["C", "mode", "1920x1080@60.000"]);
        assert_eq!(commands[3], vec!["C", "scale", "1"]);
        assert_eq!(commands[4], vec!["C", "transform", "90"]);
        assert_eq!(commands[5], vec!["C", "vrr", "off"]);
        assert_eq!(commands[6], vec!["C", "position", "set", "1920", "0"]);
        assert_eq!(commands.len(), 7);
    }

    #[test]
    fn plan_is_empty_when_layout_already_matches() {
        let a = output("A", "a", 0, 0, true);
        let selected: HashSet<&str> = ["a"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (0, 0));
        let raw = BTreeMap::from([(
            "A".to_string(),
            raw_output("A", mode(1920, 1080, 60000), true),
        )]);
        let commands = plan_commands(
            &[&a],
            &[&a],
            &positions,
            &selected,
            &raw,
            &NiriState::default(),
        );
        assert!(commands.is_empty());
    }

    #[test]
    fn moves_enabled_output_only_when_position_changes() {
        let a = output("A", "a", 0, 0, true);
        let selected: HashSet<&str> = ["a"].into_iter().collect();
        let mut positions = HashMap::new();
        positions.insert("A".to_string(), (1920, 0));
        let raw = BTreeMap::from([(
            "A".to_string(),
            raw_output("A", mode(1920, 1080, 60000), true),
        )]);
        let commands = plan_commands(
            &[&a],
            &[&a],
            &positions,
            &selected,
            &raw,
            &NiriState::default(),
        );
        assert_eq!(
            commands,
            vec![vec!["A", "position", "set", "1920", "0"]]
        );
    }
}
