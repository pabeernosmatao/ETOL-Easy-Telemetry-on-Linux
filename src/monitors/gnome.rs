use super::{gnome_state_path, write_atomic, Output};
use crate::tr;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Type, Value};

const DESTINATION: &str = "org.gnome.Mutter.DisplayConfig";
const OBJECT_PATH: &str = "/org/gnome/Mutter/DisplayConfig";
const INTERFACE: &str = "org.gnome.Mutter.DisplayConfig";

/// ApplyMonitorsConfig methods from Mutter's DisplayConfig API.
const APPLY_METHOD_PERSISTENT: u32 = 2;

const LAYOUT_MODE_LOGICAL: u32 = 1;
const LAYOUT_MODE_PHYSICAL: u32 = 2;

/// Mutter must not receive overlapping display reads/applies. Serialize every
/// DisplayConfig call made by the app.
static GNOME_LOCK: Mutex<()> = Mutex::new(());

fn gnome_lock() -> MutexGuard<'static, ()> {
    GNOME_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Debug, Clone, Deserialize, Type)]
struct RawMonitorSpec {
    connector: String,
    vendor: String,
    product: String,
    serial: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
struct RawMode {
    id: String,
    width: i32,
    height: i32,
    #[allow(dead_code)]
    refresh_rate: f64,
    preferred_scale: f64,
    supported_scales: Vec<f64>,
    properties: HashMap<String, OwnedValue>,
}

#[derive(Debug, Clone, Deserialize, Type)]
struct RawMonitor {
    spec: RawMonitorSpec,
    modes: Vec<RawMode>,
    properties: HashMap<String, OwnedValue>,
}

#[derive(Debug, Clone, Deserialize, Type)]
struct RawLogicalMonitor {
    x: i32,
    y: i32,
    scale: f64,
    transform: u32,
    primary: bool,
    monitors: Vec<RawMonitorSpec>,
    #[allow(dead_code)]
    properties: HashMap<String, OwnedValue>,
}

#[derive(Debug, Clone, Deserialize, Type)]
struct CurrentState {
    serial: u32,
    monitors: Vec<RawMonitor>,
    logical_monitors: Vec<RawLogicalMonitor>,
    properties: HashMap<String, OwnedValue>,
}

#[derive(Clone, Debug, Serialize, Type)]
struct ApplyMonitor {
    connector: String,
    mode_id: String,
    properties: HashMap<String, Value<'static>>,
}

#[derive(Clone, Debug, Serialize, Type)]
struct ApplyLogicalMonitor {
    x: i32,
    y: i32,
    scale: f64,
    transform: u32,
    primary: bool,
    monitors: Vec<ApplyMonitor>,
}

#[derive(Clone, Debug, Serialize, Type)]
struct ApplyRequest {
    serial: u32,
    method: u32,
    logical_monitors: Vec<ApplyLogicalMonitor>,
    properties: HashMap<String, Value<'static>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct MonitorConfig {
    #[serde(default)]
    connector: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    scale: Option<f64>,
    #[serde(default)]
    transform: Option<u32>,
    #[serde(default)]
    color_mode: Option<u32>,
    #[serde(default)]
    rgb_range: Option<u32>,
}

fn state_version() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct GnomeState {
    #[serde(default = "state_version")]
    version: u32,
    #[serde(default)]
    monitors: BTreeMap<String, MonitorConfig>,
}

impl Default for GnomeState {
    fn default() -> Self {
        Self {
            version: state_version(),
            monitors: BTreeMap::new(),
        }
    }
}

fn load_state() -> GnomeState {
    std::fs::read_to_string(gnome_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<GnomeState>(&text).ok())
        .unwrap_or_default()
}

fn save_state(state: &GnomeState) {
    match serde_json::to_string_pretty(state) {
        Ok(text) => {
            if let Err(err) = write_atomic(&gnome_state_path(), &text) {
                crate::logs::warn(
                    "monitors",
                    format!("no se pudo guardar el estado de GNOME: {err}"),
                );
            }
        }
        Err(err) => crate::logs::warn(
            "monitors",
            format!("no se pudo serializar el estado de GNOME: {err}"),
        ),
    }
}

fn prop_u32(properties: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    properties.get(key).and_then(|value| u32::try_from(value).ok())
}

fn prop_bool(properties: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    properties.get(key).and_then(|value| bool::try_from(value).ok())
}

fn layout_mode(state: &CurrentState) -> u32 {
    prop_u32(&state.properties, "layout-mode")
        .filter(|mode| matches!(*mode, LAYOUT_MODE_LOGICAL | LAYOUT_MODE_PHYSICAL))
        .unwrap_or(LAYOUT_MODE_LOGICAL)
}

fn supports_layout_mode(state: &CurrentState) -> bool {
    prop_bool(&state.properties, "supports-changing-layout-mode").unwrap_or(false)
        || state.properties.contains_key("layout-mode")
}

fn mode_is_current(mode: &RawMode) -> bool {
    prop_bool(&mode.properties, "is-current").unwrap_or(false)
}

fn mode_is_preferred(mode: &RawMode) -> bool {
    prop_bool(&mode.properties, "is-preferred").unwrap_or(false)
}

fn is_rotated(transform: u32) -> bool {
    matches!(transform, 1 | 3 | 5 | 7)
}

fn logical_size(mode: &RawMode, transform: u32, scale: f64, layout_mode: u32) -> (i32, i32) {
    let (width, height) = if is_rotated(transform) {
        (mode.height, mode.width)
    } else {
        (mode.width, mode.height)
    };
    let (width, height) = if layout_mode == LAYOUT_MODE_LOGICAL {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        (
            (width as f64 / scale).round() as i32,
            (height as f64 / scale).round() as i32,
        )
    } else {
        (width, height)
    };
    (width.max(0), height.max(0))
}

#[derive(Clone, Copy, Debug)]
struct LogicalInfo {
    x: i32,
    y: i32,
    scale: f64,
    transform: u32,
    primary: bool,
}

fn logical_info_by_connector(state: &CurrentState) -> HashMap<String, LogicalInfo> {
    let mut map = HashMap::new();
    for logical in &state.logical_monitors {
        let info = LogicalInfo {
            x: logical.x,
            y: logical.y,
            scale: if logical.scale > 0.0 {
                logical.scale
            } else {
                1.0
            },
            transform: logical.transform,
            primary: logical.primary,
        };
        for spec in &logical.monitors {
            let connector = spec.connector.trim();
            if !connector.is_empty() {
                map.insert(connector.to_string(), info);
            }
        }
    }
    map
}

fn monitors_by_connector(state: &CurrentState) -> HashMap<&str, &RawMonitor> {
    let mut map = HashMap::new();
    for monitor in &state.monitors {
        let connector = monitor.spec.connector.trim();
        if !connector.is_empty() && !connector.starts_with("Writeback") {
            map.insert(connector, monitor);
        }
    }
    map
}

fn normalized_drm_connector(name: &str) -> String {
    // Mutter advertises HDMI as "HDMI-1" while the kernel/DRM connector is
    // "HDMI-A-1". Keep exact names for every other connector type.
    if let Some(rest) = name.strip_prefix("HDMI-A-") {
        format!("HDMI-{rest}")
    } else {
        name.to_string()
    }
}

fn read_edid_id(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 128 || !bytes.starts_with(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]) {
        return None;
    }
    // Same digest as KDE/libkscreen's edidHash so profiles keep matching the
    // same physical monitor even when it is moved to another port.
    let digest = Md5::digest(&bytes);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(hex)
}

