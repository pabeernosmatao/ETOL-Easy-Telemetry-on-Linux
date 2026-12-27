//! Reglas de ventana por simulador para Hyprland, KDE/KWin y niri.
//!
//! El asistente de Configuracion de pantallas guarda cada regla en
//! `config.toml` (`[window_rules]`) y la escribe en el escritorio elegido:
//!
//! - Hyprland: `~/.config/hypr/etol-games.lua`, cargado con
//!   `require("etol-games")` desde `hyprland.lua`. Es independiente de DMS (no
//!   toca `~/.config/hypr/dms/user.lua`).
//! - KDE Plasma: una regla en `~/.config/kwinrulesrc` y, si se pide, un script
//!   de KWin en `~/.local/share/kwin/scripts/etol-window-<juego>/` para juegos
//!   que vuelven a pedir pantalla completa despues de abrirse.
//! - niri: `~/.config/niri/etol-games.kdl`, cargado con `include` desde
//!   `config.kdl`. Quita el borde/focus ring y las esquinas redondeadas de la
//!   ventana del simulador. La barra superior pertenece al shell (layer-shell)
//!   y no se puede ocultar desde una regla de ventana de niri; cada usuario
//!   configura su auto-ocultado en su shell.

use crate::config::{Config, WindowRuleConfig};
use crate::detect::{self, GameDef};
use crate::kwin;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const HYPR_GAMES_FILE: &str = "etol-games.lua";
const HYPR_GAMES_BEGIN: &str = "-- ETOL_GAMES_BEGIN";
const HYPR_GAMES_END: &str = "-- ETOL_GAMES_END";

const NIRI_GAMES_FILE: &str = "etol-games.kdl";
const NIRI_APPS_FILE: &str = "etol-apps.kdl";
const NIRI_GAMES_BEGIN: &str = "// ETOL_NIRI_BEGIN";
const NIRI_GAMES_END: &str = "// ETOL_NIRI_END";

#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub focused: bool,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleGameInfo {
    pub id: String,
    pub name: String,
    pub app_id: u32,
    pub installed: bool,
    pub kwin_script_default: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowRuleSetup {
    pub desktop: String,
    pub hyprland_available: bool,
    pub kwin_available: bool,
    pub niri_available: bool,
    pub dms_present: bool,
    pub hyprland_games_path: String,
    pub kwin_rules_path: String,
    pub niri_games_path: String,
    pub games: Vec<RuleGameInfo>,
    pub rules: Vec<WindowRuleConfig>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorsResult {
    pub desktop: String,
    pub monitors: Vec<MonitorInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SaveRuleResult {
    pub rule: WindowRuleConfig,
    pub path: String,
    pub script: Option<String>,
    pub message: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeleteRuleResult {
    pub desktop: String,
    pub game: String,
    pub path: String,
    pub message: String,
    pub warnings: Vec<String>,
}

struct GameMatch {
    classes: &'static [&'static str],
    titles: &'static [&'static str],
    kwin_script_default: bool,
}

fn game_match(game: &str) -> GameMatch {
    match game {
        "lmu" => GameMatch {
            classes: &["steam_app_2399420"],
            titles: &[],
            kwin_script_default: true,
        },
        "ams2" => GameMatch {
            classes: &["steam_app_1066890"],
            titles: &[],
            kwin_script_default: false,
        },
        "acevo" => GameMatch {
            classes: &["steam_app_3058630"],
            titles: &[],
            kwin_script_default: false,
        },
        "assetto" => GameMatch {
            classes: &["steam_app_244210", "acs.exe"],
            titles: &[],
            kwin_script_default: false,
        },
        "acc" => GameMatch {
            classes: &["steam_app_805550"],
            titles: &[],
            kwin_script_default: false,
        },
        "rf2" => GameMatch {
            classes: &["steam_app_365960"],
            titles: &[],
            kwin_script_default: false,
        },
        "r3e" => GameMatch {
            classes: &["gamescope", "steam_app_211500"],
            titles: &[],
            kwin_script_default: false,
        },
        "dirt2" => GameMatch {
            classes: &["steam_app_690790"],
            titles: &[],
            kwin_script_default: false,
        },
        "ets2" => GameMatch {
            classes: &[],
            titles: &["Euro Truck Simulator 2"],
            kwin_script_default: false,
        },
        "beamng" => GameMatch {
            classes: &["steam_app_284160", "beamng.drive.x64", "beamng.drive.x64.exe"],
            titles: &[],
            kwin_script_default: false,
        },
        _ => GameMatch {
            classes: &[],
            titles: &[],
            kwin_script_default: false,
        },
    }
}

/// Empareja una ventana (app-id/titulo de niri, clase/titulo de Hyprland/KDE)
/// con el simulador indicado.
pub(crate) fn window_matches_game(game: &str, app_id: &str, title: &str) -> bool {
    let Some(def) = detect::game_def(game) else {
        return false;
    };
    let descriptor = game_match(def.id);
    let app = app_id.trim();
    let title = title.trim();
    descriptor
        .classes
        .iter()
        .any(|class| class.eq_ignore_ascii_case(app))
        || descriptor
            .titles
            .iter()
            .any(|expected| expected.eq_ignore_ascii_case(title))
}

/// Empareja una ventana con cualquiera de los simuladores conocidos.
pub(crate) fn window_matches_any_game(app_id: &str, title: &str) -> bool {
    detect::GAMES
        .iter()
        .any(|def| window_matches_game(def.id, app_id, title))
}

fn normalize_desktop(desktop: &str) -> String {
    match desktop.trim().to_lowercase().as_str() {
        "kde" | "kwin" | "plasma" => "kde".to_string(),
        "hyprland" | "hypr" => "hyprland".to_string(),
        "niri" => "niri".to_string(),
        other => other.to_string(),
    }
}

pub fn storage_key(desktop: &str, game: &str) -> String {
    format!("{}:{}", normalize_desktop(desktop), game.trim().to_lowercase())
}

fn config_home() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(value));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
}

fn data_home() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("XDG_DATA_HOME") {
        return Some(PathBuf::from(value));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
}

fn hyprland_games_path() -> Option<PathBuf> {
    crate::hyprland::config_dir().map(|dir| dir.join(HYPR_GAMES_FILE))
}

fn kwin_rules_path() -> Option<PathBuf> {
    config_home().map(|dir| dir.join("kwinrulesrc"))
}

fn niri_main_config() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NIRI_CONFIG") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    config_home()
        .map(|dir| dir.join("niri/config.kdl"))
        .filter(|path| path.is_file())
}

