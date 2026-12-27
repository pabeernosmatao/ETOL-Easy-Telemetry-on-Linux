//! Coloca SimHub y CrewChief en un monitor libre en KDE y Hyprland.
//!
//! En niri lo hace `niri_windows`; aqui se cubren los otros dos escritorios
//! con reglas de ventana:
//!
//! - KDE Plasma: mantiene dos reglas de KWin (`position` en el monitor libre)
//!   activas solo mientras hay un simulador en marcha.
//! - Hyprland: mueve las ventanas principales con `hyprctl eval` y la API Lua
//!   de Hyprland, sin tocar los dashboards (`... (WPF Renderer)`).
//!
//! Los monitores ocupados son los marcados en la regla de ventana del
//! simulador (y, en Hyprland, tambien el monitor real de la ventana del
//! simulador).

use crate::config::Config;
use crate::detect::GameDef;
use crate::hyprland;
use crate::kwin;
use crate::launch::AppKind;
use crate::monitors;
use crate::niri_windows::{free_monitor_target, monitor_numbers, NiriPlacement};
use crate::window_rules;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{HashMap, HashSet};
use std::process::Command;

const KDE_SIMHUB_RULE: &str = "e701a110-0003-4000-8000-000000000001";
const KDE_CREWCHIEF_RULE: &str = "e701a110-0003-4000-8000-000000000002";
const KDE_SIMHUB_CLASS: &str = r"(?i)^(steam_proton|simhubwpf[.]exe)$";
const KDE_SIMHUB_TITLE: &str = r"(?i)^(?!.*\(WPF Renderer\)$)(SimHub($| - .*))$";
const KDE_CREWCHIEF_CLASS: &str = r"(?i)^(steam_proton|crewchief.*[.]exe)$";
const KDE_CREWCHIEF_TITLE: &str = r"(?i)^Crew ?Chief($| - .*)";

/// Punto de entrada unico del hilo de fondo de ETOL.
#[derive(Debug, Default)]
pub struct AppPlacement {
    niri: NiriPlacement,
    kde: KdePlacement,
    hyprland: HyprlandPlacement,
}

impl AppPlacement {
    pub fn new() -> Self {
        Self {
            niri: NiriPlacement::new(),
            kde: KdePlacement::default(),
            hyprland: HyprlandPlacement::default(),
        }
    }