fn edid_id_for(connector: &str) -> Option<String> {
    let drm = std::path::Path::new("/sys/class/drm");
    let entries = std::fs::read_dir(drm).ok()?;
    let mut normalized_match: Option<String> = None;
    let wanted = normalized_drm_connector(connector);
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        let Some((card, suffix)) = file_name.split_once('-') else {
            continue;
        };
        if !card.starts_with("card") {
            continue;
        }
        if suffix == connector {
            if let Some(id) = read_edid_id(&entry.path().join("edid")) {
                return Some(id);
            }
        } else if normalized_drm_connector(suffix) == wanted && normalized_match.is_none() {
            normalized_match = read_edid_id(&entry.path().join("edid"));
        }
    }
    normalized_match
}

fn stable_id(spec: &RawMonitorSpec) -> String {
    if let Some(id) = edid_id_for(spec.connector.trim()) {
        return id;
    }
    let vendor = spec.vendor.trim();
    let product = spec.product.trim();
    let serial = spec.serial.trim();
    if !vendor.is_empty() || !product.is_empty() || !serial.is_empty() {
        return format!("desc:{vendor}|{product}|{serial}");
    }
    format!("name:{}", spec.connector.trim())
}

fn find_monitor<'a>(state: &'a CurrentState, connector: &str) -> Option<&'a RawMonitor> {
    state
        .monitors
        .iter()
        .find(|monitor| monitor.spec.connector.trim() == connector)
}