fn niri_games_path() -> Option<PathBuf> {
    niri_main_config()
        .and_then(|path| path.parent().map(|dir| dir.join(NIRI_GAMES_FILE)))
}

fn niri_apps_path() -> Option<PathBuf> {
    niri_main_config()
        .and_then(|path| path.parent().map(|dir| dir.join(NIRI_APPS_FILE)))
}

/// Escribe las reglas que abren SimHub y CrewChief en el monitor libre de niri.
pub(crate) fn write_niri_apps(monitor: Option<&str>) -> Result<()> {
    let Some(path) = niri_apps_path() else {
        return Ok(());
    };
    let mut out = String::new();
    out.push_str("// ETOL: colocacion de SimHub y CrewChief (gestionado por ETOL; no editar)\n");
    if let Some(monitor) = monitor.map(str::trim).filter(|name| !name.is_empty()) {
        let quoted = lua_string(monitor);
        out.push_str("\nwindow-rule {\n");
        out.push_str(
            "    match app-id=r#\"(?i)^(steam_proton|simhubwpf[.]exe)$\"# title=r#\"(?i)^SimHub - \"#\n",
        );
        let _ = writeln!(out, "    open-on-output {quoted}");
        out.push_str("}\n\nwindow-rule {\n");
        out.push_str(
            "    match app-id=r#\"(?i)^(steam_proton|crewchief.*[.]exe)$\"# title=r#\"(?i)^Crew ?Chief\"#\n",
        );
        let _ = writeln!(out, "    open-on-output {quoted}");
        out.push_str("}\n");
    }
    write_if_changed(&path, &out)?;
    ensure_niri_games_include()?;
    Ok(())
}

fn dms_present() -> bool {
    crate::util::which("dms").is_some()
        || crate::hyprland::config_dir()
            .map(|dir| dir.join("dms/user.lua").is_file())
            .unwrap_or(false)
}

fn find_tool(name: &str, absolute: &[&str]) -> Option<String> {
    for path in absolute {
        if Path::new(path).is_file() {
            return Some((*path).to_string());
        }
    }
    crate::util::which(name).map(|path| path.display().to_string())
}

pub fn setup() -> Result<WindowRuleSetup> {
    let cfg = Config::load().unwrap_or_default();
    let system = crate::system::detect();
    let games = detect::GAMES
        .iter()
        .map(|def| RuleGameInfo {
            id: def.id.to_string(),
            name: def.name.to_string(),
            app_id: def.app_id,
            installed: cfg
                .games
                .get(def.id)
                .map(|game| game.installed)
                .unwrap_or(false),
            kwin_script_default: game_match(def.id).kwin_script_default,
        })
        .collect();
    let mut rules: Vec<WindowRuleConfig> = cfg.window_rules.values().cloned().collect();
    rules.sort_by(|a, b| a.desktop.cmp(&b.desktop).then_with(|| a.game.cmp(&b.game)));
    Ok(WindowRuleSetup {
        desktop: system.desktop,
        hyprland_available: crate::hyprland::available(),
        kwin_available: kwin::available(),
        niri_available: niri_main_config().is_some(),
        dms_present: dms_present(),
        hyprland_games_path: hyprland_games_path()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        kwin_rules_path: kwin_rules_path()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        niri_games_path: niri_games_path()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        games,
        rules,
    })
}

pub fn monitors(desktop: &str) -> MonitorsResult {
    let desktop = normalize_desktop(desktop);
    match detect_monitors(&desktop) {
        Ok(monitors) => MonitorsResult {
            desktop,
            monitors,
            error: None,
        },
        Err(error) => MonitorsResult {
            desktop,
            monitors: Vec::new(),
            error: Some(format!("{error:#}")),
        },
    }
}

