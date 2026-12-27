//! Perfiles de monitores para KDE Plasma, Hyprland, GNOME y niri.
//!
//! Replica la funcionalidad de OnOffScreens dentro de ETOL: detecta las
//! pantallas, guarda perfiles por identificador estable (UUID/EDID) y enciende
//! o apaga salidas mediante `kscreen-doctor`, `hyprctl`, Mutter o `niri`. Los
//! datos viven en ETOL (`config.toml` y `state/monitors-*.json`); no se toca la
//! configuracion de OnOffScreens.

pub mod gnome;
pub mod hyprland;
pub mod kde;
pub mod niri;

use crate::config::{self, normalize_monitor_backends, Config, MonitorProfile, Monitors};
use crate::tr;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static APPLY_LOCK: Mutex<()> = Mutex::new(());
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub uuid: String,
    pub name: String,
    /// Selector para las reglas de monitor (nombre en KDE, `desc:` en Hyprland).
    pub selector: String,
    pub connected: bool,
    pub enabled: bool,
    pub priority: i64,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct MonitorScreen {
    pub uuid: String,
    pub name: String,
    pub number: Option<u32>,
    pub connected: bool,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct MonitorState {
    pub screens: Vec<MonitorScreen>,
    /// Perfiles habilitados para el escritorio activo.
    pub profiles: Vec<MonitorProfile>,
    /// Perfiles no habilitados para el escritorio activo.
    pub hidden_profiles: Vec<MonitorProfile>,
    pub active_profile_id: Option<String>,
    pub share_last_profile: bool,
    pub backend: String,
    pub backend_label: String,
    pub backend_error: Option<String>,
    pub map_path: String,
    pub config_path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub screens: Vec<String>,
    /// Escritorios en los que aparece el perfil.
    #[serde(default)]
    pub backends: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapScreen {
    pub num: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Hash EDID estable del monitor, usado para traducir los IDs de pantalla
    /// entre escritorios (KDE usa UUID de KScreen; el resto, hash EDID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edid: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub screens: BTreeMap<String, MapScreen>,
}

impl Default for MapFile {
    fn default() -> Self {
        Self {
            version: 1,
            screens: BTreeMap::new(),
        }
    }
}

fn state_dir() -> PathBuf {
    config::root().join("state")
}

pub fn map_path() -> PathBuf {
    state_dir().join("monitors-map.json")
}

pub(super) fn hyprland_state_path() -> PathBuf {
    state_dir().join("monitors-hyprland.json")
}

pub(super) fn gnome_state_path() -> PathBuf {
    state_dir().join("monitors-gnome.json")
}

pub(super) fn niri_state_path() -> PathBuf {
    state_dir().join("monitors-niri.json")
}

pub(super) fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            tr!(
                "No se pudo crear la carpeta {}: {e}",
                "No s'ha pogut crear la carpeta {}: {e}",
                "Could not create folder {}: {e}",
                parent.display()
            )
        })?;
    }
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temp, text).map_err(|e| {
        tr!(
            "No se pudo escribir {}: {e}",
            "No s'ha pogut escriure {}: {e}",
            "Could not write {}: {e}",
            path.display()
        )
    })?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        tr!(
            "No se pudo guardar {}: {e}",
            "No s'ha pogut desar {}: {e}",
            "Could not save {}: {e}",
            path.display()
        )
    })
}

fn backend_override() -> Option<String> {
    std::env::var("ETOL_MONITORS_BACKEND")
        .ok()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
}

pub fn backend() -> String {
    if let Some(forced) = backend_override() {
        return match forced.as_str() {
            "kde" | "plasma" => "kde".to_string(),
            "hyprland" | "hypr" => "hyprland".to_string(),
            "gnome" | "mutter" | "gnome-shell" => "gnome".to_string(),
            "niri" => "niri".to_string(),
            other => other.to_string(),
        };
    }
    crate::system::desktop_code()
}

pub fn backend_label(code: &str) -> String {
    match code {
        "kde" => "KDE Plasma".to_string(),
        "hyprland" => "Hyprland".to_string(),
        "gnome" => "GNOME".to_string(),
        "niri" => "niri".to_string(),
        other => format!("{} ({other})", tr!("No compatible", "No compatible", "Unsupported")),
    }
}

fn unsupported_error(desktop: &str) -> String {
    tr!(
        "Escritorio no compatible ({}): los perfiles de monitores necesitan KDE Plasma, Hyprland, GNOME o niri.",
        "Escriptori no compatible ({}): els perfils de monitors necessiten KDE Plasma, Hyprland, GNOME o niri.",
        "Unsupported desktop ({}): monitor profiles need KDE Plasma, Hyprland, GNOME or niri.",
        desktop
    )
}

pub fn read_outputs() -> Result<Vec<Output>, String> {
    match backend().as_str() {
        "kde" => kde::read_outputs(),
        "hyprland" => hyprland::read_outputs(),
        "gnome" => gnome::read_outputs(),
        "niri" => niri::read_outputs(),
        other => Err(unsupported_error(other)),
    }
}

fn is_edid_hash(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn normalized_connector_name(name: &str) -> String {
    let name = name.trim();
    if let Some(rest) = name.strip_prefix("HDMI-A-") {
        format!("HDMI-{rest}")
    } else {
        name.to_string()
    }
}

fn read_edid_hash(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 128
        || !bytes.starts_with(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00])
    {
        return None;
    }
    let digest = Md5::digest(&bytes);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(hex)
}