    pub fn tick(&mut self, cfg: &Config, running: &[&'static GameDef]) {
        match cfg.system.desktop.as_str() {
            "niri" => self.niri.tick(cfg, running),
            "kde" => self.kde.tick(cfg, running),
            "hyprland" => self.hyprland.tick(cfg, running),
            _ => {}
        }
    }
}

fn running_game_key(running: &[&'static GameDef]) -> String {
    running
        .iter()
        .map(|def| def.id)
        .collect::<Vec<_>>()
        .join(",")
}

fn rule_monitors(
    cfg: &Config,
    desktop: &str,
    running: &[&'static GameDef],
    occupied: &mut HashSet<String>,
) {
    for def in running {
        let key = window_rules::storage_key(desktop, def.id);
        if let Some(rule) = cfg.window_rules.get(&key) {
            for monitor in &rule.monitors {
                let name = monitor.trim();
                if !name.is_empty() {
                    occupied.insert(name.to_string());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// KDE Plasma / KWin
// ---------------------------------------------------------------------------

fn ensure_kde_order(ids: &[&str]) -> Result<(), String> {
    let current = kwin::get_value("kwinrulesrc", "General", "Order").unwrap_or_default();
    let mut order: Vec<String> = current
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    let mut changed = false;
    for id in ids {
        if !order.iter().any(|item| item == id) {
            order.push((*id).to_string());
            changed = true;
        }
    }
    if changed {
        kwin::set_value("kwinrulesrc", "General", "Order", &order.join(","))
            .map_err(|error| format!("{error:#}"))?;
    }
    Ok(())
}

fn write_kde_rule(
    id: &str,
    description: &str,
    class_regex: &str,
    title_regex: &str,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let set = |key: &str, value: &str| {
        kwin::set_value("kwinrulesrc", id, key, value).map_err(|error| format!("{error:#}"))
    };
    set("Description", description)?;
    set(kwin::ENABLED_KEY, "true")?;
    set("wmclass", class_regex)?;
    set("wmclassmatch", "3")?;
    set("wmclasscomplete", "false")?;
    set("title", title_regex)?;
    set("titlematch", "3")?;
    set("position", &format!("{x},{y}"))?;
    // Aplicar solo al abrir la ventana (3 = Apply). Con Force (2) KWin
    // reimpone la posicion en cada movimiento y la ventana queda anclada.
    set("positionrule", "3")?;
    kwin::remove_legacy_enabled(id);
    Ok(())
}

fn write_kde_rules(x_simhub: i32, y_simhub: i32, x_crewchief: i32, y_crewchief: i32) -> Result<(), String> {
    write_kde_rule(
        KDE_SIMHUB_RULE,
        "ETOL: SimHub en monitor libre",
        KDE_SIMHUB_CLASS,
        KDE_SIMHUB_TITLE,
        x_simhub,
        y_simhub,
    )?;
    write_kde_rule(
        KDE_CREWCHIEF_RULE,
        "ETOL: CrewChief en monitor libre",
        KDE_CREWCHIEF_CLASS,
        KDE_CREWCHIEF_TITLE,
        x_crewchief,
        y_crewchief,
    )?;
    ensure_kde_order(&[KDE_SIMHUB_RULE, KDE_CREWCHIEF_RULE])?;
    kwin::reconfigure().map_err(|error| format!("{error:#}"))?;
    Ok(())
}

fn disable_kde_rules() -> Result<(), String> {
    if !kwin::available() {
        return Ok(());
    }
    let mut changed = false;
    for id in [KDE_SIMHUB_RULE, KDE_CREWCHIEF_RULE] {
        if kwin::get_value("kwinrulesrc", id, "Description").is_none() {
            continue;
        }
        if kwin::get_value("kwinrulesrc", id, kwin::ENABLED_KEY).as_deref() != Some("false") {
            kwin::set_value("kwinrulesrc", id, kwin::ENABLED_KEY, "false")
                .map_err(|error| format!("{error:#}"))?;
            changed = true;
        }
        kwin::remove_legacy_enabled(id);
    }
    if changed {
        kwin::reconfigure().map_err(|error| format!("{error:#}"))?;
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct KdePlacement {
    game: Option<String>,
    applied: Option<String>,
    no_free_warned: bool,
    checked_disabled: bool,
}

impl KdePlacement {
    fn reset_round(&mut self) {
        self.game = None;
        self.applied = None;
        self.no_free_warned = false;
    }

    fn tick(&mut self, cfg: &Config, running: &[&'static GameDef]) {
        if cfg.system.desktop != "kde" {
            return;
        }
        if running.is_empty() {
            if self.game.is_some() || self.applied.is_some() || !self.checked_disabled {
                if let Err(error) = disable_kde_rules() {
                    crate::logs::warn(
                        "kde",
                        format!("no se pudieron desactivar las reglas de apps: {error}"),
                    );
                }
                self.checked_disabled = true;
            }
            self.reset_round();
            return;
        }
        self.checked_disabled = false;
        let current_game = running_game_key(running);
        if self.game.as_deref() != Some(current_game.as_str()) {
            self.game = Some(current_game);
            self.applied = None;
            self.no_free_warned = false;
        }
        if !kwin::available() {
            return;
        }
        let outputs = match monitors::kde::read_outputs() {
            Ok(outputs) => outputs,
            Err(_) => return,
        };
        let mut occupied = HashSet::new();
        rule_monitors(cfg, "kde", running, &mut occupied);
        if occupied.is_empty() {
            if let Some(active) = kwin::active_output_name() {
                occupied.insert(active);
            }
        }
        if occupied.is_empty() {
            return;
        }
        let target = match free_monitor_target(&outputs, &occupied, &monitor_numbers()) {
            Some(target) => target,
            None => {
                if !self.no_free_warned {
                    self.no_free_warned = true;
                    crate::logs::info(
                        "kde",
                        "no hay monitores libres; SimHub y CrewChief se quedan donde estan",
                    );
                }
                if self.applied.take().is_some() {
                    let _ = disable_kde_rules();
                }
                return;
            }
        };
        let Some(output) = outputs
            .iter()
            .find(|output| output.enabled && output.name == target)
        else {
            return;
        };
        let x_simhub = output.x;
        let x_crewchief = output.x + output.width / 2;
        let key = format!("{}:{x_simhub}:{x_crewchief}:{}", output.name, output.y);
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        match write_kde_rules(x_simhub, output.y, x_crewchief, output.y) {
            Ok(()) => {
                self.applied = Some(key);
                self.no_free_warned = false;
                crate::logs::info(
                    "kde",
                    format!("SimHub y CrewChief en {} (monitor libre)", output.name),
                );
            }
            Err(error) => crate::logs::warn(
                "kde",
                format!(
                    "no se pudieron colocar SimHub y CrewChief en {}: {error}",
                    output.name
                ),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Hyprland
// ---------------------------------------------------------------------------

fn run_hypr_json<T: DeserializeOwned>(args: &[&str]) -> Result<T, String> {
    let tool = crate::util::which("hyprctl")
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "hyprctl".to_string());
    let output = Command::new(tool)
        .args(args)
        .output()
        .map_err(|error| format!("hyprctl: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            "hyprctl fallo".to_string()
        } else {
            detail
        });
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("hyprctl: respuesta JSON invalida: {error}"))
}

#[derive(Debug, Clone, Deserialize)]
struct HyprMonitor {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct HyprClient {
    #[serde(default)]
    address: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    monitor: i64,
    #[serde(default)]
    size: Vec<f64>,
}

fn hypr_client_size(client: &HyprClient) -> Option<(f64, f64)> {
    let width = *client.size.first()?;
    let height = *client.size.get(1)?;
    Some((width, height))
}

fn hypr_app_kind(client: &HyprClient) -> Option<AppKind> {
    let class = client.class.trim().to_ascii_lowercase();
    let title = client.title.trim();
    if title.ends_with("(WPF Renderer)") {
        return None;
    }
    if class == "steam_proton" || class == "simhubwpf.exe" {
        if title.starts_with("SimHub - ") {
            let fits_main = hypr_client_size(client)
                .map(|(width, height)| width >= 300.0 && height >= 200.0)
                .unwrap_or(true);
            if fits_main {
                return Some(AppKind::SimHub);
            }
        }
    }
    if (class == "steam_proton" || class.starts_with("crewchief"))
        && title.to_ascii_lowercase().starts_with("crew chief")
    {
        return Some(AppKind::CrewChief);
    }
    None
}

fn hypr_window_position(
    kind: AppKind,
    output: &monitors::Output,
    size: Option<(f64, f64)>,
) -> (i32, i32) {
    let (width, height) = size.unwrap_or((output.width as f64 / 2.0, output.height as f64));
    let (base_x, base_width) = match kind {
        AppKind::CrewChief => (output.x + output.width / 2, output.width - output.width / 2),
        _ => (output.x, output.width / 2),
    };
    let x = base_x + ((base_width as f64 - width) / 2.0).max(0.0).round() as i32;
    let y = output.y + ((output.height as f64 - height) / 2.0).max(0.0).round() as i32;
    (x, y)
}

fn move_hypr_window(address: &str, x: i32, y: i32) -> Result<(), anyhow::Error> {
    let address = address.replace('\\', "\\\\").replace('"', "\\\"");
    let code = format!(
        "local a = \"address:{address}\"; local w = hl.get_window(a); \
         local function go() \
           if hl.get_window(a) then \
             hl.dispatch(hl.dsp.window.move({{ window = a, x = {x}, y = {y}, relative = false }})) \
           end \
         end; \
         if w then \
           if w.floating then go() \
           else \
             hl.dispatch(hl.dsp.window.float({{ window = a, action = \"enable\" }})); \
             hl.timer(go, {{ timeout = 150, type = \"oneshot\" }}) \
           end \
         end"
    );
    hyprland::eval(&code)
}

#[derive(Debug, Default)]
pub struct HyprlandPlacement {
    game: Option<String>,
    placed: HashSet<String>,
    no_free_warned: bool,
}

impl HyprlandPlacement {
    fn reset_round(&mut self) {
        self.game = None;
        self.placed.clear();
        self.no_free_warned = false;
    }

    fn tick(&mut self, cfg: &Config, running: &[&'static GameDef]) {
        if cfg.system.desktop != "hyprland" {
            return;
        }
        if running.is_empty() {
            self.reset_round();
            return;
        }
        let current_game = running_game_key(running);
        if self.game.as_deref() != Some(current_game.as_str()) {
            self.game = Some(current_game);
            self.placed.clear();
            self.no_free_warned = false;
        }
        if !hyprland::available() {
            return;
        }
        let outputs = match monitors::hyprland::read_outputs() {
            Ok(outputs) => outputs,
            Err(_) => return,
        };
        let hypr_monitors: Vec<HyprMonitor> = match run_hypr_json(&["-j", "monitors", "all"]) {
            Ok(monitors) => monitors,
            Err(_) => return,
        };
        let clients: Vec<HyprClient> = match run_hypr_json(&["-j", "clients"]) {
            Ok(clients) => clients,
            Err(_) => return,
        };
        let monitor_names: HashMap<i64, String> = hypr_monitors
            .into_iter()
            .filter(|monitor| !monitor.name.is_empty())
            .map(|monitor| (monitor.id, monitor.name))
            .collect();
        let mut occupied: HashSet<String> = HashSet::new();
        for client in &clients {
            if window_rules::window_matches_any_game(&client.class, &client.title) {
                if let Some(name) = monitor_names.get(&client.monitor) {
                    occupied.insert(name.clone());
                }
            }
        }
        rule_monitors(cfg, "hyprland", running, &mut occupied);
        if occupied.is_empty() {
            return;
        }
        let target_name = match free_monitor_target(&outputs, &occupied, &monitor_numbers()) {
            Some(target) => target,
            None => {
                if !self.no_free_warned {
                    self.no_free_warned = true;
                    crate::logs::info(
                        "hyprland",
                        "no hay monitores libres; SimHub y CrewChief se quedan donde estan",
                    );
                }
                return;
            }
        };
        let Some(target) = outputs
            .iter()
            .find(|output| output.enabled && output.name == target_name)
        else {
            return;
        };
        self.no_free_warned = false;
        for client in &clients {
            let Some(kind) = hypr_app_kind(client) else {
                continue;
            };
            if !matches!(kind, AppKind::SimHub | AppKind::CrewChief) {
                continue;
            }
            if self.placed.contains(&client.address) {
                continue;
            }
            let current = monitor_names
                .get(&client.monitor)
                .map(String::as_str)
                .unwrap_or("");
            let already_free = !occupied.contains(current)
                && outputs
                    .iter()
                    .any(|output| output.enabled && output.name == current);
            if already_free || current == target_name {
                self.placed.insert(client.address.clone());
                continue;
            }
            let (x, y) = hypr_window_position(kind, target, hypr_client_size(client));
            match move_hypr_window(&client.address, x, y) {
                Ok(()) => {
                    self.placed.insert(client.address.clone());
                    crate::logs::info(
                        "hyprland",
                        format!(
                            "{} movido a {} (monitor libre): {}",
                            kind.name(),
                            target_name,
                            client.title
                        ),
                    );
                }
                Err(error) => crate::logs::warn(
                    "hyprland",
                    format!(
                        "no se pudo mover {} a {}: {error:#}",
                        kind.name(),
                        target_name
                    ),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, x: i32, width: i32) -> monitors::Output {
        monitors::Output {
            uuid: name.to_string(),
            name: name.to_string(),
            selector: name.to_string(),
            connected: true,
            enabled: true,
            priority: 99,
            x,
            y: 0,
            width,
            height: 1440,
            scale: 1.0,
            primary: false,
        }
    }

    #[test]
    fn hyprland_matches_apps_but_not_dashboards_or_popups() {
        let mut window = HyprClient {
            address: "0x1".into(),
            class: "steam_proton".into(),
            title: "SimHub - Le Mans Ultimate".into(),
            monitor: 1,
            size: vec![1274.0, 1390.0],
        };
        assert_eq!(hypr_app_kind(&window), Some(AppKind::SimHub));
        window.title = "AIM GS-DASH (WPF Renderer)".into();
        assert_eq!(hypr_app_kind(&window), None);
        window.title = "SimHub".into();
        window.size = vec![512.0, 384.0];
        assert_eq!(hypr_app_kind(&window), None);
        window.title = "SimHub".into();
        window.size = vec![119.0, 34.0];
        assert_eq!(hypr_app_kind(&window), None);
        window.title = "Crew Chief - Active Profile: defaultSettings".into();
        window.size = vec![1274.0, 1390.0];
        assert_eq!(hypr_app_kind(&window), Some(AppKind::CrewChief));
    }

    #[test]
    fn hyprland_splits_apps_across_free_monitor() {
        let monitor = output("DP-1", 0, 2560);
        let simhub = hypr_window_position(AppKind::SimHub, &monitor, Some((1274.0, 1390.0)));
        let crew = hypr_window_position(AppKind::CrewChief, &monitor, Some((1274.0, 1390.0)));
        assert!(simhub.0 >= 0 && simhub.0 + 1274 <= 1280);
        assert!(crew.0 >= 1280 && crew.0 + 1274 <= 2560);
        assert!(simhub.1 >= 0 && simhub.1 + 1390 <= 1440);
    }
}