pub fn detect_monitors(desktop: &str) -> Result<Vec<MonitorInfo>> {
    match normalize_desktop(desktop).as_str() {
        "hyprland" => {
            let tool = find_tool("hyprctl", &["/usr/bin/hyprctl", "/usr/local/bin/hyprctl"])
                .context("no se encontro hyprctl")?;
            let output = Command::new(tool)
                .args(["monitors", "-j"])
                .output()
                .context("no se pudo ejecutar hyprctl monitors")?;
            if !output.status.success() {
                bail!(
                    "hyprctl monitors fallo: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }
            parse_hyprland_monitors(&String::from_utf8_lossy(&output.stdout))
        }
        "kde" => {
            let outputs = crate::monitors::kde::read_outputs().map_err(|error| anyhow!("{error}"))?;
            monitor_infos_from_outputs(outputs, "KDE Plasma")
        }
        "niri" => {
            let outputs =
                crate::monitors::niri::read_outputs().map_err(|error| anyhow!("{error}"))?;
            monitor_infos_from_outputs(outputs, "niri")
        }
        other => bail!("escritorio no soportado: {other}"),
    }
}

fn monitor_infos_from_outputs(
    outputs: Vec<crate::monitors::Output>,
    desktop: &str,
) -> Result<Vec<MonitorInfo>> {
    let mut monitors: Vec<MonitorInfo> = outputs
        .into_iter()
        .filter(|output| output.connected && output.enabled)
        .map(|output| MonitorInfo {
            focused: output.primary,
            primary: output.primary,
            name: output.name,
            x: output.x,
            y: output.y,
            width: output.width.max(1) as u32,
            height: output.height.max(1) as u32,
            scale: output.scale,
        })
        .collect();
    if monitors.is_empty() {
        bail!("no se detectaron monitores en {desktop}");
    }
    monitors.sort_by(|a, b| {
        a.y.cmp(&b.y)
            .then_with(|| a.x.cmp(&b.x))
            .then_with(|| a.name.cmp(&b.name))
    });
    if !monitors.iter().any(|monitor| monitor.focused) {
        if let Some(first) = monitors.first_mut() {
            first.focused = true;
            first.primary = true;
        }
    }
    Ok(monitors)
}

fn parse_hyprland_monitors(text: &str) -> Result<Vec<MonitorInfo>> {
    let value: serde_json::Value =
        serde_json::from_str(text).context("respuesta JSON invalida de hyprctl")?;
    let list = value.as_array().context("hyprctl no devolvio una lista")?;
    let mut monitors = Vec::new();
    for item in list {
        let name = item
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let x = item.get("x").and_then(serde_json::Value::as_i64).unwrap_or(0) as i32;
        let y = item.get("y").and_then(serde_json::Value::as_i64).unwrap_or(0) as i32;
        let width = item.get("width").and_then(serde_json::Value::as_i64).unwrap_or(0);
        let height = item.get("height").and_then(serde_json::Value::as_i64).unwrap_or(0);
        if width <= 0 || height <= 0 {
            continue;
        }
        let scale = item
            .get("scale")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let focused = item
            .get("focused")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        monitors.push(MonitorInfo {
            name,
            x,
            y,
            width: width as u32,
            height: height as u32,
            scale,
            focused,
            primary: focused,
        });
    }
    if monitors.is_empty() {
        bail!("no se detectaron monitores en Hyprland");
    }
    monitors.sort_by(|a, b| {
        a.y.cmp(&b.y)
            .then_with(|| a.x.cmp(&b.x))
            .then_with(|| a.name.cmp(&b.name))
    });
    if !monitors.iter().any(|monitor| monitor.focused) {
        if let Some(first) = monitors.first_mut() {
            first.focused = true;
            first.primary = true;
        }
    }
    Ok(monitors)
}

fn regex_escape(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if "\\.^$|?*+()[]{}".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn class_regex(classes: &[&str]) -> String {
    let parts: Vec<String> = classes
        .iter()
        .map(|class| regex_escape(&class.to_lowercase()))
        .collect();
    format!("(?i)^({})$", parts.join("|"))
}

fn title_regex(titles: &[&str]) -> String {
    let parts: Vec<String> = titles.iter().map(|title| regex_escape(title)).collect();
    format!("(?i)^({})$", parts.join("|"))
}

fn lua_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn render_hyprland_rules(cfg: &Config) -> String {
    let mut out = String::new();
    out.push_str("-- ETOL: reglas de ventana por juego (gestionado por ETOL; no editar)\n");
    out.push_str("_etol_custom_rules = _etol_custom_rules or {}\n");
    out.push('\n');

    for (key, rule) in &cfg.window_rules {
        if rule.desktop != "hyprland" {
            continue;
        }
        let Some(def) = detect::game_def(&rule.game) else {
            continue;
        };
        let descriptor = game_match(def.id);
        let game = lua_string(&rule.game);
        let _ = writeln!(out, "-- {} ({})", def.name, key);
        out.push_str("do\n");
        let _ = writeln!(out, "    _etol_custom_rules[{}] = true", game);
        let _ = writeln!(
            out,
            "    local WIDTH, HEIGHT = {}, {}",
            rule.width, rule.height
        );
        let _ = writeln!(out, "    local X, Y = {}, {}", rule.x, rule.y);

        let match_expr = if !descriptor.classes.is_empty() {
            format!(
                "match = {{ class = {} }}",
                lua_string(&class_regex(descriptor.classes))
            )
        } else {
            format!(
                "match = {{ title = {} }}",
                lua_string(&title_regex(descriptor.titles))
            )
        };
        let _ = writeln!(
            out,
            "    hl.window_rule({{\n        name = {},\n        {},\n        float = true,\n        size = WIDTH .. \" \" .. HEIGHT,",
            lua_string(&format!("etol-rule-{}", def.id)),
            match_expr
        );
        if rule.borderless {
            out.push_str("        decorate = false,\n");
        }
        if rule.suppress_fullscreen {
            out.push_str("        fullscreen_state = \"0 0\",\n");
            out.push_str("        suppress_event = \"fullscreen x11configurerequest\",\n");
        }
        out.push_str("    })\n\n");

        out.push_str("    local function matches_window(w)\n");
        out.push_str("        if w == nil then\n            return false\n        end\n");
        if !descriptor.classes.is_empty() {
            out.push_str("        local class = string.lower(w.class or \"\")\n");
            let mut condition = Vec::new();
            for class in descriptor.classes {
                condition.push(format!(
                    "class == {}",
                    lua_string(&class.to_lowercase())
                ));
            }
            let _ = writeln!(out, "        if {} then\n            return true\n        end", condition.join(" or "));
        }
        if !descriptor.titles.is_empty() {
            out.push_str("        local title = w.title or \"\"\n");
            out.push_str("        local initial_title = w.initial_title or \"\"\n");
            let mut condition = Vec::new();
            for title in descriptor.titles {
                condition.push(format!("title == {}", lua_string(title)));
                condition.push(format!("initial_title == {}", lua_string(title)));
            }
            let _ = writeln!(out, "        if {} then\n            return true\n        end", condition.join(" or "));
        }
        out.push_str("        return false\n    end\n\n");

        if rule.hide_dms_bars {
            out.push_str(
                "    local function shell_bars(show)\n\
                 \x20       local barAction = show and \"reveal\" or \"hide\"\n\
                 \x20       local dockAction = show and \"revealFor\" or \"hideFor\"\n\
                 \x20       hl.exec_cmd(\"dms ipc call bar \" .. barAction .. \" id default\")\n\
                 \x20       hl.exec_cmd(\"dms ipc call dock \" .. dockAction .. \" dock\")\n\
                 \x20   end\n\n",
            );
        } else {
            out.push_str("    local function shell_bars(show)\n    end\n\n");
        }

        out.push_str(
            "    local function apply_geometry(addr)\n\
             \x20       if hl.get_window(addr) == nil then\n\
             \x20           return\n\
             \x20       end\n\
             \x20       hl.dispatch(hl.dsp.window.resize({ window = addr, x = WIDTH, y = HEIGHT, relative = false }))\n\
             \x20       hl.dispatch(hl.dsp.window.move({ window = addr, x = X, y = Y, relative = false }))\n\
             \x20   end\n\n\
             \x20   local function schedule_geometry(addr)\n\
             \x20       for _, delay in ipairs({ 300, 1200, 2500, 5000 }) do\n\
             \x20           hl.timer(function()\n\
             \x20               apply_geometry(addr)\n\
             \x20           end, { timeout = delay, type = \"oneshot\" })\n\
             \x20       end\n\
             \x20   end\n\n\
             \x20   hl.on(\"window.open\", function(w)\n\
             \x20       if not matches_window(w) then\n\
             \x20           return\n\
             \x20       end\n\
             \x20       shell_bars(false)\n\
             \x20       schedule_geometry(\"address:\" .. w.address)\n\
             \x20   end)\n\n\
             \x20   hl.on(\"window.close\", function(w)\n\
             \x20       if matches_window(w) then\n\
             \x20           shell_bars(true)\n\
             \x20       end\n\
             \x20   end)\n\n\
             \x20   hl.on(\"config.reloaded\", function()\n\
             \x20       for _, w in ipairs(hl.get_windows()) do\n\
             \x20           if matches_window(w) then\n\
             \x20               shell_bars(false)\n\
             \x20               schedule_geometry(\"address:\" .. w.address)\n\
             \x20           end\n\
             \x20       end\n\
             \x20   end)\n",
        );
        out.push_str("end\n\n");
    }
    out
}

fn niri_simulator_matches() -> (String, String) {
    let mut classes: Vec<String> = Vec::new();
    let mut titles: Vec<String> = Vec::new();
    for def in detect::GAMES {
        let descriptor = game_match(def.id);
        for class in descriptor.classes {
            let escaped = regex_escape(&class.to_lowercase());
            if !classes.contains(&escaped) {
                classes.push(escaped);
            }
        }
        for title in descriptor.titles {
            let escaped = regex_escape(title);
            if !titles.contains(&escaped) {
                titles.push(escaped);
            }
        }
    }
    (
        format!("(?i)^({})$", classes.join("|")),
        format!("(?i)^({})$", titles.join("|")),
    )
}

fn render_niri_rules(cfg: &Config) -> String {
    let mut out = String::new();
    out.push_str("// ETOL: reglas de ventana por juego (gestionado por ETOL; no editar)\n");
    out.push_str("// La barra superior de niri es una superficie layer-shell del shell y no\n");
    out.push_str("// se puede ocultar desde una regla de ventana. Configura su auto-ocultado\n");
    out.push_str("// en tu shell (por ejemplo, en DMS).\n\n");

    let (class_pattern, title_pattern) = niri_simulator_matches();
    out.push_str("// Regla universal: quita borde/focus ring y esquinas redondeadas a los simuladores.\n");
    out.push_str("window-rule {\n");
    if !class_pattern.ends_with("^()$") {
        let _ = writeln!(out, "    match app-id=r#\"{}\"#", class_pattern);
    }
    if !title_pattern.ends_with("^()$") {
        let _ = writeln!(out, "    match title=r#\"{}\"#", title_pattern);
    }
    out.push_str("    draw-border-with-background false\n");
    out.push_str("    geometry-corner-radius 0\n");
    out.push_str("    clip-to-geometry true\n");
    out.push_str("    focus-ring {\n        off\n    }\n");
    out.push_str("    border {\n        off\n    }\n");
    out.push_str("}\n\n");

    for (key, rule) in &cfg.window_rules {
        if rule.desktop != "niri" {
            continue;
        }
        let Some(def) = detect::game_def(&rule.game) else {
            continue;
        };
        let selected: Vec<&str> = rule
            .monitors
            .iter()
            .map(|monitor| monitor.trim())
            .filter(|monitor| !monitor.is_empty())
            .collect();
        let single_monitor = (selected.len() == 1).then_some(selected[0]);
        let descriptor = game_match(def.id);
        let _ = writeln!(out, "// {} ({})", def.name, key);
        out.push_str("window-rule {\n");
        if !descriptor.classes.is_empty() {
            let _ = writeln!(
                out,
                "    match app-id=r#\"{}\"#",
                class_regex(descriptor.classes)
            );
        }
        if !descriptor.titles.is_empty() {
            let _ = writeln!(
                out,
                "    match title=r#\"{}\"#",
                title_regex(descriptor.titles)
            );
        }
        if let Some(monitor) = single_monitor {
            let _ = writeln!(out, "    open-on-output {}", lua_string(monitor));
        }
        out.push_str("    open-floating false\n");
        out.push_str("    open-maximized true\n");
        if rule.suppress_fullscreen {
            out.push_str("    open-fullscreen false\n");
        }
        out.push_str("}\n\n");
    }
    out
}

fn niri_include_block() -> String {
    format!(
        "{NIRI_GAMES_BEGIN}\ninclude optional=true \"{NIRI_GAMES_FILE}\"\ninclude optional=true \"{NIRI_APPS_FILE}\"\n{NIRI_GAMES_END}\n"
    )
}

fn has_niri_include(text: &str, file: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with("//") {
            return false;
        }
        line.starts_with("include") && line.contains(file)
    })
}

fn has_niri_games_include(text: &str) -> bool {
    has_niri_include(text, NIRI_GAMES_FILE)
}

fn update_niri_include(text: &str) -> String {
    let block = niri_include_block();
    if let (Some(start), Some(rel_end)) = (
        text.find(NIRI_GAMES_BEGIN),
        text.find(NIRI_GAMES_BEGIN)
            .and_then(|start| text[start..].find(NIRI_GAMES_END)),
    ) {
        let mut end = start + rel_end + NIRI_GAMES_END.len();
        if text[end..].starts_with('\n') {
            end += 1;
        }
        return format!("{}{}{}", &text[..start], block, &text[end..]);
    }
    if has_niri_games_include(text) && has_niri_include(text, NIRI_APPS_FILE) {
        return text.to_string();
    }
    if has_niri_games_include(text) || has_niri_include(text, NIRI_APPS_FILE) {
        let mut updated = text.to_string();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        if !has_niri_games_include(text) {
            updated.push_str(&format!("include optional=true \"{NIRI_GAMES_FILE}\"\n"));
        }
        if !has_niri_include(text, NIRI_APPS_FILE) {
            updated.push_str(&format!("include optional=true \"{NIRI_APPS_FILE}\"\n"));
        }
        return updated;
    }
    let mut updated = text.to_string();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    if !updated.trim().is_empty() {
        updated.push('\n');
    }
    updated.push_str(&block);
    updated
}

fn ensure_niri_games_include() -> Result<()> {
    let main = niri_main_config()
        .context("no se encontro ~/.config/niri/config.kdl (o NIRI_CONFIG)")?;
    let text = std::fs::read_to_string(&main)
        .with_context(|| format!("no se pudo leer {}", main.display()))?;
    let updated = update_niri_include(&text);
    if updated != text {
        std::fs::write(&main, updated)
            .with_context(|| format!("no se pudo escribir {}", main.display()))?;
    }
    Ok(())
}

fn apply_niri(cfg: &Config) -> Result<PathBuf> {
    let path = niri_games_path().context("no se pudo resolver la configuracion de niri")?;
    write_if_changed(&path, &render_niri_rules(cfg))?;
    ensure_niri_games_include()?;
    Ok(path)
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("no se pudo crear {}", parent.display()))?;
    }
    std::fs::write(path, content)
        .with_context(|| format!("no se pudo escribir {}", path.display()))
}