/// Hash EDID del conector activo. Mutter usa `HDMI-1` mientras DRM/KDE/Hyprland/
/// niri usan `HDMI-A-1`; se normaliza el nombre.
fn edid_hash_for_connector(name: &str) -> Option<String> {
    let drm = Path::new("/sys/class/drm");
    let wanted = normalized_connector_name(name);
    let mut normalized_match: Option<String> = None;
    for entry in std::fs::read_dir(drm).ok()?.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        let Some((card, connector)) = file_name.split_once('-') else {
            continue;
        };
        if !card.starts_with("card") {
            continue;
        }
        if connector == name {
            if let Some(id) = read_edid_hash(&entry.path().join("edid")) {
                return Some(id);
            }
        } else if normalized_connector_name(connector) == wanted && normalized_match.is_none() {
            normalized_match = read_edid_hash(&entry.path().join("edid"));
        }
    }
    normalized_match
}

fn output_edid_hash(output: &Output) -> Option<String> {
    edid_hash_for_connector(&output.name)
        .or_else(|| is_edid_hash(&output.uuid).then(|| output.uuid.to_ascii_lowercase()))
}

/// Traduce los IDs de pantalla de un perfil a los del escritorio activo,
/// conservando los que no coinciden (pantallas desconectadas). KDE usa UUID de
/// KScreen y el resto hash EDID; el mapa y el EDID permiten compartir perfiles.
pub fn translate_profile_screens(
    all_outputs: &[Output],
    screens: &[String],
    map: &MapFile,
) -> Vec<String> {
    let connected: Vec<&Output> = all_outputs
        .iter()
        .filter(|o| o.connected && !o.name.is_empty())
        .collect();
    let mut result: Vec<String> = Vec::new();
    for screen in screens {
        if connected.iter().any(|output| output.uuid == *screen) {
            if !result.contains(screen) {
                result.push(screen.clone());
            }
            continue;
        }
        let profile_entry = map.screens.get(screen);
        let profile_name = profile_entry.map(|entry| normalized_connector_name(&entry.name));
        let profile_edid = profile_entry
            .and_then(|entry| entry.edid.clone())
            .or_else(|| is_edid_hash(screen).then(|| screen.to_ascii_lowercase()));
        let matches_edid = |output: &Output| {
            let output_edid = output_edid_hash(output);
            let edid_match = match (profile_edid.as_deref(), output_edid.as_deref()) {
                (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
                _ => false,
            };
            let direct_edid_match = is_edid_hash(screen)
                && output_edid
                    .as_deref()
                    .map(|id| id.eq_ignore_ascii_case(screen))
                    .unwrap_or(false);
            edid_match || direct_edid_match
        };
        let matched = connected
            .iter()
            .copied()
            .find(|output| matches_edid(output))
            .or_else(|| {
                let profile_name = profile_name.as_deref()?;
                connected
                    .iter()
                    .copied()
                    .find(|output| normalized_connector_name(&output.name) == profile_name)
            });
        if let Some(output) = matched {
            if !result.contains(&output.uuid) {
                result.push(output.uuid.clone());
            }
        } else if !result.contains(screen) {
            result.push(screen.clone());
        }
    }
    result
}

/// IDs del perfil que corresponden a salidas conectadas del escritorio activo.
pub fn resolve_profile_screens(all_outputs: &[Output], screens: &[String]) -> Vec<String> {
    let map = load_map();
    let connected: HashSet<&str> = all_outputs
        .iter()
        .filter(|o| o.connected && !o.name.is_empty())
        .map(|o| o.uuid.as_str())
        .collect();
    translate_profile_screens(all_outputs, screens, &map)
        .into_iter()
        .filter(|uuid| connected.contains(uuid.as_str()))
        .collect()
}

fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("mon-{nanos:x}-{counter:x}")
}

fn order_by_position<'a>(outputs: &[&'a Output]) -> Vec<&'a Output> {
    let mut rows: BTreeMap<i32, Vec<&Output>> = BTreeMap::new();
    for output in outputs {
        rows.entry(output.y).or_default().push(output);
    }
    if rows.is_empty() {
        return Vec::new();
    }

    // Fila principal: la que tiene mas pantallas, luego la mas ancha, luego la
    // de menor prioridad. Mismo criterio que OnOffScreens.
    let main_y = rows
        .iter()
        .max_by_key(|(_, row)| {
            let width: i32 = row.iter().map(|o| o.width.max(1)).sum();
            let priority = row.iter().map(|o| o.priority).min().unwrap_or(99);
            (row.len(), width, -priority)
        })
        .map(|(y, _)| *y)
        .unwrap_or(0);

    let mut ordered = Vec::new();
    let mut main_row = rows.get(&main_y).cloned().unwrap_or_default();
    main_row.sort_by_key(|o| (o.x, o.name.clone()));
    ordered.extend(main_row);
    for (y, row) in rows.iter_mut() {
        if *y == main_y {
            continue;
        }
        row.sort_by_key(|o| (o.x, o.name.clone()));
        ordered.extend(row.iter().copied());
    }
    ordered
}

pub fn load_map() -> MapFile {
    std::fs::read_to_string(map_path())
        .ok()
        .and_then(|text| serde_json::from_str::<MapFile>(&text).ok())
        .unwrap_or_default()
}

