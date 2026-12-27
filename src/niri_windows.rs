//! Colocacion de SimHub y CrewChief en un monitor libre bajo niri.
//!
//! Los perfiles de monitores de ETOL deciden que salidas estan encendidas y las
//! reglas de ventana de niri marcan el monitor reservado para el simulador.
//! Mientras hay un simulador abierto, ETOL mira que salidas siguen libres y
//! escribe reglas `open-on-output` para que SimHub y CrewChief se abran en una
//! de ellas; los dashboards (`... (WPF Renderer)`) no se tocan. Asi niri abre
//! las apps directamente en el monitor libre sin cambiar el foco ni la salida
//! primaria de XWayland.
//!
//! Solo se actua sobre niri. En KDE los dashboards se pueden arrastrar entre
//! monitores sin esta capa.

use crate::config::Config;
use crate::detect::{self, GameDef};
use crate::monitors::{self, Output};
use crate::window_rules;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{HashMap, HashSet};
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
struct NiriWorkspace {
    id: u64,
    output: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct WindowLayout {
    #[serde(default)]
    window_size: Option<Vec<f64>>,
    #[serde(default)]
    tile_size: Option<Vec<f64>>,
}

#[derive(Debug, Clone, Deserialize)]
struct NiriWindow {
    id: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    app_id: String,
    workspace_id: u64,
    #[serde(default)]
    is_floating: bool,
    #[serde(default)]
    layout: Option<WindowLayout>,
}

fn run_niri_json<T: DeserializeOwned>(subcommand: &str) -> Result<T, String> {
    let output = Command::new("niri")
        .args(["msg", "--json", subcommand])
        .output()
        .map_err(|error| format!("niri {subcommand}: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            detail
        };
        return Err(format!("niri {subcommand}: {detail}"));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("niri {subcommand}: respuesta JSON invalida: {error}"))
}

fn toggle_fullscreen(id: u64) -> Result<(), String> {
    let result = Command::new("niri")
        .args([
            "msg",
            "action",
            "fullscreen-window",
            "--id",
            &id.to_string(),
        ])
        .output()
        .map_err(|error| format!("niri fullscreen-window: {error}"))?;
    if result.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).trim().to_string())
    }
}

fn is_fullscreen_like(window: &NiriWindow, output: &Output) -> bool {
    // Una ventana flotante a tamano completo (por ejemplo, LMU configurado en
    // modo ventana a 2560x1440) no es pantalla completa de niri.
    if window.is_floating {
        return false;
    }
    let Some(layout) = window.layout.as_ref() else {
        return false;
    };
    let Some(tile) = layout.tile_size.as_ref() else {
        return false;
    };
    let Some(window_size) = layout.window_size.as_ref() else {
        return false;
    };
    let (Some(tile_w), Some(tile_h)) = (tile.first(), tile.get(1)) else {
        return false;
    };
    let (Some(win_w), Some(win_h)) = (window_size.first(), window_size.get(1)) else {
        return false;
    };
    let target_w = output.width as f64;
    let target_h = output.height as f64;
    (*tile_w - target_w).abs() < 1.0
        && (*tile_h - target_h).abs() < 1.0
        && (*win_w - target_w).abs() < 1.0
        && (*win_h - target_h).abs() < 1.0
}

pub(crate) fn monitor_numbers() -> HashMap<String, u32> {
    monitors::load_map()
        .screens
        .values()
        .map(|screen| (screen.name.clone(), screen.num))
        .collect()
}

pub(crate) fn free_monitor_target(
    outputs: &[Output],
    occupied: &HashSet<String>,
    numbers: &HashMap<String, u32>,
) -> Option<String> {
    let mut candidates: Vec<&Output> = outputs
        .iter()
        .filter(|output| output.enabled && !occupied.contains(&output.name))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| {
        let number_a = numbers.get(&a.name).copied().unwrap_or(u32::MAX);
        let number_b = numbers.get(&b.name).copied().unwrap_or(u32::MAX);
        number_a
            .cmp(&number_b)
            .then_with(|| a.x.cmp(&b.x))
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| a.name.cmp(&b.name))
    });
    candidates.first().map(|output| output.name.clone())
}