fn has_require_line(text: &str, module: &str) -> bool {
    let compact = format!("require(\"{module}\")");
    text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with("--") {
            return false;
        }
        line.replace(' ', "").replace('\'', "\"") == compact
    })
}

fn games_block() -> String {
    format!(
        "{HYPR_GAMES_BEGIN}\n-- Reglas de ventana por juego de ETOL (gestionado por ETOL; no editar)\nrequire(\"{}\")\n{HYPR_GAMES_END}\n",
        HYPR_GAMES_FILE.trim_end_matches(".lua")
    )
}

fn ensure_hyprland_games_include() -> Result<()> {
    let main = crate::hyprland::main_config()
        .context("no se encontro hyprland.lua (Hyprland 0.55+ con configuracion Lua)")?;
    let text = std::fs::read_to_string(&main)
        .with_context(|| format!("no se pudo leer {}", main.display()))?;
    let block = games_block();
    let updated = if let (Some(start), Some(rel_end)) = (
        text.find(HYPR_GAMES_BEGIN),
        text.find(HYPR_GAMES_BEGIN)
            .and_then(|start| text[start..].find(HYPR_GAMES_END)),
    ) {
        let end = start + rel_end + HYPR_GAMES_END.len();
        let mut end = end;
        if text[end..].starts_with('\n') {
            end += 1;
        }
        format!("{}{}{}", &text[..start], block, &text[end..])
    } else if has_require_line(&text, "etol-games") {
        return Ok(());
    } else if let Some(pos) = text.find("-- ETOL_BEGIN") {
        format!("{}{}\n{}", &text[..pos], block, &text[pos..])
    } else {
        let mut updated = text.clone();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        if !updated.trim().is_empty() {
            updated.push('\n');
        }
        updated.push_str(&block);
        updated
    };
    if updated != text {
        std::fs::write(&main, updated)
            .with_context(|| format!("no se pudo escribir {}", main.display()))?;
    }
    Ok(())
}