fn save_map(map: &MapFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(map)
        .map_err(|e| tr!("No se pudo serializar el mapa: {}", "No s'ha pogut serialitzar el mapa: {}", "Could not serialize the map: {}", e))?;
    write_atomic(&map_path(), &text)
}

/// Actualiza y guarda el mapa numero <-> monitor. Las pantallas conocidas
/// conservan su numero y su geometria original (usada para recolocar perfiles).
pub fn refresh_map(outputs: &[Output], rebuild: bool) -> Result<MapFile, String> {
    let mut map = if rebuild { MapFile::default() } else { load_map() };
    let before = serde_json::to_string(&map.screens).unwrap_or_default();

    let connected: Vec<&Output> = outputs
        .iter()
        .filter(|o| o.connected && !o.name.is_empty())
        .collect();

    for output in &connected {
        let edid = output_edid_hash(output);
        if let Some(entry) = map.screens.get_mut(&output.uuid) {
            if entry.name != output.name {
                entry.name = output.name.clone();
            }
            if let Some(edid) = &edid {
                if entry.edid.as_deref() != Some(edid.as_str()) {
                    entry.edid = Some(edid.clone());
                }
            }
        }
    }

    let fresh: Vec<&Output> = connected
        .iter()
        .copied()
        .filter(|o| !map.screens.contains_key(&o.uuid))
        .collect();

    if !fresh.is_empty() {
        let mut used: HashSet<u32> = map.screens.values().map(|s| s.num).collect();
        let mut free = 1u32;
        for output in order_by_position(&fresh) {
            while used.contains(&free) {
                free += 1;
            }
            map.screens.insert(
                output.uuid.clone(),
                MapScreen {
                    num: free,
                    name: output.name.clone(),
                    x: output.x,
                    y: output.y,
                    w: output.width.max(1),
                    h: output.height.max(1),
                    edid: output_edid_hash(output),
                },
            );
            used.insert(free);
        }
    }

    let after = serde_json::to_string(&map.screens).unwrap_or_default();
    if before != after || rebuild {
        save_map(&map)?;
    }
    Ok(map)
}

fn plan_layout(targets: &[&Output], map: &MapFile) -> HashMap<String, (i32, i32)> {
    let mut rows: BTreeMap<i32, Vec<(i32, i32, i32, String)>> = BTreeMap::new();
    for output in targets {
        let (x, y, width, height) = map
            .screens
            .get(&output.uuid)
            .map(|s| (s.x, s.y, s.w.max(1), s.h.max(1)))
            .unwrap_or((
                output.x,
                output.y,
                output.width.max(1),
                output.height.max(1),
            ));
        rows.entry(y)
            .or_default()
            .push((x, width, height, output.name.clone()));
    }

    let widths: Vec<i32> = rows
        .values()
        .map(|row| row.iter().map(|(_, w, _, _)| *w).sum())
        .collect();
    let max_width = widths.iter().copied().max().unwrap_or(0);

    let mut positions = HashMap::new();
    let mut cursor_y = 0;
    for row in rows.values_mut() {
        row.sort_by(|a, b| (a.0, &a.3).cmp(&(b.0, &b.3)));
        let row_width: i32 = row.iter().map(|(_, w, _, _)| *w).sum();
        let row_height = row.iter().map(|(_, _, h, _)| *h).max().unwrap_or(1);
        let mut cursor_x = (max_width - row_width) / 2;
        for (_, width, _, name) in row.iter() {
            positions.insert(name.clone(), (cursor_x, cursor_y));
            cursor_x += width;
        }
        cursor_y += row_height;
    }
    positions
}

/// Aplica un conjunto de identificadores: apaga lo no elegido y recoloca lo
/// elegido sin huecos, conservando las filas.
pub fn apply_targets(all_outputs: &[Output], uuids: &[String]) -> Result<(), String> {
    let resolved = resolve_profile_screens(all_outputs, uuids);
    let selected: HashSet<&str> = resolved.iter().map(String::as_str).collect();
    let connected: Vec<&Output> = all_outputs
        .iter()
        .filter(|o| o.connected && !o.name.is_empty())
        .collect();
    let targets: Vec<&Output> = connected
        .iter()
        .copied()
        .filter(|o| selected.contains(o.uuid.as_str()))
        .collect();

    if targets.is_empty() {
        return Err(tr!(
            "El perfil no tiene ninguna pantalla conectada.",
            "El perfil no té cap pantalla connectada.",
            "The profile has no connected screens."
        )
        .to_string());
    }

    let map = load_map();
    let positions = plan_layout(&targets, &map);

    match backend().as_str() {
        "kde" => kde::apply_plan(&connected, &targets, &positions, &selected),
        "hyprland" => hyprland::apply_plan(&connected, &targets, &positions, &selected),
        "gnome" => gnome::apply_plan(&connected, &targets, &positions, &selected),
        "niri" => niri::apply_plan(&connected, &targets, &positions, &selected),
        other => Err(unsupported_error(other)),
    }
}

/// Fuerza al compositor a reaplicar las salidas encendidas actuales. Las
/// apagadas siguen apagadas.
pub fn force_reconfigure(outputs: &[Output]) -> Result<(), String> {
    match backend().as_str() {
        "kde" => kde::force_reconfigure(outputs),
        "hyprland" => hyprland::force_reconfigure(outputs),
        "gnome" => gnome::force_reconfigure(outputs),
        "niri" => niri::force_reconfigure(outputs),
        other => Err(unsupported_error(other)),
    }
}