fn current_mode<'a>(monitor: &'a RawMonitor) -> Option<&'a RawMode> {
    monitor
        .modes
        .iter()
        .find(|mode| mode_is_current(mode))
        .or_else(|| monitor.modes.iter().find(|mode| mode_is_preferred(mode)))
        .or_else(|| monitor.modes.first())
}

fn choose_mode<'a>(monitor: &'a RawMonitor, saved: Option<&MonitorConfig>) -> Option<&'a RawMode> {
    if let Some(mode_id) = saved.and_then(|config| config.mode.as_deref()) {
        if let Some(mode) = monitor.modes.iter().find(|mode| mode.id == mode_id) {
            return Some(mode);
        }
    }
    current_mode(monitor)
}

fn supported_scale(mode: &RawMode, wanted: f64) -> Option<f64> {
    if !wanted.is_finite() || wanted <= 0.0 {
        return None;
    }
    mode.supported_scales
        .iter()
        .copied()
        .filter(|scale| (*scale - wanted).abs() <= 0.1)
        .min_by(|a, b| {
            (a - wanted)
                .abs()
                .partial_cmp(&(b - wanted).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn choose_scale(mode: &RawMode, saved: Option<f64>, current: Option<f64>) -> f64 {
    saved
        .and_then(|scale| supported_scale(mode, scale))
        .or_else(|| current.and_then(|scale| supported_scale(mode, scale)))
        .or_else(|| {
            if mode.preferred_scale > 0.0 && mode.preferred_scale.is_finite() {
                Some(mode.preferred_scale)
            } else {
                None
            }
        })
        .or_else(|| mode.supported_scales.first().copied())
        .filter(|scale| *scale > 0.0 && scale.is_finite())
        .unwrap_or(1.0)
}

fn choose_transform(saved: Option<u32>, current: Option<u32>) -> u32 {
    saved
        .filter(|transform| *transform <= 7)
        .or_else(|| current.filter(|transform| *transform <= 7))
        .unwrap_or(0)
}

fn monitor_properties(
    properties: &HashMap<String, OwnedValue>,
    color_mode: Option<u32>,
    rgb_range: Option<u32>,
) -> HashMap<String, Value<'static>> {
    let mut result = HashMap::new();
    if let Some(color_mode) = color_mode.or_else(|| prop_u32(properties, "color-mode")) {
        result.insert("color-mode".to_string(), Value::from(color_mode));
    }
    if let Some(rgb_range) = rgb_range.or_else(|| prop_u32(properties, "rgb-range")) {
        result.insert("rgb-range".to_string(), Value::from(rgb_range));
    }
    result
}

fn root_properties(state: &CurrentState) -> HashMap<String, Value<'static>> {
    let mut properties = HashMap::new();
    if supports_layout_mode(state) {
        properties.insert("layout-mode".to_string(), Value::from(layout_mode(state)));
    }
    properties
}

fn read_error(detail: impl std::fmt::Display) -> String {
    tr!(
        "No se pudo leer la configuración de pantallas: {}",
        "No s'ha pogut llegir la configuració de pantalles: {}",
        "Could not read the display configuration: {}",
        detail
    )
}

fn connect_proxy() -> Result<Proxy<'static>, String> {
    let connection = Connection::session().map_err(read_error)?;
    Proxy::new(&connection, DESTINATION, OBJECT_PATH, INTERFACE).map_err(read_error)
}

fn get_current_state(proxy: &Proxy<'_>) -> Result<CurrentState, String> {
    proxy
        .call::<_, _, CurrentState>("GetCurrentState", &())
        .map_err(read_error)
}

fn apply_request(proxy: &Proxy<'_>, request: &ApplyRequest) -> Result<(), String> {
    proxy
        .call::<_, _, ()>("ApplyMonitorsConfig", request)
        .map_err(|err| format!("ApplyMonitorsConfig: {err}"))
}

fn saved_config_for(
    state: &CurrentState,
    connector: &str,
    saved: Option<&MonitorConfig>,
) -> Option<MonitorConfig> {
    saved.cloned().or_else(|| {
        let monitor = find_monitor(state, connector)?;
        let mode = current_mode(monitor)?;
        Some(MonitorConfig {
            connector: connector.to_string(),
            mode: Some(mode.id.clone()),
            scale: Some(choose_scale(mode, None, None)),
            transform: Some(0),
            color_mode: prop_u32(&monitor.properties, "color-mode"),
            rgb_range: prop_u32(&monitor.properties, "rgb-range"),
        })
    })
}

fn update_snapshot_enabled(state: &CurrentState, saved: &mut GnomeState) -> bool {
    let logicals = logical_info_by_connector(state);
    let mut changed = false;
    let mut seen = HashSet::new();
    for monitor in &state.monitors {
        let connector = monitor.spec.connector.trim();
        if connector.is_empty() || connector.starts_with("Writeback") {
            continue;
        }
        let Some(info) = logicals.get(connector) else {
            continue;
        };
        let mut uuid = stable_id(&monitor.spec);
        if !seen.insert(uuid.clone()) {
            uuid = format!("{uuid}@{connector}");
            seen.insert(uuid.clone());
        }
        let mode = monitor
            .modes
            .iter()
            .find(|mode| mode_is_current(mode))
            .or_else(|| current_mode(monitor));
        let scale = if info.scale > 0.0 { info.scale } else { 1.0 };
        let transform = if info.transform <= 7 {
            info.transform
        } else {
            0
        };
        let config = MonitorConfig {
            connector: connector.to_string(),
            mode: mode.map(|mode| mode.id.clone()),
            scale: Some(scale),
            transform: Some(transform),
            color_mode: prop_u32(&monitor.properties, "color-mode"),
            rgb_range: prop_u32(&monitor.properties, "rgb-range"),
        };
        if saved.monitors.get(&uuid) != Some(&config) {
            saved.monitors.insert(uuid, config);
            changed = true;
        }
    }
    changed
}

pub fn read_outputs() -> Result<Vec<Output>, String> {
    let _guard = gnome_lock();
    let proxy = connect_proxy()?;
    let state = get_current_state(&proxy)?;
    let layout = layout_mode(&state);
    let logicals = logical_info_by_connector(&state);
    let mut saved = load_state();
    let mut saved_changed = false;
    let mut seen_ids = HashSet::new();
    let mut result = Vec::new();

    for monitor in &state.monitors {
        let connector = monitor.spec.connector.trim();
        if connector.is_empty() || connector.starts_with("Writeback") {
            continue;
        }
        let mut uuid = stable_id(&monitor.spec);
        if !seen_ids.insert(uuid.clone()) {
            uuid = format!("{uuid}@{connector}");
            seen_ids.insert(uuid.clone());
        }
        let logical = logicals.get(connector);

        if let Some(info) = logical {
            let mode = monitor
                .modes
                .iter()
                .find(|mode| mode_is_current(mode))
                .or_else(|| current_mode(monitor));
            let (width, height) = mode
                .map(|mode| logical_size(mode, info.transform, info.scale, layout))
                .unwrap_or((0, 0));
            let scale = if info.scale > 0.0 { info.scale } else { 1.0 };
            let config = MonitorConfig {
                connector: connector.to_string(),
                mode: mode.map(|mode| mode.id.clone()),
                scale: Some(scale),
                transform: Some(if info.transform <= 7 {
                    info.transform
                } else {
                    0
                }),
                color_mode: prop_u32(&monitor.properties, "color-mode"),
                rgb_range: prop_u32(&monitor.properties, "rgb-range"),
            };
            if saved.monitors.get(&uuid) != Some(&config) {
                saved.monitors.insert(uuid.clone(), config);
                saved_changed = true;
            }
            result.push(Output {
                uuid,
                name: connector.to_string(),
                selector: connector.to_string(),
                connected: true,
                enabled: true,
                priority: if info.primary { 1 } else { 99 },
                x: info.x,
                y: info.y,
                width,
                height,
                scale,
                primary: info.primary,
            });
        } else {
            let saved_config = saved_config_for(&state, connector, saved.monitors.get(&uuid));
            let mode = saved_config
                .as_ref()
                .and_then(|config| choose_mode(monitor, Some(config)))
                .or_else(|| current_mode(monitor));
            let scale = mode
                .map(|mode| {
                    choose_scale(
                        mode,
                        saved_config.as_ref().and_then(|config| config.scale),
                        None,
                    )
                })
                .unwrap_or(1.0);
            let transform = choose_transform(
                saved_config.as_ref().and_then(|config| config.transform),
                None,
            );
            let (width, height) = mode
                .map(|mode| logical_size(mode, transform, scale, layout))
                .unwrap_or((0, 0));
            result.push(Output {
                uuid,
                name: connector.to_string(),
                selector: connector.to_string(),
                connected: true,
                enabled: false,
                priority: 99,
                x: 0,
                y: 0,
                width,
                height,
                scale,
                primary: false,
            });
        }
    }

    if saved_changed {
        save_state(&saved);
    }
    Ok(result)
}

fn needs_change(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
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

fn build_apply_request(
    state: &CurrentState,
    saved: &GnomeState,
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    method: u32,
) -> Result<ApplyRequest, String> {
    struct Desired {
        connector: String,
        position: (i32, i32),
        mode_id: String,
        scale: f64,
        transform: u32,
        properties: HashMap<String, Value<'static>>,
    }

    let logicals = logical_info_by_connector(state);
    let mut desired = Vec::new();
    for output in targets {
        let connector = output.name.trim();
        let monitor = find_monitor(state, connector)
            .ok_or_else(|| read_error(format!("no se encontró {connector}")))?;
        let saved_config = saved.monitors.get(&output.uuid);
        let mode = choose_mode(monitor, saved_config)
            .ok_or_else(|| read_error(format!("sin modo válido para {connector}")))?;
        let info = logicals.get(connector);
        let scale = choose_scale(
            mode,
            saved_config.and_then(|config| config.scale),
            info.map(|info| info.scale),
        );
        let transform = choose_transform(
            saved_config.and_then(|config| config.transform),
            info.map(|info| info.transform),
        );
        let properties = monitor_properties(
            &monitor.properties,
            saved_config.and_then(|config| config.color_mode),
            saved_config.and_then(|config| config.rgb_range),
        );
        let position = positions
            .get(&output.name)
            .copied()
            .unwrap_or((output.x, output.y));
        desired.push(Desired {
            connector: connector.to_string(),
            position,
            mode_id: mode.id.clone(),
            scale,
            transform,
            properties,
        });
    }

    let primary_connector = targets
        .iter()
        .find(|output| output.enabled && output.primary)
        .map(|output| output.name.clone())
        .or_else(|| {
            desired
                .iter()
                .min_by(|a, b| {
                    (a.position.1, a.position.0, a.connector.as_str()).cmp(&(
                        b.position.1,
                        b.position.0,
                        b.connector.as_str(),
                    ))
                })
                .map(|entry| entry.connector.clone())
        });

    let logical_monitors = desired
        .into_iter()
        .map(|entry| ApplyLogicalMonitor {
            x: entry.position.0,
            y: entry.position.1,
            scale: entry.scale,
            transform: entry.transform,
            primary: primary_connector.as_deref() == Some(entry.connector.as_str()),
            monitors: vec![ApplyMonitor {
                connector: entry.connector,
                mode_id: entry.mode_id,
                properties: entry.properties,
            }],
        })
        .collect();

    Ok(ApplyRequest {
        serial: state.serial,
        method,
        logical_monitors,
        properties: root_properties(state),
    })
}

fn build_force_request(state: &CurrentState) -> Result<ApplyRequest, String> {
    let monitors = monitors_by_connector(state);
    let mut logical_monitors = Vec::new();
    for logical in &state.logical_monitors {
        let mut configs = Vec::new();
        for spec in &logical.monitors {
            let connector = spec.connector.trim();
            let Some(monitor) = monitors.get(connector) else {
                continue;
            };
            let Some(mode) = current_mode(monitor) else {
                continue;
            };
            configs.push(ApplyMonitor {
                connector: connector.to_string(),
                mode_id: mode.id.clone(),
                properties: monitor_properties(&monitor.properties, None, None),
            });
        }
        if configs.is_empty() {
            continue;
        }
        logical_monitors.push(ApplyLogicalMonitor {
            x: logical.x,
            y: logical.y,
            scale: if logical.scale > 0.0 {
                logical.scale
            } else {
                1.0
            },
            transform: if logical.transform <= 7 {
                logical.transform
            } else {
                0
            },
            primary: logical.primary,
            monitors: configs,
        });
    }
    if logical_monitors.is_empty() {
        return Err(tr!(
            "No hay pantallas encendidas que reconfigurar.",
            "No hi ha pantalles enceses per reconfigurar.",
            "There are no enabled screens to reconfigure."
        )
        .to_string());
    }
    Ok(ApplyRequest {
        serial: state.serial,
        method: APPLY_METHOD_PERSISTENT,
        logical_monitors,
        properties: root_properties(state),
    })
}

fn verify_state(
    proxy: &Proxy<'_>,
    target_names: &HashSet<String>,
    expected_positions: &HashMap<String, (i32, i32)>,
) -> bool {
    let Ok(state) = get_current_state(proxy) else {
        return false;
    };
    let logicals = logical_info_by_connector(&state);
    if logicals.len() != target_names.len() {
        return false;
    }
    target_names.iter().all(|name| {
        let Some(info) = logicals.get(name) else {
            return false;
        };
        expected_positions
            .get(name)
            .map(|&(x, y)| info.x == x && info.y == y)
            .unwrap_or(true)
    })
}

pub(super) fn apply_plan(
    connected: &[&Output],
    targets: &[&Output],
    positions: &HashMap<String, (i32, i32)>,
    selected: &HashSet<&str>,
) -> Result<(), String> {
    if !needs_change(connected, targets, positions, selected) {
        crate::logs::info(
            "monitors",
            "GNOME: las pantallas ya coinciden; no hace falta reconfigurar",
        );
        return Ok(());
    }

    let _guard = gnome_lock();
    let proxy = connect_proxy()?;
    let state = get_current_state(&proxy)?;
    let mut saved = load_state();
    if update_snapshot_enabled(&state, &mut saved) {
        save_state(&saved);
    }
    let request = build_apply_request(
        &state,
        &saved,
        targets,
        positions,
        APPLY_METHOD_PERSISTENT,
    )?;
    crate::logs::info(
        "monitors",
        format!(
            "GNOME: ApplyMonitorsConfig método {} para {} monitor(es)",
            request.method,
            request.logical_monitors.len()
        ),
    );
    apply_request(&proxy, &request)?;

    let target_names: HashSet<String> = targets.iter().map(|output| output.name.clone()).collect();
    let expected_positions: HashMap<String, (i32, i32)> = targets
        .iter()
        .filter_map(|output| {
            positions
                .get(&output.name)
                .map(|position| (output.name.clone(), *position))
        })
        .collect();
    sleep(Duration::from_millis(350));
    let mut matched = false;
    for _ in 0..12 {
        if verify_state(&proxy, &target_names, &expected_positions) {
            matched = true;
            break;
        }
        sleep(Duration::from_millis(250));
    }
    if !matched {
        crate::logs::warn(
            "monitors",
            "las salidas de GNOME no alcanzaron el estado pedido tras aplicar el perfil",
        );
    }
    Ok(())
}

/// Re-apply the current GNOME/Mutter monitor configuration persistently. This
/// forces Mutter to rebuild the output layout without turning any enabled
/// screen off.
pub fn force_reconfigure(outputs: &[Output]) -> Result<(), String> {
    let has_enabled = outputs
        .iter()
        .any(|output| output.connected && output.enabled && !output.name.is_empty());
    if !has_enabled {
        return Err(tr!(
            "No hay pantallas encendidas que reconfigurar.",
            "No hi ha pantalles enceses per reconfigurar.",
            "There are no enabled screens to reconfigure."
        )
        .to_string());
    }

    let _guard = gnome_lock();
    let proxy = connect_proxy()?;
    let state = get_current_state(&proxy)?;
    let request = build_force_request(&state)?;
    crate::logs::info(
        "monitors",
        format!(
            "GNOME: reaplicando configuración actual ({} monitor(es))",
            request.logical_monitors.len()
        ),
    );
    apply_request(&proxy, &request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, Value<'static>)]) -> HashMap<String, OwnedValue> {
        pairs
            .iter()
            .map(|(key, value)| {
                (
                    (*key).to_string(),
                    OwnedValue::try_from(value.clone()).expect("owned value"),
                )
            })
            .collect()
    }

    fn mode(id: &str, width: i32, height: i32, current: bool) -> RawMode {
        let mut properties = Vec::new();
        if current {
            properties.push(("is-current", Value::from(true)));
        }
        RawMode {
            id: id.to_string(),
            width,
            height,
            refresh_rate: 60.0,
            preferred_scale: 1.0,
            supported_scales: vec![1.0, 1.25, 1.5],
            properties: values(&properties),
        }
    }

    fn monitor(
        connector: &str,
        modes: Vec<RawMode>,
        color_mode: u32,
        rgb_range: u32,
    ) -> RawMonitor {
        RawMonitor {
            spec: RawMonitorSpec {
                connector: connector.to_string(),
                vendor: "Vendor".to_string(),
                product: "Product".to_string(),
                serial: format!("serial-{connector}"),
            },
            modes,
            properties: values(&[
                ("color-mode", Value::from(color_mode)),
                ("rgb-range", Value::from(rgb_range)),
            ]),
        }
    }

    fn logical(
        connector: &str,
        x: i32,
        y: i32,
        scale: f64,
        transform: u32,
        primary: bool,
    ) -> RawLogicalMonitor {
        RawLogicalMonitor {
            x,
            y,
            scale,
            transform,
            primary,
            monitors: vec![RawMonitorSpec {
                connector: connector.to_string(),
                vendor: "Vendor".to_string(),
                product: "Product".to_string(),
                serial: format!("serial-{connector}"),
            }],
            properties: HashMap::new(),
        }
    }

    fn state(monitors: Vec<RawMonitor>, logicals: Vec<RawLogicalMonitor>) -> CurrentState {
        CurrentState {
            serial: 42,
            monitors,
            logical_monitors: logicals,
            properties: values(&[
                ("layout-mode", Value::from(1u32)),
                ("supports-changing-layout-mode", Value::from(true)),
            ]),
        }
    }

    fn output(
        connector: &str,
        uuid: &str,
        x: i32,
        y: i32,
        enabled: bool,
        primary: bool,
    ) -> Output {
        Output {
            uuid: uuid.to_string(),
            name: connector.to_string(),
            selector: connector.to_string(),
            connected: true,
            enabled,
            priority: if primary { 1 } else { 99 },
            x,
            y,
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary,
        }
    }

    #[test]
    fn skips_when_layout_already_matches() {
        let a = output("DP-1", "a", 0, 0, true, true);
        let b = output("DP-2", "b", 0, 0, false, false);
        let selected: HashSet<&str> = ["a"].into_iter().collect();
        let positions = HashMap::from([("DP-1".to_string(), (0, 0))]);
        assert!(!needs_change(&[&a, &b], &[&a], &positions, &selected));

        let mut positions = positions;
        positions.insert("DP-1".to_string(), (1920, 0));
        assert!(needs_change(&[&a, &b], &[&a], &positions, &selected));
        let selected: HashSet<&str> = ["a", "b"].into_iter().collect();
        assert!(needs_change(&[&a, &b], &[&a, &b], &positions, &selected));
    }

    #[test]
    fn builds_persistent_config_and_restores_disabled_monitor_settings() {
        let raw = state(
            vec![
                monitor(
                    "DP-1",
                    vec![mode("2560x1440@144.000", 2560, 1440, true)],
                    0,
                    1,
                ),
                monitor(
                    "DP-2",
                    vec![mode("1920x1080@60.000", 1920, 1080, true)],
                    0,
                    1,
                ),
            ],
            vec![logical("DP-1", 0, 0, 1.0, 0, true)],
        );
        let mut saved = GnomeState::default();
        saved.monitors.insert(
            "b".to_string(),
            MonitorConfig {
                connector: "DP-2".to_string(),
                mode: Some("1920x1080@60.000".to_string()),
                scale: Some(1.25),
                transform: Some(1),
                color_mode: Some(2),
                rgb_range: Some(3),
            },
        );
        let a = output("DP-1", "a", 0, 0, true, true);
        let b = output("DP-2", "b", 0, 0, false, false);
        let positions = HashMap::from([
            ("DP-1".to_string(), (0, 0)),
            ("DP-2".to_string(), (1920, 0)),
        ]);

        let request = build_apply_request(
            &raw,
            &saved,
            &[&a, &b],
            &positions,
            APPLY_METHOD_PERSISTENT,
        )
        .unwrap();
        assert_eq!(request.serial, 42);
        assert_eq!(request.method, APPLY_METHOD_PERSISTENT);
        assert_eq!(request.logical_monitors.len(), 2);
        assert_eq!(
            request.properties.get("layout-mode"),
            Some(&Value::from(1u32))
        );

        let first = &request.logical_monitors[0];
        assert_eq!(first.monitors[0].connector, "DP-1");
        assert_eq!(first.monitors[0].mode_id, "2560x1440@144.000");
        assert!(first.primary);
        assert!(!request.logical_monitors[1].primary);

        let second = &request.logical_monitors[1];
        assert_eq!(second.x, 1920);
        assert_eq!(second.scale, 1.25);
        assert_eq!(second.transform, 1);
        assert_eq!(second.monitors[0].mode_id, "1920x1080@60.000");
        assert_eq!(
            second.monitors[0].properties.get("color-mode"),
            Some(&Value::from(2u32))
        );
        assert_eq!(
            second.monitors[0].properties.get("rgb-range"),
            Some(&Value::from(3u32))
        );
    }

    #[test]
    fn picks_deterministic_primary_when_current_one_is_off() {
        let raw = state(
            vec![
                monitor("DP-1", vec![mode("2560x1440@60.000", 2560, 1440, true)], 0, 1),
                monitor("DP-2", vec![mode("1920x1080@60.000", 1920, 1080, true)], 0, 1),
                monitor("DP-3", vec![mode("1920x1080@60.000", 1920, 1080, true)], 0, 1),
            ],
            vec![logical("DP-1", 0, 0, 1.0, 0, true)],
        );
        let a = output("DP-1", "a", 0, 0, true, true);
        let b = output("DP-2", "b", 0, 0, false, false);
        let c = output("DP-3", "c", 0, 0, false, false);
        let positions = HashMap::from([
            ("DP-2".to_string(), (1920, 0)),
            ("DP-3".to_string(), (0, 0)),
        ]);
        let request = build_apply_request(
            &raw,
            &GnomeState::default(),
            &[&b, &c],
            &positions,
            APPLY_METHOD_PERSISTENT,
        )
        .unwrap();
        let primary: Vec<&str> = request
            .logical_monitors
            .iter()
            .filter(|logical| logical.primary)
            .map(|logical| logical.monitors[0].connector.as_str())
            .collect();
        assert_eq!(primary, vec!["DP-3"]);
        let _ = a;
    }

    #[test]
    fn falls_back_when_saved_scale_or_mode_is_unsupported() {
        let monitor = monitor(
            "DP-1",
            vec![mode("2560x1440@60.000", 2560, 1440, true)],
            0,
            1,
        );
        let saved = MonitorConfig {
            connector: "DP-1".to_string(),
            mode: Some("missing".to_string()),
            scale: Some(3.0),
            transform: Some(9),
            color_mode: None,
            rgb_range: None,
        };
        let selected = choose_mode(&monitor, Some(&saved)).unwrap();
        assert_eq!(selected.id, "2560x1440@60.000");
        assert_eq!(choose_scale(selected, Some(3.0), Some(1.5)), 1.5);
        assert_eq!(choose_transform(Some(9), Some(2)), 2);
        assert_eq!(logical_size(selected, 0, 1.5, LAYOUT_MODE_LOGICAL), (1707, 960));
        assert_eq!(logical_size(selected, 1, 1.0, LAYOUT_MODE_LOGICAL), (1440, 2560));
        assert_eq!(logical_size(selected, 0, 2.0, LAYOUT_MODE_PHYSICAL), (2560, 1440));
    }

    #[test]
    fn force_request_preserves_current_layout_and_modes() {
        let raw = state(
            vec![
                monitor("DP-1", vec![mode("2560x1440@144.000", 2560, 1440, true)], 0, 1),
                monitor("DP-2", vec![mode("1920x1080@60.000", 1920, 1080, true)], 2, 3),
            ],
            vec![
                logical("DP-1", 0, 0, 1.0, 0, true),
                logical("DP-2", 2560, 0, 1.25, 1, false),
            ],
        );
        let request = build_force_request(&raw).unwrap();
        assert_eq!(request.method, APPLY_METHOD_PERSISTENT);
        assert_eq!(request.logical_monitors.len(), 2);
        assert_eq!(request.logical_monitors[1].x, 2560);
        assert_eq!(request.logical_monitors[1].scale, 1.25);
        assert_eq!(request.logical_monitors[1].transform, 1);
        assert_eq!(
            request.logical_monitors[1].monitors[0]
                .properties
                .get("color-mode"),
            Some(&Value::from(2u32))
        );
        assert_eq!(
            request.logical_monitors[1].monitors[0]
                .properties
                .get("rgb-range"),
            Some(&Value::from(3u32))
        );
    }

    #[test]
    fn apply_request_serializes_with_mutter_signature() {
        use zbus::zvariant::{serialized::Context, to_bytes, LE};
        let raw = state(
            vec![monitor("DP-1", vec![mode("2560x1440@60.000", 2560, 1440, true)], 0, 1)],
            vec![logical("DP-1", 0, 0, 1.0, 0, true)],
        );
        let a = output("DP-1", "a", 0, 0, true, true);
        let positions = HashMap::from([("DP-1".to_string(), (0, 0))]);
        let request = build_apply_request(
            &raw,
            &GnomeState::default(),
            &[&a],
            &positions,
            APPLY_METHOD_PERSISTENT,
        )
        .unwrap();
        assert_eq!(
            <ApplyRequest as Type>::SIGNATURE.to_string(),
            "(uua(iiduba(ssa{sv}))a{sv})"
        );
        let ctxt = Context::new_dbus(LE, 0);
        assert!(to_bytes(ctxt, &request).is_ok());
    }
}
