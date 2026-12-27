use super::{hyprland_state_path, write_atomic, Output};
use crate::tr;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::Duration;

/// Las lecturas y aplicaciones por IPC de Hyprland no deben solaparse.
static HYPRLOCK: Mutex<()> = Mutex::new(());

fn hypr_lock() -> MutexGuard<'static, ()> {
    HYPRLOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn hyprctl_bin() -> String {
    crate::util::which("hyprctl")
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "hyprctl".to_string())
}

fn default_scale() -> f64 {
    1.0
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
    transform: Option<i64>,
    #[serde(default)]
    vrr: Option<i64>,
    #[serde(default)]
    bitdepth: Option<i64>,
    #[serde(default)]
    cm: Option<String>,
    #[serde(default)]
    sdr_brightness: Option<f64>,
    #[serde(default)]
    sdr_saturation: Option<f64>,
    #[serde(default)]
    sdr_min_luminance: Option<f64>,
    #[serde(default)]
    sdr_max_luminance: Option<i64>,
}

fn state_version() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HyprState {
    #[serde(default = "state_version")]
    version: u32,
    #[serde(default)]
    monitors: BTreeMap<String, MonitorConfig>,
}

impl Default for HyprState {
    fn default() -> Self {
        Self {
            version: state_version(),
            monitors: BTreeMap::new(),
        }
    }
}

fn load_state() -> HyprState {
    std::fs::read_to_string(hyprland_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<HyprState>(&text).ok())
        .unwrap_or_default()
}