fn build_screens(outputs: &[Output], map: &MapFile) -> Vec<MonitorScreen> {
    let mut screens: Vec<MonitorScreen> = outputs
        .iter()
        .filter(|o| o.connected)
        .map(|output| {
            let saved = map.screens.get(&output.uuid);
            let use_saved_geometry = !output.enabled || output.width <= 0 || output.height <= 0;
            let width = if use_saved_geometry {
                saved.map(|s| s.w).unwrap_or(output.width).max(1)
            } else {
                output.width.max(1)
            };
            let height = if use_saved_geometry {
                saved.map(|s| s.h).unwrap_or(output.height).max(1)
            } else {
                output.height.max(1)
            };
            MonitorScreen {
                uuid: output.uuid.clone(),
                name: output.name.clone(),
                number: saved.map(|s| s.num),
                connected: output.connected,
                enabled: output.enabled,
                x: if use_saved_geometry {
                    saved.map(|s| s.x).unwrap_or(output.x)
                } else {
                    output.x
                },
                y: if use_saved_geometry {
                    saved.map(|s| s.y).unwrap_or(output.y)
                } else {
                    output.y
                },
                width,
                height,
                scale: output.scale,
                primary: output.primary,
            }
        })
        .collect();
    screens.sort_by_key(|s| (s.number.unwrap_or(u32::MAX), s.name.clone()));
    screens
}

pub fn active_profile_id(
    profiles: &[MonitorProfile],
    outputs: &[Output],
    monitors: &Monitors,
    backend: &str,
) -> Option<String> {
    let map = load_map();
    let enabled: HashSet<String> = outputs
        .iter()
        .filter(|o| o.connected && o.enabled)
        .map(|o| o.uuid.clone())
        .collect();

    let matches: Vec<&MonitorProfile> = profiles
        .iter()
        .filter(|profile| {
            let target: HashSet<String> =
                translate_profile_screens(outputs, &profile.screens, &map)
                    .into_iter()
                    .collect();
            !target.is_empty() && target == enabled
        })
        .collect();

    if let Some(last) = monitors.last_profile_id(backend, profiles) {
        if let Some(profile) = matches.iter().find(|p| p.id == last) {
            return Some(profile.id.clone());
        }
    }
    matches.first().map(|p| p.id.clone())
}

fn default_profiles(outputs: &[Output], map: &MapFile, backend: &str) -> Vec<MonitorProfile> {
    let mut profiles = Vec::new();
    let mut connected: Vec<&Output> = outputs.iter().filter(|o| o.connected).collect();
    if connected.is_empty() {
        return profiles;
    }
    connected.sort_by_key(|o| {
        (
            map.screens.get(&o.uuid).map(|s| s.num).unwrap_or(u32::MAX),
            o.name.clone(),
        )
    });

    let all_screens: Vec<String> = connected.iter().map(|o| o.uuid.clone()).collect();
    profiles.push(MonitorProfile {
        id: new_id(),
        name: tr!("Todas", "Totes", "All").to_string(),
        screens: all_screens,
        backends: vec![backend.to_string()],
    });

    for output in &connected {
        let number = map
            .screens
            .get(&output.uuid)
            .map(|s| s.num.to_string())
            .unwrap_or_else(|| "?".to_string());
        let name = match crate::i18n::current() {
            crate::i18n::Lang::Es => format!("Solo {} ({})", number, output.name),
            crate::i18n::Lang::Ca => format!("Només {} ({})", number, output.name),
            crate::i18n::Lang::En => format!("Only {} ({})", number, output.name),
        };
        profiles.push(MonitorProfile {
            id: new_id(),
            name,
            screens: vec![output.uuid.clone()],
            backends: vec![backend.to_string()],
        });
    }
    profiles
}

/// Crea los perfiles por defecto si la lista esta vacia y hay pantallas.
fn ensure_default_profiles(
    cfg: &mut Config,
    outputs: &[Output],
    map: &MapFile,
    backend: &str,
) -> Result<bool, String> {
    if !cfg.monitors.profiles.is_empty() {
        return Ok(false);
    }
    let profiles = default_profiles(outputs, map, backend);
    if profiles.is_empty() {
        return Ok(false);
    }
    cfg.monitors.profiles = profiles;
    cfg.save().map_err(|e| format!("{e:#}"))?;
    Ok(true)
}