fn apply_hyprland(cfg: &Config) -> Result<PathBuf> {
    let path = hyprland_games_path().context("no se pudo resolver la config de Hyprland")?;
    write_if_changed(&path, &render_hyprland_rules(cfg))?;
    ensure_hyprland_games_include()?;
    Ok(path)
}

fn kwin_rule_id(desktop: &str, game: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in format!("etol-window-rule:{desktop}:{game}").bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!(
        "e701a110-0002-4000-8000-{:012x}",
        hash & 0xffff_ffff_ffff
    )
}

fn set_optional(file: &str, group: &str, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => kwin::set_value(file, group, key, value),
        None => kwin::delete_value(file, group, key),
    }
}

fn ensure_kwin_order(rule_id: &str) -> Result<()> {
    let current = kwin::get_value("kwinrulesrc", "General", "Order").unwrap_or_default();
    if current
        .split(',')
        .any(|item| item.trim() == rule_id)
    {
        return Ok(());
    }
    let value = if current.trim().is_empty() {
        rule_id.to_string()
    } else {
        format!("{current},{rule_id}")
    };
    kwin::set_value("kwinrulesrc", "General", "Order", &value)
}

fn remove_kwin_order_id(current: &str, rule_id: &str) -> String {
    current
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty() && *item != rule_id)
        .collect::<Vec<_>>()
        .join(",")
}

fn kwin_script_id(game: &str) -> String {
    format!("etol-window-{}", game.trim().to_lowercase())
}

fn render_kwin_script(rule: &WindowRuleConfig, def: &GameDef, descriptor: &GameMatch) -> String {
    let classes: Vec<String> = descriptor
        .classes
        .iter()
        .map(|class| lua_js_string(&class.to_lowercase()))
        .collect();
    let titles: Vec<String> = descriptor
        .titles
        .iter()
        .map(|title| lua_js_string(title))
        .collect();
    format!(
        r#"/*
 * ETOL window rule: {name}
 * Generado por ETOL. Mantiene la ventana en la region y sin pantalla completa.
 */
var ETOL_TARGET_CLASSES = [{classes}];
var ETOL_TARGET_TITLES = [{titles}];
var TARGET_X = {x};
var TARGET_Y = {y};
var TARGET_W = {width};
var TARGET_H = {height};
var REQUIRE_BORDERLESS = {borderless};
var REQUIRE_WINDOWED = {windowed};

function matchesWindow(window) {{
    try {{
        var resourceClass = String(window.resourceClass || "").toLowerCase();
        for (var i = 0; i < ETOL_TARGET_CLASSES.length; i++) {{
            if (resourceClass === ETOL_TARGET_CLASSES[i]) {{
                return true;
            }}
        }}
        var caption = String(window.caption || "");
        for (var j = 0; j < ETOL_TARGET_TITLES.length; j++) {{
            if (caption === ETOL_TARGET_TITLES[j]) {{
                return true;
            }}
        }}
    }} catch (e) {{
        return false;
    }}
    return false;
}}

function enforce(window, reason) {{
    if (!matchesWindow(window)) {{
        return;
    }}
    try {{
        var geometry = window.frameGeometry;
        var geometryDiffers = geometry.x !== TARGET_X
            || geometry.y !== TARGET_Y
            || geometry.width !== TARGET_W
            || geometry.height !== TARGET_H;
        var fullscreenBad = REQUIRE_WINDOWED && window.fullScreen;
        var borderBad = REQUIRE_BORDERLESS && !window.noBorder;

        if (!fullscreenBad && !borderBad && !geometryDiffers) {{
            return;
        }}

        console.info("ETOL-WINDOW-RULE " + reason
            + " fullscreen=" + window.fullScreen
            + " noborder=" + window.noBorder
            + " geometry=" + geometry.x + "," + geometry.y
            + " " + geometry.width + "x" + geometry.height);

        if (fullscreenBad) {{
            // En Wayland salir de pantalla completa es asincrono. Hay que
            // esperar a fullscreenChanged antes de fijar la geometria; si se
            // hace en el mismo paso, KWin puede conservar la posicion antigua.
            window.fullScreen = false;
            return;
        }}
        if (borderBad) {{
            window.noBorder = true;
        }}
        if (geometryDiffers) {{
            geometry.x = TARGET_X;
            geometry.y = TARGET_Y;
            geometry.width = TARGET_W;
            geometry.height = TARGET_H;
            window.frameGeometry = geometry;
        }}
    }} catch (e) {{
        console.info("ETOL-WINDOW-RULE error: " + e);
    }}
}}

function setup(window) {{
    if (!matchesWindow(window)) {{
        return;
    }}
    window.fullScreenChanged.connect(function () {{
        enforce(window, "fullscreenChanged");
    }});
    window.frameGeometryChanged.connect(function () {{
        enforce(window, "geometryChanged");
    }});
    window.captionChanged.connect(function () {{
        enforce(window, "captionChanged");
    }});
    enforce(window, "windowAdded");
}}

workspace.windowAdded.connect(setup);
workspace.windowList().forEach(setup);
"#,
        name = def.name,
        classes = classes.join(", "),
        titles = titles.join(", "),
        x = rule.x,
        y = rule.y,
        width = rule.width,
        height = rule.height,
        borderless = if rule.borderless { "true" } else { "false" },
        windowed = if rule.suppress_fullscreen { "true" } else { "false" },
    )
}