fn save_state(state: &HyprState) {
    match serde_json::to_string_pretty(state) {
        Ok(text) => {
            if let Err(err) = write_atomic(&hyprland_state_path(), &text) {
                crate::logs::warn("monitors", format!("no se pudo guardar el estado de Hyprland: {err}"));
            }
        }
        Err(err) => crate::logs::warn(
            "monitors",
            format!("no se pudo serializar el estado de Hyprland: {err}"),
        ),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMonitor {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    make: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    serial: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    #[serde(default)]
    refresh_rate: f64,
    #[serde(default)]
    x: i64,
    #[serde(default)]
    y: i64,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    transform: i64,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    vrr: serde_json::Value,
    #[serde(default)]
    current_format: String,
    #[serde(default)]
    color_management_preset: String,
    #[serde(default)]
    sdr_brightness: Option<f64>,
    #[serde(default)]
    sdr_saturation: Option<f64>,
    #[serde(default)]
    sdr_min_luminance: Option<f64>,
    #[serde(default)]
    sdr_max_luminance: Option<f64>,
    #[serde(default)]
    available_modes: Vec<serde_json::Value>,
}

fn query_monitors() -> Result<Vec<RawMonitor>, String> {
    let result = {
        let _guard = hypr_lock();
        Command::new(hyprctl_bin())
            .args(["-j", "monitors", "all"])
            .output()
    };
    let output = match result {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(tr!(
                "No se encontro hyprctl (Hyprland).",
                "No s'ha trobat hyprctl (Hyprland).",
                "Could not find hyprctl (Hyprland)."
            )
            .to_string())
        }
        Err(err) => {
            return Err(tr!(
                "No se pudieron leer los monitores: {}",
                "No s'han pogut llegir els monitors: {}",
                "Could not read the monitors: {}",
                err
            ))
        }
    };
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(tr!(
            "No se pudieron leer los monitores: {}",
            "No s'han pogut llegir els monitors: {}",
            "Could not read the monitors: {}",
            detail.trim()
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| {
        tr!(
            "Respuesta invalida de hyprctl: {}",
            "Resposta invàlida de hyprctl: {}",
            "Invalid hyprctl response: {}",
            e
        )
    })
}

fn vrr_int(value: &serde_json::Value) -> i64 {
    if let Some(enabled) = value.as_bool() {
        if enabled { 1 } else { 0 }
    } else {
        value.as_i64().unwrap_or(0)
    }
}

fn current_bitdepth(format: &str) -> i64 {
    if format.contains("2101010") || format.contains("16161616") {
        10
    } else {
        8
    }
}

fn format_mode(monitor: &RawMonitor) -> Option<String> {
    if monitor.width <= 0 || monitor.height <= 0 {
        return None;
    }
    let target = format!("{}x{}", monitor.width, monitor.height);
    let mut best: Option<(f64, String)> = None;
    for raw in &monitor.available_modes {
        let Some(text) = raw.as_str() else {
            continue;
        };
        let text = text.trim().trim_end_matches("Hz");
        let Some((resolution, refresh)) = text.split_once('@') else {
            continue;
        };
        if resolution != target {
            continue;
        }
        let Ok(rate) = refresh.parse::<f64>() else {
            continue;
        };
        let diff = (rate - monitor.refresh_rate).abs();
        if best.as_ref().map(|(d, _)| diff < *d).unwrap_or(true) {
            best = Some((diff, text.to_string()));
        }
    }
    Some(best.map(|(_, mode)| mode).unwrap_or_else(|| {
        format!(
            "{}x{}@{:.2}",
            monitor.width, monitor.height, monitor.refresh_rate
        )
    }))
}

fn config_from_raw(monitor: &RawMonitor) -> MonitorConfig {
    MonitorConfig {
        name: monitor.name.clone(),
        mode: format_mode(monitor),
        scale: Some(if monitor.scale > 0.0 {
            monitor.scale
        } else {
            1.0
        }),
        transform: Some(monitor.transform),
        vrr: Some(vrr_int(&monitor.vrr)),
        bitdepth: Some(current_bitdepth(&monitor.current_format)),
        cm: Some(if monitor.color_management_preset.is_empty() {
            "srgb".to_string()
        } else {
            monitor.color_management_preset.clone()
        }),
        sdr_brightness: Some(monitor.sdr_brightness.unwrap_or(1.0)),
        sdr_saturation: Some(monitor.sdr_saturation.unwrap_or(1.0)),
        sdr_min_luminance: Some(monitor.sdr_min_luminance.unwrap_or(0.2)),
        sdr_max_luminance: Some(
            monitor
                .sdr_max_luminance
                .map(|value| value.round() as i64)
                .unwrap_or(80),
        ),
    }
}

fn fallback_config(output: &Output) -> MonitorConfig {
    MonitorConfig {
        name: output.name.clone(),
        mode: None,
        scale: Some(if output.scale > 0.0 {
            output.scale
        } else {
            1.0
        }),
        transform: Some(0),
        vrr: Some(0),
        bitdepth: Some(8),
        cm: Some("srgb".to_string()),
        sdr_brightness: Some(1.0),
        sdr_saturation: Some(1.0),
        sdr_min_luminance: Some(0.2),
        sdr_max_luminance: Some(80),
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
        // Mismo hash que libkscreen (MD5 del EDID) para que los perfiles
        // sirvan igual en KDE y en Hyprland.
        let digest = Md5::digest(&bytes);
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        return Some(hex);
    }
    None
}

fn stable_id(monitor: &RawMonitor) -> String {
    if let Some(id) = edid_id_for(&monitor.name) {
        return id;
    }
    if !monitor.make.trim().is_empty()
        || !monitor.model.trim().is_empty()
        || !monitor.serial.trim().is_empty()
    {
        return format!(
            "desc:{}|{}|{}",
            monitor.make.trim(),
            monitor.model.trim(),
            monitor.serial.trim()
        );
    }
    if !monitor.description.trim().is_empty() {
        return format!("desc:{}", monitor.description.trim());
    }
    format!("name:{}", monitor.name)
}

fn short_description(monitor: &RawMonitor) -> String {
    format!(
        "{} {} {}",
        monitor.make.trim(),
        monitor.model.trim(),
        monitor.serial.trim()
    )
    .trim()
    .to_string()
}

fn selector_for(index: usize, monitors: &[RawMonitor]) -> String {
    let monitor = &monitors[index];
    let desc = monitor.description.trim();
    let usable = !desc.is_empty()
        && !desc.chars().any(|c| c.is_control())
        && monitors.iter().enumerate().all(|(other_index, other)| {
            other_index == index
                || !(other.description.trim().starts_with(desc)
                    || short_description(other).starts_with(desc))
        });
    if usable {
        format!("desc:{desc}")
    } else {
        monitor.name.clone()
    }
}

pub fn read_outputs() -> Result<Vec<Output>, String> {
    let monitors = query_monitors()?;
    let mut state = load_state();
    let mut state_changed = false;
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut result = Vec::new();

    for (index, monitor) in monitors.iter().enumerate() {
        if monitor.name.is_empty() {
            continue;
        }
        let enabled = !monitor.disabled;
        let scale = if monitor.scale > 0.0 { monitor.scale } else { 1.0 };
        let rotated = matches!(monitor.transform, 1 | 3 | 5 | 7);
        let (native_w, native_h) = if rotated {
            (monitor.height, monitor.width)
        } else {
            (monitor.width, monitor.height)
        };
        let width = ((native_w.max(0) as f64) / scale).round().max(0.0) as i32;
        let height = ((native_h.max(0) as f64) / scale).round().max(0.0) as i32;

        let mut uuid = stable_id(monitor);
        if !seen_ids.insert(uuid.clone()) {
            uuid = format!("{uuid}@{}", monitor.name);
            seen_ids.insert(uuid.clone());
        }

        if enabled {
            let config = config_from_raw(monitor);
            if state.monitors.get(&uuid) != Some(&config) {
                state.monitors.insert(uuid.clone(), config);
                state_changed = true;
            }
        }

        result.push(Output {
            uuid,
            name: monitor.name.clone(),
            selector: selector_for(index, &monitors),
            connected: true,
            enabled,
            priority: if monitor.focused { 1 } else { 99 },
            x: monitor.x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            y: monitor.y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            width,
            height,
            scale,
            primary: monitor.focused,
        });
    }

    if state_changed {
        save_state(&state);
    }
    Ok(result)
}

fn fmt_num(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        let text = format!("{value:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn lua_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{{{:x}}}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

struct Rule {
    name: String,
    position: Option<(i32, i32)>,
    config: MonitorConfig,
    disable: bool,
}

fn lua_rule(rule: &Rule) -> String {
    if rule.disable {
        return format!(
            "hl.monitor({{ output = {}, disabled = true }})",
            lua_string(&rule.name)
        );
    }
    let mut fields = vec![
        format!("output = {}", lua_string(&rule.name)),
        "disabled = false".to_string(),
    ];
    if let Some(mode) = &rule.config.mode {
        fields.push(format!("mode = {}", lua_string(mode)));
    }
    if let Some((x, y)) = rule.position {
        fields.push(format!("position = {}", lua_string(&format!("{x}x{y}"))));
    }
    if let Some(scale) = rule.config.scale {
        fields.push(format!("scale = {}", fmt_num(scale)));
    }
    if let Some(transform) = rule.config.transform {
        fields.push(format!("transform = {transform}"));
    }
    if let Some(vrr) = rule.config.vrr {
        fields.push(format!("vrr = {vrr}"));
    }
    if let Some(bitdepth) = rule.config.bitdepth {
        fields.push(format!("bitdepth = {bitdepth}"));
    }
    if let Some(cm) = &rule.config.cm {
        if !cm.is_empty() {
            fields.push(format!("cm = {}", lua_string(cm)));
        }
    }
    if let Some(value) = rule.config.sdr_brightness {
        fields.push(format!("sdrbrightness = {}", fmt_num(value)));
    }
    if let Some(value) = rule.config.sdr_saturation {
        fields.push(format!("sdrsaturation = {}", fmt_num(value)));
    }
    if let Some(value) = rule.config.sdr_min_luminance {
        fields.push(format!("sdr_min_luminance = {}", fmt_num(value)));
    }
    if let Some(value) = rule.config.sdr_max_luminance {
        fields.push(format!("sdr_max_luminance = {value}"));
    }
    format!("hl.monitor({{ {} }})", fields.join(", "))
}

fn legacy_rule(rule: &Rule) -> String {
    if rule.disable {
        return format!("{},disable", rule.name);
    }
    let mode = rule
        .config
        .mode
        .clone()
        .unwrap_or_else(|| "preferred".to_string());
    let position = rule
        .position
        .map(|(x, y)| format!("{x}x{y}"))
        .unwrap_or_else(|| "auto".to_string());
    let scale = rule.config.scale.unwrap_or(1.0);
    let mut text = format!("{},{mode},{position},{}", rule.name, fmt_num(scale));
    if let Some(transform) = rule.config.transform {
        if transform != 0 {
            text.push_str(&format!(",transform,{transform}"));
        }
    }
    if let Some(vrr) = rule.config.vrr {
        text.push_str(&format!(",vrr,{vrr}"));
    }
    if let Some(bitdepth) = rule.config.bitdepth {
        text.push_str(&format!(",bitdepth,{bitdepth}"));
    }
    if let Some(cm) = &rule.config.cm {
        if !cm.is_empty() {
            text.push_str(&format!(",cm,{cm}"));
        }
    }
    text
}

fn run_hyprctl(args: &[&str]) -> Result<(), String> {
    let result = {
        let _guard = hypr_lock();
        Command::new(hyprctl_bin()).args(args).output()
    };
    let output = match result {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(tr!(
                "No se encontro hyprctl (Hyprland).",
                "No s'ha trobat hyprctl (Hyprland).",
                "Could not find hyprctl (Hyprland)."
            )
            .to_string())
        }
        Err(err) => return Err(format!("hyprctl: {err}")),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        return Err(format!("hyprctl: {stdout}{stderr}"));
    }
    if !stdout.is_empty() && stdout != "ok" {
        return Err(format!("hyprctl {}: {stdout}", args[0]));
    }
    Ok(())
}

fn hyprland_uses_lua() -> bool {
    if let Ok(output) = Command::new(hyprctl_bin())
        .args(["eval", "return 0"])
        .output()
    {
        if output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "ok" {
            return true;
        }
    }
    if let Ok(output) = Command::new(hyprctl_bin()).arg("version").output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(version) = parse_hyprland_version(&text) {
                return version >= (0, 57, 0);
            }
        }
    }
    if let Some(dir) = crate::hyprland::config_dir() {
        return dir.join("hyprland.lua").is_file() || !dir.join("hyprland.conf").is_file();
    }
    false
}

fn parse_hyprland_version(text: &str) -> Option<(u32, u32, u32)> {
    let first_line = text.lines().next()?;
    let version = first_line.split_whitespace().find(|part| {
        part.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && part.chars().any(|c| c == '.')
    })?;
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts
        .next()
        .and_then(|p| p.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

fn apply_rules(rules: &[Rule]) -> Result<(), String> {
    if hyprland_uses_lua() {
        let statements: Vec<String> = rules.iter().map(lua_rule).collect();
        let code = format!("(function()\n{}\nend)()", statements.join("\n"));
        run_hyprctl(&["eval", &code])
    } else {
        for rule in rules {
            let text = legacy_rule(rule);
            run_hyprctl(&["keyword", "monitor", &text])?;
        }
        Ok(())
    }
}

fn selector_of(output: &Output) -> String {
    if output.selector.is_empty() {
        output.name.clone()
    } else {
        output.selector.clone()
    }
}

fn rule_config(state: &HyprState, output: &Output) -> MonitorConfig {
    state
        .monitors
        .get(&output.uuid)
        .cloned()
        .unwrap_or_else(|| fallback_config(output))
}

fn needs_change(
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
    connected: &[&Output],
) -> bool {
    if connected
        .iter()
        .any(|output| output.enabled && !selected.contains(output.uuid.as_str()))
    {
        return true;
    }
    targets.iter().any(|output| match positions.get(&output.name) {
        Some(&(x, y)) => !output.enabled || output.x != x || output.y != y,
        None => false,
    })
}

pub(super) fn apply_plan(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
) -> Result<(), String> {
    if !needs_change(targets, positions, selected, connected) {
        return Ok(());
    }

    let state = load_state();
    let mut rules: Vec<Rule> = Vec::new();

    for output in connected {
        if !selected.contains(output.uuid.as_str()) && output.enabled {
            rules.push(Rule {
                name: selector_of(output),
                position: None,
                config: MonitorConfig::default(),
                disable: true,
            });
        }
    }
    // Reglas explicitas para todas las pantallas elegidas (no solo las que
    // cambian): evita que Hyprland las mueva con la regla comodin.
    for output in targets {
        let Some(&(x, y)) = positions.get(&output.name) else {
            continue;
        };
        rules.push(Rule {
            name: selector_of(output),
            position: Some((x, y)),
            config: rule_config(&state, output),
            disable: false,
        });
    }

    if rules.is_empty() {
        return Ok(());
    }

    apply_rules(&rules)?;

    let target_names: HashSet<String> = targets.iter().map(|o| o.name.clone()).collect();
    let expected_positions: HashMap<String, (i32, i32)> = targets
        .iter()
        .filter_map(|o| positions.get(&o.name).map(|pos| (o.name.clone(), *pos)))
        .collect();

    sleep(Duration::from_millis(350));
    let mut matched = false;
    for _ in 0..12 {
        if let Ok(monitors) = query_monitors() {
            let active: Vec<&RawMonitor> = monitors
                .iter()
                .filter(|monitor| !monitor.disabled && !monitor.name.is_empty())
                .collect();
            let names_match = active.len() == target_names.len()
                && active.iter().all(|monitor| target_names.contains(&monitor.name));
            let positions_match = expected_positions.iter().all(|(name, (x, y))| {
                active
                    .iter()
                    .find(|monitor| &monitor.name == name)
                    .map(|monitor| monitor.x == *x as i64 && monitor.y == *y as i64)
                    .unwrap_or(false)
            });
            if names_match && positions_match {
                matched = true;
                break;
            }
        }
        sleep(Duration::from_millis(250));
    }
    if !matched {
        crate::logs::warn(
            "monitors",
            "las salidas de Hyprland no alcanzaron el estado pedido tras aplicar el perfil",
        );
    }
    Ok(())
}

fn force_renderer_reload() -> Result<(), String> {
    if hyprland_uses_lua() {
        run_hyprctl(&["eval", "hl.dispatch(hl.dsp.force_renderer_reload())"])
    } else {
        run_hyprctl(&["dispatch", "forcerendererreload"])
    }
}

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

    let state = load_state();
    let rules: Vec<Rule> = enabled
        .iter()
        .map(|output| Rule {
            name: selector_of(output),
            position: Some((output.x, output.y)),
            config: rule_config(&state, output),
            disable: false,
        })
        .collect();
    apply_rules(&rules)?;
    force_renderer_reload()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_monitor_json() {
        let raw = r#"[{
            "name": "LVDS-1",
            "description": "LG Display 0x02DC",
            "make": "LG Display",
            "model": "0x02DC",
            "serial": "",
            "width": 1366,
            "height": 768,
            "refreshRate": 59.996,
            "x": 0,
            "y": 0,
            "scale": 1,
            "transform": 0,
            "disabled": false,
            "focused": true,
            "vrr": false,
            "currentFormat": "XRGB8888",
            "colorManagementPreset": "srgb",
            "sdrBrightness": 1,
            "sdrSaturation": 1,
            "sdrMinLuminance": 0.2,
            "sdrMaxLuminance": 80,
            "availableModes": ["1366x768@60.00Hz"]
        }]"#;
        let monitors: Vec<RawMonitor> = serde_json::from_str(raw).unwrap();
        let config = config_from_raw(&monitors[0]);
        assert_eq!(config.mode.as_deref(), Some("1366x768@60.00"));
        assert_eq!(config.bitdepth, Some(8));
        assert_eq!(config.vrr, Some(0));
    }

    #[test]
    fn builds_lua_and_legacy_rules() {
        let mut config = MonitorConfig::default();
        config.mode = Some("1920x1080@60.00".to_string());
        config.scale = Some(1.0);
        config.transform = Some(0);
        config.vrr = Some(0);
        config.bitdepth = Some(8);
        config.cm = Some("srgb".to_string());
        let rule = Rule {
            name: "DP-1".to_string(),
            position: Some((1920, 0)),
            config,
            disable: false,
        };
        let lua = lua_rule(&rule);
        assert!(lua.contains("output = \"DP-1\""));
        assert!(lua.contains("disabled = false"));
        assert!(lua.contains("position = \"1920x0\""));
        assert!(lua.contains("scale = 1"));
        assert!(lua.contains("transform = 0"));

        let legacy = legacy_rule(&rule);
        assert_eq!(legacy, "DP-1,1920x1080@60.00,1920x0,1,vrr,0,bitdepth,8,cm,srgb");

        let disable = Rule {
            name: "DP-2".to_string(),
            position: None,
            config: MonitorConfig::default(),
            disable: true,
        };
        assert_eq!(
            lua_rule(&disable),
            "hl.monitor({ output = \"DP-2\", disabled = true })"
        );
        assert_eq!(legacy_rule(&disable), "DP-2,disable");
    }

    #[test]
    fn formats_decimal_scale_without_trailing_noise() {
        assert_eq!(fmt_num(1.0), "1");
        assert_eq!(fmt_num(1.25), "1.25");
        assert_eq!(fmt_num(1.5), "1.5");
    }

    #[test]
    fn selector_prefers_unique_description() {
        let mut a = RawMonitor {
            name: "DP-1".to_string(),
            description: "Dell Inc. DELL U2720Q ABC".to_string(),
            make: "Dell Inc.".to_string(),
            model: "DELL U2720Q".to_string(),
            serial: "ABC".to_string(),
            ..RawMonitor::default()
        };
        let mut b = RawMonitor {
            name: "HDMI-A-1".to_string(),
            description: "LG Display LP156WF6".to_string(),
            make: "LG Display".to_string(),
            model: "LP156WF6".to_string(),
            ..RawMonitor::default()
        };
        let list = [a.clone(), b.clone()];
        assert_eq!(selector_for(0, &list), "desc:Dell Inc. DELL U2720Q ABC");
        assert_eq!(selector_for(1, &list), "desc:LG Display LP156WF6");

        b.description = a.description.clone();
        let list = [a.clone(), b];
        assert_eq!(selector_for(0, &list), "DP-1");

        a.description.clear();
        let list = [a];
        assert_eq!(selector_for(0, &list), "DP-1");
    }
}