pub fn build_state() -> MonitorState {
    let mut cfg = Config::load().unwrap_or_default();
    let desktop = backend();
    let mut backend_error: Option<String> = None;
    let mut screens: Vec<MonitorScreen> = Vec::new();
    let mut active = None;
    let mut all_profiles = cfg.monitors.profiles.clone();

    match read_outputs() {
        Ok(outputs) => match refresh_map(&outputs, false) {
            Ok(map) => {
                match ensure_default_profiles(&mut cfg, &outputs, &map, &desktop) {
                    Ok(true) => all_profiles = cfg.monitors.profiles.clone(),
                    Ok(false) => {}
                    Err(err) => backend_error = Some(err),
                }
                // Mostrar las pantallas de cada perfil con los IDs del
                // escritorio activo para que la vista previa sea correcta.
                for profile in &mut all_profiles {
                    profile.screens =
                        translate_profile_screens(&outputs, &profile.screens, &map);
                }
                let visible: Vec<MonitorProfile> = all_profiles
                    .iter()
                    .filter(|profile| profile.supports(&desktop))
                    .cloned()
                    .collect();
                screens = build_screens(&outputs, &map);
                active = active_profile_id(&visible, &outputs, &cfg.monitors, &desktop);
            }
            Err(err) => backend_error = Some(err),
        },
        Err(err) => backend_error = Some(err),
    }

    let profiles: Vec<MonitorProfile> = all_profiles
        .iter()
        .filter(|profile| profile.supports(&desktop))
        .cloned()
        .collect();
    let hidden_profiles: Vec<MonitorProfile> = all_profiles
        .into_iter()
        .filter(|profile| !profile.supports(&desktop))
        .collect();

    MonitorState {
        screens,
        profiles,
        hidden_profiles,
        active_profile_id: active,
        share_last_profile: cfg.monitors.share_last_profile,
        backend_label: backend_label(&desktop),
        backend: desktop,
        backend_error,
        map_path: map_path().display().to_string(),
        config_path: config::config_path().display().to_string(),
    }
}

pub fn rename_or_add_profile(input: ProfileInput) -> Result<(), String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(tr!(
            "El nombre del perfil no puede estar vacio.",
            "El nom del perfil no pot estar buit.",
            "The profile name cannot be empty."
        )
        .to_string());
    }
    let mut screens: Vec<String> = Vec::new();
    for uuid in input.screens {
        if !screens.contains(&uuid) {
            screens.push(uuid);
        }
    }
    if screens.is_empty() {
        return Err(tr!(
            "Elige al menos una pantalla para el perfil.",
            "Tria almenys una pantalla per al perfil.",
            "Choose at least one screen for the profile."
        )
        .to_string());
    }
    let backends = normalize_monitor_backends(&input.backends);
    if backends.is_empty() {
        return Err(tr!(
            "Marca al menos un entorno compatible para el perfil.",
            "Marca almenys un entorn compatible per al perfil.",
            "Tick at least one supported environment for the profile."
        )
        .to_string());
    }

    let _guard = APPLY_LOCK.lock().map_err(|e| e.to_string())?;
    let mut cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let id = input.id.unwrap_or_else(new_id);
    // El mismo nombre puede existir en entornos disjuntos, pero no en un
    // escritorio donde ambos perfiles se mostrarian juntos.
    if cfg.monitors.profiles.iter().any(|profile| {
        profile.id != id
            && profile.name.eq_ignore_ascii_case(name)
            && profile
                .backends
                .iter()
                .any(|backend| backends.contains(backend))
    }) {
        return Err(tr!(
            "Ya existe un perfil llamado «{}».",
            "Ja existeix un perfil anomenat «{}».",
            "A profile named “{}” already exists.",
            name
        ));
    }
    if let Some(existing) = cfg.monitors.profiles.iter_mut().find(|p| p.id == id) {
        existing.name = name.to_string();
        existing.screens = screens;
        existing.backends = backends;
    } else {
        cfg.monitors.profiles.push(MonitorProfile {
            id: id.clone(),
            name: name.to_string(),
            screens,
            backends,
        });
    }

    cfg.save().map_err(|e| format!("{e:#}"))?;
    crate::logs::info("monitors", format!("perfil guardado: {name}"));
    Ok(())
}

pub fn delete_profile(id: &str) -> Result<(), String> {
    let _guard = APPLY_LOCK.lock().map_err(|e| e.to_string())?;
    let mut cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let before = cfg.monitors.profiles.len();
    cfg.monitors.profiles.retain(|p| p.id != id);
    if cfg.monitors.profiles.len() == before {
        return Err(tr!(
            "El perfil no existe.",
            "El perfil no existeix.",
            "The profile does not exist."
        )
        .to_string());
    }
    if cfg.monitors.last_profile.as_deref() == Some(id) {
        cfg.monitors.last_profile = None;
    }
    cfg.monitors.last_profiles.retain(|_, profile_id| profile_id != id);
    cfg.monitors.profile_usage.remove(id);
    cfg.save().map_err(|e| format!("{e:#}"))?;
    crate::logs::info("monitors", format!("perfil borrado: {id}"));
    Ok(())
}

fn backend_display_name(backend: &str) -> &str {
    match backend {
        "kde" => "KDE",
        "hyprland" => "Hyprland",
        "gnome" => "GNOME",
        "niri" => "niri",
        other => other,
    }
}

/// Habilita un perfil existente para otro escritorio. Si otro perfil con el
/// mismo nombre ya esta habilitado alli, se añade un sufijo al nombre.
fn enable_for_backend(profiles: &mut [MonitorProfile], id: &str, backend: &str) -> bool {
    let Some(index) = profiles.iter().position(|profile| profile.id == id) else {
        return false;
    };
    if profiles[index].supports(backend) {
        return false;
    }
    let original_name = profiles[index].name.clone();
    let has_conflict = |candidate: &str| {
        profiles.iter().any(|profile| {
            profile.id != id
                && profile.supports(backend)
                && profile.name.eq_ignore_ascii_case(candidate)
        })
    };
    let mut name = original_name.clone();
    if has_conflict(&name) {
        let suffix = backend_display_name(backend);
        name = format!("{original_name} ({suffix})");
        let mut counter = 2;
        while has_conflict(&name) {
            name = format!("{original_name} ({suffix} {counter})");
            counter += 1;
        }
    }
    let mut backends = profiles[index].backends.clone();
    backends.push(backend.to_string());
    profiles[index].backends = normalize_monitor_backends(&backends);
    profiles[index].name = name;
    true
}