fn lua_js_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn install_kwin_script(
    rule: &WindowRuleConfig,
    def: &GameDef,
    descriptor: &GameMatch,
    warnings: &mut Vec<String>,
) -> Result<PathBuf> {
    let data = data_home().context("no se pudo resolver ~/.local/share")?;
    let id = kwin_script_id(&rule.game);
    let dir = data.join("kwin/scripts").join(&id);
    let main_js = dir.join("contents/code/main.js");
    let metadata_path = dir.join("metadata.json");
    let metadata = serde_json::json!({
        "KPackageStructure": "KWin/Script",
        "KPlugin": {
            "Id": id,
            "Name": format!("ETOL: {}", def.name),
            "Description": format!("Mantiene {} en la region configurada por ETOL", def.name),
            "Icon": "preferences-system-windows-script-test",
            "License": "MIT",
            "Version": "1.0",
            "Authors": [{"Name": "ETOL"}],
        },
        "X-Plasma-API": "javascript",
    });
    let metadata_text = serde_json::to_string_pretty(&metadata)? + "\n";
    write_if_changed(&metadata_path, &metadata_text)?;
    write_if_changed(&main_js, &render_kwin_script(rule, def, descriptor))?;

    kwin::set_value("kwinrc", "Plugins", &format!("{id}Enabled"), "true")?;
    if kwin::available() {
        let _ = kwin::qdbus(&["org.kde.KWin", "/Scripting", "unloadScript", &id]);
        if let Err(error) = kwin::qdbus(&["org.kde.KWin", "/Scripting", "start"]) {
            warnings.push(format!(
                "el script de KWin se instalo, pero KWin no lo recargo en caliente: {error:#}"
            ));
        }
    }
    Ok(main_js)
}

fn disable_kwin_script(game: &str) -> Result<()> {
    let id = kwin_script_id(game);
    let data = data_home().context("no se pudo resolver ~/.local/share")?;
    let dir = data.join("kwin/scripts").join(&id);
    if dir.exists() {
        kwin::set_value("kwinrc", "Plugins", &format!("{id}Enabled"), "false")?;
        if kwin::available() {
            let _ = kwin::qdbus(&["org.kde.KWin", "/Scripting", "unloadScript", &id]);
        }
    }
    Ok(())
}

fn apply_kde_rule(
    rule: &WindowRuleConfig,
    def: &GameDef,
    warnings: &mut Vec<String>,
) -> Result<(String, Option<String>)> {
    let descriptor = game_match(def.id);
    let id = kwin_rule_id(&rule.desktop, &rule.game);
    let description = format!(
        "ETOL: {} ({}x{} en {},{}; {})",
        def.name,
        rule.width,
        rule.height,
        rule.x,
        rule.y,
        if rule.desktop == "kde" { "KDE" } else { "Hyprland" }
    );
    kwin::set_value("kwinrulesrc", &id, "Description", &description)?;
    kwin::set_value("kwinrulesrc", &id, kwin::ENABLED_KEY, "true")?;
    kwin::remove_legacy_enabled(&id);

    if !descriptor.classes.is_empty() {
        kwin::set_value("kwinrulesrc", &id, "wmclass", &class_regex(descriptor.classes))?;
        kwin::set_value("kwinrulesrc", &id, "wmclassmatch", "3")?;
        kwin::set_value("kwinrulesrc", &id, "wmclasscomplete", "false")?;
        kwin::delete_value("kwinrulesrc", &id, "title")?;
        kwin::delete_value("kwinrulesrc", &id, "titlematch")?;
    } else {
        kwin::set_value("kwinrulesrc", &id, "title", &title_regex(descriptor.titles))?;
        kwin::set_value("kwinrulesrc", &id, "titlematch", "3")?;
        kwin::delete_value("kwinrulesrc", &id, "wmclass")?;
        kwin::delete_value("kwinrulesrc", &id, "wmclassmatch")?;
        kwin::delete_value("kwinrulesrc", &id, "wmclasscomplete")?;
    }

    let position = format!("{},{}", rule.x, rule.y);
    let size = format!("{},{}", rule.width, rule.height);
    kwin::set_value("kwinrulesrc", &id, "position", &position)?;
    kwin::set_value("kwinrulesrc", &id, "positionrule", "2")?;
    kwin::set_value("kwinrulesrc", &id, "size", &size)?;
    kwin::set_value("kwinrulesrc", &id, "sizerule", "2")?;
    kwin::set_value("kwinrulesrc", &id, "minsize", &size)?;
    kwin::set_value("kwinrulesrc", &id, "minsizerule", "2")?;

    set_optional(
        "kwinrulesrc",
        &id,
        "decorationpolicy",
        rule.borderless.then_some("none"),
    )?;
    set_optional(
        "kwinrulesrc",
        &id,
        "decorationpolicyrule",
        // 2 = Force (1 es DontAffect y no aplica la regla).
        rule.borderless.then_some("2"),
    )?;
    set_optional(
        "kwinrulesrc",
        &id,
        "fullscreen",
        rule.suppress_fullscreen.then_some("false"),
    )?;
    set_optional(
        "kwinrulesrc",
        &id,
        "fullscreenrule",
        // 2 = Force: evita que el juego abra en pantalla completa antes de
        // que el script pueda colocar la ventana en la region configurada.
        rule.suppress_fullscreen.then_some("2"),
    )?;
    ensure_kwin_order(&id)?;

    let script = if rule.kwin_script {
        Some(install_kwin_script(rule, def, &descriptor, warnings)?)
    } else {
        disable_kwin_script(&rule.game)?;
        None
    };

    if kwin::available() {
        let _ = kwin::qdbus(&["org.kde.KWin", "/KWin", "reconfigure"]);
    }

    let path = kwin_rules_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "kwinrulesrc".to_string());
    Ok((
        path,
        script.map(|path| path.display().to_string()),
    ))
}