fn occupied_outputs(
    cfg: &Config,
    running: &[&'static GameDef],
    windows: &[NiriWindow],
    workspaces: &[NiriWorkspace],
) -> HashSet<String> {
    let workspace_output: HashMap<u64, &str> = workspaces
        .iter()
        .map(|workspace| (workspace.id, workspace.output.as_str()))
        .collect();
    let mut occupied = HashSet::new();
    for window in windows {
        if window_rules::window_matches_any_game(&window.app_id, &window.title) {
            if let Some(output) = workspace_output.get(&window.workspace_id) {
                occupied.insert((*output).to_string());
            }
        }
    }
    for def in running {
        let key = window_rules::storage_key("niri", def.id);
        if let Some(rule) = cfg.window_rules.get(&key) {
            for monitor in &rule.monitors {
                let name = monitor.trim();
                if !name.is_empty() {
                    occupied.insert(name.to_string());
                }
            }
        }
    }
    occupied
}

/// Estado del vigilante de colocacion dentro del hilo de fondo de ETOL.
#[derive(Debug, Default)]
pub struct NiriPlacement {
    game: Option<String>,
    target: Option<String>,
    no_free_warned: bool,
}

impl NiriPlacement {
    pub fn new() -> Self {
        Self::default()
    }

    fn clear_apps(&mut self) {
        if self.target.take().is_some() {
            if let Err(error) = window_rules::write_niri_apps(None) {
                crate::logs::warn(
                    "niri",
                    format!("no se pudieron quitar las reglas de SimHub/CrewChief: {error:#}"),
                );
            }
        }
    }

    fn reset(&mut self) {
        self.game = None;
        self.clear_apps();
        self.no_free_warned = false;
    }

    /// Revisa las ventanas abiertas un tick del vigilante.
    ///
    /// No hace nada fuera de niri ni sin un simulador en marcha. Cuando el
    /// simulador desaparece se limpia el estado para volver a colocar las apps
    /// en el siguiente arranque.
    pub fn tick(&mut self, cfg: &Config, running: &[&'static GameDef]) {
        if cfg.system.desktop != "niri" {
            self.reset();
            return;
        }
        if running.is_empty() {
            self.reset();
            return;
        }
        let current_game = running
            .iter()
            .map(|def| def.id)
            .collect::<Vec<_>>()
            .join(",");
        if self.game.as_deref() != Some(current_game.as_str()) {
            self.game = Some(current_game);
            self.no_free_warned = false;
        }

        let outputs = match monitors::niri::read_outputs() {
            Ok(outputs) => outputs,
            Err(_) => return,
        };
        let windows: Vec<NiriWindow> = match run_niri_json("windows") {
            Ok(windows) => windows,
            Err(_) => return,
        };
        let workspaces: Vec<NiriWorkspace> = match run_niri_json("workspaces") {
            Ok(workspaces) => workspaces,
            Err(_) => return,
        };
        let workspace_output: HashMap<u64, &str> = workspaces
            .iter()
            .map(|workspace| (workspace.id, workspace.output.as_str()))
            .collect();
        for window in &windows {
            let Some(def) = detect::GAMES
                .iter()
                .find(|def| window_rules::window_matches_game(def.id, &window.app_id, &window.title))
            else {
                continue;
            };
            let output_name = workspace_output
                .get(&window.workspace_id)
                .copied()
                .unwrap_or("");
            let suppress = cfg
                .window_rules
                .get(&window_rules::storage_key("niri", def.id))
                .map(|rule| rule.suppress_fullscreen)
                .unwrap_or(false);
            if suppress {
                if let Some(output) = outputs
                    .iter()
                    .find(|output| output.enabled && output.name == output_name)
                {
                    if is_fullscreen_like(window, output) {
                        match toggle_fullscreen(window.id) {
                            Ok(()) => crate::logs::info(
                                "niri",
                                format!(
                                    "{} devuelto a modo ventana (pantalla completa desactivada)",
                                    def.name
                                ),
                            ),
                            Err(error) => crate::logs::warn(
                                "niri",
                                format!(
                                    "no se pudo devolver {} a modo ventana: {error}",
                                    def.name
                                ),
                            ),
                        }
                    }
                }
            }
        }
        let occupied = occupied_outputs(cfg, running, &windows, &workspaces);
        if occupied.is_empty() {
            return;
        }
        let target = match free_monitor_target(&outputs, &occupied, &monitor_numbers()) {
            Some(target) => target,
            None => {
                if !self.no_free_warned {
                    self.no_free_warned = true;
                    crate::logs::info(
                        "niri",
                        "no hay monitores libres; SimHub y CrewChief se quedan donde estan",
                    );
                }
                if self.target.take().is_some() {
                    let _ = window_rules::write_niri_apps(None);
                }
                return;
            }
        };
        self.no_free_warned = false;
        if self.target.as_deref() != Some(target.as_str()) {
            match window_rules::write_niri_apps(Some(&target)) {
                Ok(()) => {
                    crate::logs::info(
                        "niri",
                        format!(
                            "SimHub y CrewChief se abriran en {} (monitor libre)",
                            target
                        ),
                    );
                    self.target = Some(target);
                }
                Err(error) => crate::logs::warn(
                    "niri",
                    format!("no se pudieron configurar las reglas de apps: {error:#}"),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, enabled: bool, x: i32, y: i32) -> Output {
        Output {
            uuid: name.to_lowercase(),
            name: name.to_string(),
            selector: name.to_string(),
            connected: true,
            enabled,
            priority: 99,
            x,
            y,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: false,
        }
    }

    fn window(id: u64, app_id: &str, title: &str, width: f64, height: f64) -> NiriWindow {
        NiriWindow {
            id,
            title: title.to_string(),
            app_id: app_id.to_string(),
            workspace_id: 1,
            is_floating: false,
            layout: Some(WindowLayout {
                window_size: Some(vec![width, height]),
                tile_size: None,
            }),
        }
    }

    #[test]
    fn chooses_first_free_enabled_monitor_by_number() {
        let outputs = vec![
            output("DP-1", true, 0, 1080),
            output("DP-2", true, 2560, 1080),
            output("DP-3", true, 5120, 1080),
            output("HDMI-A-1", false, 2880, 0),
        ];
        let occupied = HashSet::from(["DP-2".to_string()]);
        let numbers = HashMap::from([
            ("DP-1".to_string(), 1),
            ("DP-2".to_string(), 2),
            ("DP-3".to_string(), 3),
            ("HDMI-A-1".to_string(), 4),
        ]);
        assert_eq!(
            free_monitor_target(&outputs, &occupied, &numbers).as_deref(),
            Some("DP-1")
        );
        let occupied = HashSet::from(["DP-1".into(), "DP-2".into(), "DP-3".into()]);
        assert_eq!(free_monitor_target(&outputs, &occupied, &numbers), None);
    }

    #[test]
    fn full_size_floating_window_is_not_fullscreen() {
        let monitor = output("DP-2", true, 2560, 1080);
        let mut game = window(
            1,
            "steam_app_2399420",
            "Le Mans Ultimate v1.5000",
            2560.0,
            1440.0,
        );
        game.layout.as_mut().unwrap().tile_size = Some(vec![2560.0, 1440.0]);
        game.is_floating = true;
        assert!(!is_fullscreen_like(&game, &monitor));
        game.is_floating = false;
        assert!(is_fullscreen_like(&game, &monitor));
    }

    #[test]
    fn matches_simulator_windows_from_descriptor() {
        assert!(window_rules::window_matches_any_game(
            "steam_app_2399420",
            "Le Mans Ultimate v1.5000"
        ));
        assert!(!window_rules::window_matches_any_game(
            "org.kde.dolphin",
            "UserData — Dolphin"
        ));
        assert!(window_rules::window_matches_any_game(
            "gamescope",
            "RaceRoom Racing Experience"
        ));
    }
}