/// Aplica un perfil y lo guarda como ultimo usado. Devuelve su nombre.
pub fn apply_profile(id: &str) -> Result<String, String> {
    let _guard = APPLY_LOCK.lock().map_err(|e| e.to_string())?;
    let backend = backend();
    let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let profile = cfg
        .monitors
        .profiles
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| {
            tr!(
                "El perfil de monitores no existe.",
                "El perfil de monitors no existeix.",
                "The monitor profile does not exist."
            )
            .to_string()
        })?;
    let outputs = read_outputs()?;
    let _ = refresh_map(&outputs, false);
    apply_targets(&outputs, &profile.screens)?;
    // Releer la configuracion despues de aplicar: KDE puede tardar varios
    // segundos y no debe pisar cambios hechos mientras tanto.
    let mut cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    if cfg.monitors.profiles.iter().any(|p| p.id == id) {
        // Aplicar un perfil oculto en este escritorio lo habilita aqui.
        enable_for_backend(&mut cfg.monitors.profiles, id, &backend);
        cfg.monitors.last_profile = Some(profile.id.clone());
        cfg.monitors
            .last_profiles
            .insert(backend.clone(), profile.id.clone());
        *cfg.monitors
            .profile_usage
            .entry(profile.id.clone())
            .or_insert(0) += 1;
        cfg.save().map_err(|e| format!("{e:#}"))?;
    }
    crate::logs::info("monitors", format!("perfil aplicado: {}", profile.name));
    Ok(profile.name)
}

/// Reaplica el ultimo perfil al arrancar con la sesion. Hyprland y niri
/// pierden el estado al recargar su configuracion; KDE y GNOME guardan su
/// propio layout, que puede estar desactualizado si el perfil se aplico en otro
/// escritorio.
pub fn restore_last_profile_on_startup() {
    match backend().as_str() {
        "hyprland" => restore_hyprland_startup(),
        "niri" => restore_niri_startup(),
        "kde" | "gnome" => restore_persistent_startup(),
        _ => {}
    }
}

/// KDE y GNOME persisten su layout de pantallas, pero puede no coincidir con
/// el ultimo perfil aplicado en otro escritorio. Se reintenta unos segundos
/// mientras termina de arrancar la sesion.
fn restore_persistent_startup() {
    std::thread::sleep(Duration::from_millis(1500));
    for attempt in 1..=10 {
        match try_restore_last_profile() {
            Ok(()) => return,
            Err(err) if attempt < 10 => {
                std::thread::sleep(Duration::from_millis(1000));
                let _ = err;
            }
            Err(err) => {
                crate::logs::warn(
                    "monitors",
                    format!("no se pudo restaurar el ultimo perfil al iniciar: {err}"),
                );
            }
        }
    }
}