/// Guarda una regla y la aplica al escritorio indicado.
pub fn save_rule(mut rule: WindowRuleConfig) -> Result<SaveRuleResult> {
    let def = detect::game_def(&rule.game)
        .with_context(|| format!("simulador desconocido: {}", rule.game))?;
    rule.game = def.id.to_string();
    rule.desktop = normalize_desktop(&rule.desktop);
    if rule.desktop != "hyprland" && rule.desktop != "kde" && rule.desktop != "niri" {
        bail!("escritorio no soportado: {}", rule.desktop);
    }
    if rule.desktop != "niri" && (rule.width == 0 || rule.height == 0) {
        bail!("la region debe tener ancho y alto mayores que cero");
    }
    if rule.width > 32768 || rule.height > 32768 {
        bail!("la region es demasiado grande");
    }
    rule.monitors.retain(|name| !name.trim().is_empty());

    let mut cfg = Config::load()?;
    let key = storage_key(&rule.desktop, &rule.game);
    cfg.window_rules.insert(key, rule.clone());
    cfg.save()?;

    let mut warnings = Vec::new();
    let (path, script) = match rule.desktop.as_str() {
        "hyprland" => {
            let path = apply_hyprland(&cfg)?;
            (path.display().to_string(), None)
        }
        "kde" => apply_kde_rule(&rule, def, &mut warnings)?,
        "niri" => {
            let path = apply_niri(&cfg)?;
            (path.display().to_string(), None)
        }
        _ => unreachable!(),
    };

    crate::logs::info(
        "reglas",
        format!(
            "{} -> {} ({} {}x{} en {},{}; script={})",
            def.id,
            path,
            rule.desktop,
            rule.width,
            rule.height,
            rule.x,
            rule.y,
            script.is_some()
        ),
    );

    let message = format!(
        "Regla de {} creada para {} en {}",
        def.name, rule.desktop, path
    );
    Ok(SaveRuleResult {
        rule,
        path,
        script,
        message,
        warnings,
    })
}

fn remove_kwin_order_rule(rule_id: &str) -> Result<()> {
    let current = kwin::get_value("kwinrulesrc", "General", "Order").unwrap_or_default();
    let updated = remove_kwin_order_id(&current, rule_id);
    if updated != current {
        kwin::set_value("kwinrulesrc", "General", "Order", &updated)?;
    }
    Ok(())
}

fn remove_kde_rule(rule: &WindowRuleConfig) -> Result<()> {
    let id = kwin_rule_id(&rule.desktop, &rule.game);
    for key in [
        "Description",
        kwin::ENABLED_KEY,
        kwin::LEGACY_ENABLED_KEY,
        "wmclass",
        "wmclassmatch",
        "wmclasscomplete",
        "title",
        "titlematch",
        "position",
        "positionrule",
        "size",
        "sizerule",
        "minsize",
        "minsizerule",
        "decorationpolicy",
        "decorationpolicyrule",
        "fullscreen",
        "fullscreenrule",
    ] {
        if kwin::get_value("kwinrulesrc", &id, key).is_some() {
            let _ = kwin::delete_value("kwinrulesrc", &id, key);
        }
    }
    remove_kwin_order_rule(&id)?;

    let script_id = kwin_script_id(&rule.game);
    let data = data_home().context("no se pudo resolver ~/.local/share")?;
    let script_dir = data.join("kwin/scripts").join(&script_id);
    if script_dir.exists() {
        kwin::set_value("kwinrc", "Plugins", &format!("{script_id}Enabled"), "false")?;
        if kwin::available() {
            let _ = kwin::qdbus(&["org.kde.KWin", "/Scripting", "unloadScript", &script_id]);
        }
        std::fs::remove_dir_all(&script_dir)
            .with_context(|| format!("no se pudo borrar {}", script_dir.display()))?;
    }
    if kwin::available() {
        let _ = kwin::reconfigure();
    }
    Ok(())
}

/// Elimina una regla guardada y limpia su integracion en el escritorio.
pub fn delete_rule(desktop: &str, game: &str) -> Result<DeleteRuleResult> {
    let desktop = normalize_desktop(desktop);
    if desktop != "hyprland" && desktop != "kde" && desktop != "niri" {
        bail!("escritorio no soportado: {desktop}");
    }
    let def = detect::game_def(game)
        .with_context(|| format!("simulador desconocido: {game}"))?;
    let mut cfg = Config::load()?;
    let key = storage_key(&desktop, def.id);
    let Some(rule) = cfg.window_rules.remove(&key) else {
        bail!(
            "no hay una regla guardada para {} en {}",
            def.name,
            desktop
        );
    };
    cfg.save()?;

    let path = match desktop.as_str() {
        "hyprland" => {
            let path = apply_hyprland(&cfg)?;
            path.display().to_string()
        }
        "kde" => {
            remove_kde_rule(&rule)?;
            kwin_rules_path()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "kwinrulesrc".to_string())
        }
        "niri" => {
            let path = apply_niri(&cfg)?;
            path.display().to_string()
        }
        _ => unreachable!(),
    };

    crate::logs::info(
        "reglas",
        format!("{} eliminada para {} ({})", def.id, desktop, path),
    );
    let message = format!("Regla de {} eliminada en {}", def.name, desktop);
    Ok(DeleteRuleResult {
        desktop,
        game: def.id.to_string(),
        path,
        message,
        warnings: Vec::new(),
    })
}

/// Al arrancar ETOL, vuelve a escribir el fragmento de Hyprland si hay reglas
/// guardadas (por si el usuario rehizo su `hyprland.lua` o el fichero desaparecio).
pub fn sync_saved(cfg: &Config) {
    if cfg
        .window_rules
        .values()
        .any(|rule| rule.desktop == "hyprland")
    {
        if let Err(error) = apply_hyprland(cfg) {
            crate::logs::warn(
                "reglas",
                format!("no se pudieron sincronizar las reglas de Hyprland: {error:#}"),
            );
        }
    }
    if cfg
        .window_rules
        .values()
        .any(|rule| rule.desktop == "niri")
    {
        if let Err(error) = apply_niri(cfg) {
            crate::logs::warn(
                "reglas",
                format!("no se pudieron sincronizar las reglas de niri: {error:#}"),
            );
        }
    }
    // Reescribe las reglas de KDE guardadas para actualizar reglas KWin y
    // scripts (por ejemplo, tras actualizar ETOL).
    for rule in cfg
        .window_rules
        .values()
        .filter(|rule| rule.desktop == "kde")
    {
        let Some(def) = detect::game_def(&rule.game) else {
            continue;
        };
        let mut warnings = Vec::new();
        if let Err(error) = apply_kde_rule(rule, def, &mut warnings) {
            crate::logs::warn(
                "reglas",
                format!("no se pudo sincronizar la regla de {} en KDE: {error:#}", def.id),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_monitors() {
        let monitors = parse_hyprland_monitors(
            r#"[
                {"name":"DP-2","x":2560,"y":1080,"width":2560,"height":1440,"scale":1.0,"focused":true},
                {"name":"HDMI-A-1","x":1718,"y":0,"width":1920,"height":1080,"scale":1.0,"focused":false}
            ]"#,
        )
        .unwrap();
        assert_eq!(monitors.len(), 2);
        assert_eq!(monitors[0].name, "HDMI-A-1");
        assert!(monitors.iter().any(|m| m.name == "DP-2" && m.focused));
    }

    #[test]
    fn builds_rule_monitors_from_enabled_outputs() {
        let output = |name: &str, enabled: bool, priority: i64| crate::monitors::Output {
            uuid: name.to_string(),
            name: name.to_string(),
            selector: name.to_string(),
            connected: true,
            enabled,
            priority,
            x: 0,
            y: 1080,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: priority == 1,
        };
        let monitors = monitor_infos_from_outputs(
            vec![
                output("DP-1", true, 1),
                output("DP-2", false, 2),
                output("DP-3", true, 3),
            ],
            "KDE Plasma",
        )
        .unwrap();
        assert_eq!(monitors.len(), 2);
        assert_eq!(monitors[0].name, "DP-1");
        assert!(monitors[0].primary);
        assert_eq!(monitors[1].name, "DP-3");
    }

    #[test]
    fn removes_id_from_kwin_order() {
        let current = "a,b,c";
        assert_eq!(remove_kwin_order_id(current, "b"), "a,c");
        assert_eq!(remove_kwin_order_id(current, "z"), "a,b,c");
        assert_eq!(remove_kwin_order_id("", "a"), "");
    }

    #[test]
    fn deterministic_kwin_rule_id() {
        let a = kwin_rule_id("kde", "lmu");
        let b = kwin_rule_id("kde", "lmu");
        let c = kwin_rule_id("kde", "acc");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 36);
    }

    #[test]
    fn renders_hyprland_game_rule_block() {
        let mut cfg = Config::default();
        cfg.window_rules.insert(
            "hyprland:lmu".to_string(),
            WindowRuleConfig {
                game: "lmu".to_string(),
                desktop: "hyprland".to_string(),
                monitors: vec!["DP-1".into(), "DP-2".into(), "DP-3".into()],
                x: 0,
                y: 1080,
                width: 7680,
                height: 1440,
                borderless: true,
                suppress_fullscreen: true,
                hide_dms_bars: true,
                kwin_script: false,
            },
        );
        let text = render_hyprland_rules(&cfg);
        assert!(text.contains("etol-rule-lmu"));
        assert!(text.contains("steam_app_2399420"));
        assert!(text.contains("_etol_custom_rules[\"lmu\"] = true"));
        assert!(text.contains("dms ipc call bar"));
        assert!(text.contains("window.open"));
    }

    #[test]
    fn renders_niri_game_rule_block() {
        let mut cfg = Config::default();
        cfg.window_rules.insert(
            "niri:lmu".to_string(),
            WindowRuleConfig {
                game: "lmu".to_string(),
                desktop: "niri".to_string(),
                monitors: vec!["DP-2".into()],
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
                borderless: true,
                suppress_fullscreen: true,
                hide_dms_bars: false,
                kwin_script: false,
            },
        );
        let text = render_niri_rules(&cfg);
        assert!(text.contains("window-rule {"));
        assert!(text.contains("match app-id=r#\"(?i)^("));
        assert!(text.contains("steam_app_2399420"));
        assert!(text.contains("steam_app_1066890"));
        assert!(text.contains("Euro Truck Simulator 2"));
        assert!(text.contains("draw-border-with-background false"));
        assert!(text.contains("geometry-corner-radius 0"));
        assert!(text.contains("focus-ring {\n        off"));
        assert!(text.contains("border {\n        off"));
        assert!(text.contains("open-on-output \"DP-2\""));
        assert!(text.contains("open-floating false"));
        assert!(text.contains("open-maximized true"));
        assert!(text.contains("open-fullscreen false"));
        assert!(text.contains("layer-shell"));
        assert!(!text.contains("dms ipc call"));
    }

    #[test]
    fn niri_include_is_added_once_and_updated_in_place() {
        let base = "layout {\n    gaps 4\n}\n";
        let once = update_niri_include(base);
        assert!(once.contains("include optional=true \"etol-games.kdl\""));
        assert_eq!(update_niri_include(&once), once);
        let manual = "include \"etol-games.kdl\"\nlayout {\n}\n";
        let with_apps = update_niri_include(manual);
        assert!(with_apps.contains("include \"etol-games.kdl\""));
        assert!(with_apps.contains("include optional=true \"etol-apps.kdl\""));
        assert_eq!(update_niri_include(&with_apps), with_apps);
        let edited = once.replace(
            "include optional=true \"etol-games.kdl\"",
            "include \"old.kdl\"",
        );
        let fixed = update_niri_include(&edited);
        assert!(fixed.contains("include optional=true \"etol-games.kdl\""));
        assert!(fixed.contains("include optional=true \"etol-apps.kdl\""));
        assert!(!fixed.contains("old.kdl"));
    }

    #[test]
    fn renders_kwin_script_for_game() {
        let def = detect::game_def("lmu").unwrap();
        let descriptor = game_match("lmu");
        let rule = WindowRuleConfig {
            game: "lmu".to_string(),
            desktop: "kde".to_string(),
            x: 0,
            y: 1080,
            width: 7680,
            height: 1440,
            borderless: true,
            suppress_fullscreen: true,
            kwin_script: true,
            ..Default::default()
        };
        let js = render_kwin_script(&rule, def, &descriptor);
        assert!(js.contains("steam_app_2399420"));
        assert!(js.contains("TARGET_W = 7680"));
        assert!(js.contains("window.frameGeometry"));
    }
}