fn restore_hyprland_startup() {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut stream = connect_hyprland_event_socket();
    std::thread::sleep(Duration::from_millis(800));
    restore_last_profile();

    let Some(stream) = stream.as_mut() else {
        return;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut pending = String::new();
    let mut buffer = [0u8; 512];
    let mut last_reload: Option<Instant> = None;
    let mut accept_after = Instant::now();

    while Instant::now() < deadline {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                pending.push_str(&String::from_utf8_lossy(&buffer[..n]));
                while let Some(pos) = pending.find('\n') {
                    let line: String = pending.drain(..=pos).collect();
                    if line.starts_with("configreloaded>>") && Instant::now() >= accept_after {
                        last_reload = Some(Instant::now());
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
        if let Some(at) = last_reload {
            if at.elapsed() >= Duration::from_millis(1200) {
                crate::logs::info("monitors", "reaplicando el ultimo perfil tras recargar Hyprland");
                restore_last_profile();
                accept_after = Instant::now() + Duration::from_millis(500);
                last_reload = None;
            }
        }
    }
}

fn restore_niri_startup() {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut stream = connect_niri_event_stream();
    std::thread::sleep(Duration::from_millis(800));
    restore_last_profile();

    let Some((child, receiver)) = stream.as_mut() else {
        return;
    };
    let mut last_reload: Option<Instant> = None;
    let mut accept_after = Instant::now();

    while Instant::now() < deadline {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if line.contains("\"ConfigLoaded\"") && Instant::now() >= accept_after {
                    last_reload = Some(Instant::now());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if let Some(at) = last_reload {
            if at.elapsed() >= Duration::from_millis(1200) {
                crate::logs::info("monitors", "reaplicando el ultimo perfil tras recargar niri");
                restore_last_profile();
                // Ignorar eventos provocados por nuestra propia aplicacion.
                accept_after = Instant::now() + Duration::from_millis(500);
                last_reload = None;
            }
        }
    }

    let _ = child.kill();
    let _ = child.wait();
}

fn connect_niri_event_stream() -> Option<(
    std::process::Child,
    std::sync::mpsc::Receiver<String>,
)> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let mut child = std::process::Command::new("niri")
        .args(["msg", "--json", "event-stream"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    Some((child, receiver))
}

fn connect_hyprland_event_socket() -> Option<UnixStream> {
    for _ in 0..10 {
        if let Some(path) = hyprland_event_socket() {
            if let Ok(stream) = UnixStream::connect(path) {
                return Some(stream);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn hyprland_event_socket() -> Option<PathBuf> {
    let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let mut candidates = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        candidates.push(
            PathBuf::from(runtime)
                .join("hypr")
                .join(&signature)
                .join(".socket2.sock"),
        );
    }
    candidates.push(
        PathBuf::from("/tmp/hypr")
            .join(&signature)
            .join(".socket2.sock"),
    );
    candidates.into_iter().find(|path| path.exists())
}

fn restore_last_profile() {
    if let Err(err) = try_restore_last_profile() {
        crate::logs::warn(
            "monitors",
            format!("no se pudo restaurar el ultimo perfil al iniciar: {err}"),
        );
    }
}

fn try_restore_last_profile() -> Result<(), String> {
    let backend = backend();
    let _guard = APPLY_LOCK.lock().map_err(|e| e.to_string())?;
    let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let Some(id) = cfg.monitors.last_profile_id(&backend, &cfg.monitors.profiles) else {
        return Ok(());
    };
    let Some(profile) = cfg
        .monitors
        .profiles
        .iter()
        .find(|profile| profile.id == id)
        .cloned()
    else {
        return Ok(());
    };
    let outputs = read_outputs()?;
    let _ = refresh_map(&outputs, false);
    let resolved = resolve_profile_screens(&outputs, &profile.screens);
    if resolved.is_empty() {
        return Ok(());
    }
    apply_targets(&outputs, &resolved)?;

    // Guardar el ultimo perfil de este escritorio sin pisar el global, para que
    // los modos compartido y por escritorio sigan funcionando tras reiniciar.
    let mut current = Config::load().map_err(|e| format!("{e:#}"))?;
    if current.monitors.last_profiles.get(&backend).map(String::as_str)
        != Some(profile.id.as_str())
    {
        current
            .monitors
            .last_profiles
            .insert(backend, profile.id.clone());
        current.save().map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

/// Configuracion activa de Hyprland (incluye `--config` usado por shells como DMS).
fn hyprland_active_config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HYPRLAND_CONFIG") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let output = std::process::Command::new("hyprctl")
        .args(["-j", "instances"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let instances: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let pid = instances
        .as_array()?
        .iter()
        .find_map(|instance| instance.get("pid")?.as_u64())?;
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<String> = cmdline
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    for (index, arg) in args.iter().enumerate() {
        let value: Option<&str> = if arg == "-c" || arg == "--config" {
            args.get(index + 1).map(String::as_str)
        } else {
            arg.strip_prefix("--config=")
        };
        if let Some(value) = value {
            let path = PathBuf::from(value);
            let path = if path.is_absolute() {
                path
            } else {
                cwd.as_ref()?.join(path)
            };
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub fn open_display_settings() -> Result<(), String> {
    match backend().as_str() {
        "kde" => {
            for command in ["kcmshell6", "kcmshell5", "systemsettings6", "systemsettings"] {
                if std::process::Command::new(command)
                    .arg("kcm_kscreen")
                    .spawn()
                    .is_ok()
                {
                    return Ok(());
                }
            }
            Err(tr!(
                "No se encontro el panel de pantallas de KDE (kcmshell6/kscreen).",
                "No s'ha trobat el panell de pantalles del KDE (kcmshell6/kscreen).",
                "Could not find the KDE display settings panel (kcmshell6/kscreen)."
            )
            .to_string())
        }
        "hyprland" => {
            if crate::util::which("nwg-displays").is_some()
                && std::process::Command::new("nwg-displays").spawn().is_ok()
            {
                return Ok(());
            }
            if let Some(dir) = crate::hyprland::config_dir() {
                let mut candidates: Vec<PathBuf> = Vec::new();
                if let Some(active) = hyprland_active_config_path() {
                    candidates.push(active);
                }
                for relative in ["config/monitors.lua", "monitors.lua", "hyprland.lua", "hyprland.conf"] {
                    candidates.push(dir.join(relative));
                }
                if let Some(file) = candidates.into_iter().find(|path| path.is_file()) {
                    return std::process::Command::new("xdg-open")
                        .arg(file)
                        .spawn()
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                }
                if dir.is_dir() {
                    return std::process::Command::new("xdg-open")
                        .arg(dir)
                        .spawn()
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                }
            }
            Err(tr!(
                "No se encontro la configuracion de pantallas de Hyprland.",
                "No s'ha trobat la configuració de pantalles de Hyprland.",
                "Could not find the Hyprland display configuration."
            )
            .to_string())
        }
        "gnome" => match std::process::Command::new("gnome-control-center")
            .arg("display")
            .spawn()
        {
            Ok(_) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(tr!(
                "No se encontro el panel de pantallas de GNOME (gnome-control-center).",
                "No s'ha trobat el panell de pantalles del GNOME (gnome-control-center).",
                "Could not find the GNOME display settings panel (gnome-control-center)."
            )
            .to_string()),
            Err(err) => Err(format!("gnome-control-center: {err}")),
        },
        "niri" => {
            let dir = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| crate::util::home().join(".config"))
                .join("niri");
            let active = std::env::var_os("NIRI_CONFIG")
                .map(PathBuf::from)
                .filter(|path| path.is_file())
                .or_else(|| {
                    let file = dir.join("config.kdl");
                    file.is_file().then_some(file)
                });
            let target = active.unwrap_or_else(|| dir.clone());
            if !target.exists() {
                return Err(tr!(
                    "No se encontro la configuracion de pantallas de niri (config.kdl).",
                    "No s'ha trobat la configuració de pantalles de niri (config.kdl).",
                    "Could not find the niri display configuration (config.kdl)."
                )
                .to_string());
            }
            std::process::Command::new("xdg-open")
                .arg(&target)
                .spawn()
                .map(|_| ())
                .map_err(|err| {
                    tr!(
                        "No se pudo abrir la configuracion de niri: {}",
                        "No s'ha pogut obrir la configuració de niri: {}",
                        "Could not open the niri configuration: {}",
                        err
                    )
                    .to_string()
                })
        }
        other => Err(unsupported_error(other)),
    }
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
    fn main_row_is_numbered_first() {
        let a = output("A", "a", 0, 0, 1920, 1080);
        let b = output("B", "b", 0, 1080, 1920, 1080);
        let c = output("C", "c", 1920, 1080, 1920, 1080);
        let d = output("D", "d", 3840, 1080, 1920, 1080);
        let ordered = order_by_position(&[&a, &b, &c, &d]);
        let names: Vec<&str> = ordered.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["B", "C", "D", "A"]);
    }

    #[test]
    fn plan_keeps_rows_and_removes_gaps() {
        let a = output("A", "a", 0, 0, 1920, 1080);
        let b = output("B", "b", 1920, 0, 1920, 1080);
        let c = output("C", "c", 960, 1080, 1920, 1080);

        let mut map = MapFile::default();
        for o in [&a, &b, &c] {
            map.screens.insert(
                o.uuid.clone(),
                MapScreen {
                    num: 1,
                    name: o.name.clone(),
                    x: o.x,
                    y: o.y,
                    w: o.width,
                    h: o.height,
                    edid: None,
                },
            );
        }

        let all = plan_layout(&[&a, &b, &c], &map);
        assert_eq!(all["A"], (0, 0));
        assert_eq!(all["B"], (1920, 0));
        assert_eq!(all["C"], (960, 1080));

        let subset = plan_layout(&[&b, &c], &map);
        assert_eq!(subset["B"], (0, 0));
        assert_eq!(subset["C"], (0, 1080));
    }

    #[test]
    fn active_profile_matches_enabled_screens() {
        let a = output("A", "a", 0, 0, 1920, 1080);
        let mut b = output("B", "b", 1920, 0, 1920, 1080);
        b.enabled = false;
        let profiles = vec![
            MonitorProfile {
                id: "all".into(),
                name: "All".into(),
                screens: vec!["a".into(), "b".into()],
                backends: vec!["niri".into()],
            },
            MonitorProfile {
                id: "one".into(),
                name: "One".into(),
                screens: vec!["a".into()],
                backends: vec!["niri".into()],
            },
        ];
        let monitors = Monitors::default();
        let active = active_profile_id(&profiles, &[a, b], &monitors, "niri");
        assert_eq!(active.as_deref(), Some("one"));
    }

    #[test]
    fn translates_profile_screen_ids_between_backends_by_name_and_edid() {
        let kde = output("TEST-1", "5a17ffe5-df1a-4c10-ba6c-3894ca1eb934", 0, 0, 1920, 1080);
        let other = output("TEST-2", "37c99b30-6f47-42fa-bee2-f25acb3b4e8d", 1920, 0, 1920, 1080);
        let edid = "dda4bbc34cae3b03cc24e39179204ee0";
        let mut map = MapFile::default();
        map.screens.insert(
            kde.uuid.clone(),
            MapScreen {
                num: 1,
                name: "TEST-1".to_string(),
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                edid: Some(edid.to_string()),
            },
        );
        map.screens.insert(
            edid.to_string(),
            MapScreen {
                num: 1,
                name: "TEST-1".to_string(),
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                edid: Some(edid.to_string()),
            },
        );
        let translated = translate_profile_screens(
            &[kde.clone(), other.clone()],
            &[edid.to_string()],
            &map,
        );
        assert_eq!(translated, vec![kde.uuid.clone()]);

        let back = translate_profile_screens(
            &[Output {
                uuid: edid.to_string(),
                ..kde.clone()
            }],
            &[kde.uuid.clone()],
            &map,
        );
        assert_eq!(back, vec![edid.to_string()]);

        // Unknown IDs stay in the list so the UI can show them as missing.
        let missing = translate_profile_screens(&[kde], &["missing".to_string()], &map);
        assert_eq!(missing, vec!["missing"]);
    }

    #[test]
    fn enables_hidden_profile_with_suffix_on_name_conflict() {
        let mut profiles = vec![
            MonitorProfile {
                id: "a".into(),
                name: "Cine".into(),
                screens: vec!["x".into()],
                backends: vec!["kde".into()],
            },
            MonitorProfile {
                id: "b".into(),
                name: "Cine".into(),
                screens: vec!["y".into()],
                backends: vec!["niri".into()],
            },
        ];
        assert!(enable_for_backend(&mut profiles, "b", "kde"));
        assert_eq!(profiles[1].name, "Cine (KDE)");
        assert_eq!(profiles[1].backends, vec!["kde", "niri"]);
        assert!(!enable_for_backend(&mut profiles, "b", "kde"));
    }
}
