//! Integracion con Hyprland mediante su configuracion Lua (0.55+).
//!
//! ETOL escribe un fragmento `~/.config/hypr/etol.lua` y lo carga desde
//! `hyprland.lua`. El fragmento:
//!
//! - abre ETOL, SimHub y CrewChief como ventanas flotantes normales, para que
//!   se puedan mover entre monitores y traer al frente desde la barra o el
//!   selector de ventanas;
//! - fija los dashboards de SimHub (titulo `... (WPF Renderer)`) como flotantes
//!   anclados, de modo que Hyprland los dibuja siempre por encima del juego;
//! - al enfocar el simulador lo sube por encima de esas ventanas flotantes, de
//!   modo que el juego las tapa hasta que se vuelven a llamar;
//! - al pulsar la bandeja de ETOL (o al enfocar una de esas ventanas) las trae
//!   al frente con `_etol_reveal_apps`, sin moverlas de su workspace/monitor.
//!
//! Hyprland vigila los ficheros cargados con `require`, asi que los cambios se
//! aplican solos al activar/desactivar la opcion o al salir de ETOL.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FRAGMENT_NAME: &str = "etol.lua";
const INCLUDE_BEGIN: &str = "-- ETOL_BEGIN";
const INCLUDE_END: &str = "-- ETOL_END";
const ACTIVE_MARKER: &str = "-- ETOL: reglas de ventana activas";
const DISABLED_MARKER: &str = "-- ETOL: reglas de ventana desactivadas";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No hay una sesion Hyprland viva.
    Unavailable,
    /// Hyprland usa hyprland.conf (hyprlang) o falta su configuracion Lua.
    Unsupported,
    /// La configuracion de Hyprland aun no carga el fragmento de ETOL.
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

fn hyprctl() -> Option<String> {
    for path in ["/usr/bin/hyprctl", "/usr/local/bin/hyprctl"] {
        if Path::new(path).is_file() {
            return Some(path.to_string());
        }
    }
    which("hyprctl")
}

/// Hay una sesion Hyprland viva a la que aplicar las reglas.
pub fn available() -> bool {
    let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();
    if signature.trim().is_empty() {
        return false;
    }
    let Some(tool) = hyprctl() else {
        return false;
    };
    Command::new(tool)
        .args(["-j", "version"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("ETOL_HYPR_CONFIG_DIR") {
        return Some(PathBuf::from(value));
    }
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(value).join("hypr"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/hypr"))
}

pub(crate) fn main_config() -> Option<PathBuf> {
    let dir = config_dir()?;
    let lua = dir.join("hyprland.lua");
    lua.is_file().then_some(lua)
}

fn fragment_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(FRAGMENT_NAME))
}

pub(crate) fn eval(code: &str) -> Result<()> {
    let tool = hyprctl().context("no se encontro hyprctl")?;
    let output = Command::new(tool)
        .args(["eval", code])
        .output()
        .context("no se pudo ejecutar hyprctl eval")?;
    if !output.status.success() {
        bail!(
            "hyprctl eval fallo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.trim();
    if !text.is_empty() && text != "ok" {
        bail!("hyprctl eval: {text}");
    }
    Ok(())
}

/// Trae al frente las ventanas flotantes de ETOL/SimHub/CrewChief.
///
/// Se llama desde la bandeja de ETOL (y en la limpieza al salir). No las mueve
/// de workspace ni de monitor; solo las sube por encima del simulador. No es un
/// error si el fragmento todavia no esta cargado.
pub fn reveal_apps() {
    if !available() {
        return;
    }
    let _ = eval("if _etol_reveal_apps then _etol_reveal_apps() end");
}

/// Suelta el anclaje de los dashboards al desactivar las reglas de ETOL.
///
/// El estado `pin` vive en la ventana: quitar la regla no desancla las que ya
/// estaban abiertas. Solo se tocan ventanas de SimHub que sigan flotantes.
fn unpin_dashboards() {
    if !available() {
        return;
    }
    let _ = eval(
        r#"for _, w in ipairs(hl.get_windows()) do
    local class = string.lower(w.class or "")
    local title = w.title or ""
    if (class == "steam_proton" or class == "simhubwpf.exe")
        and string.match(title, "%(WPF Renderer%)$")
        and w.pinned then
        hl.dispatch(hl.dsp.window.pin({ window = "address:" .. w.address, action = "disable" }))
    end
end"#,
    );
}

fn has_include(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with("--") {
            return false;
        }
        matches!(
            line.replace(' ', "").replace('\'', "\"").as_str(),
            "require(\"etol\")"
        )
    })
}

fn with_include(text: &str) -> String {
    if has_include(text) || text.contains(INCLUDE_BEGIN) {
        return text.to_string();
    }
    let mut updated = text.to_string();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    if !updated.trim().is_empty() {
        updated.push('\n');
    }
    updated.push_str(INCLUDE_BEGIN);
    updated.push_str("\n-- Reglas de ventana de ETOL (gestionado por ETOL; no editar)\n");
    updated.push_str("require(\"etol\")\n");
    updated.push_str(INCLUDE_END);
    updated.push('\n');
    updated
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("no se pudo crear {}", parent.display()))?;
    }
    std::fs::write(path, content)
        .with_context(|| format!("no se pudo escribir {}", path.display()))?;
    Ok(true)
}

fn ensure_include() -> Result<()> {
    let main = main_config().context("no se encontro hyprland.lua")?;
    let text = std::fs::read_to_string(&main)
        .with_context(|| format!("no se pudo leer {}", main.display()))?;
    let updated = with_include(&text);
    if updated != text {
        std::fs::write(&main, updated)
            .with_context(|| format!("no se pudo escribir {}", main.display()))?;
    }
    Ok(())
}

/// Aplica o desactiva las reglas de Hyprland.
///
/// Con `enabled = false` restaura las ventanas ocultas y deja el fragmento
/// inerte; no crea la configuracion si ETOL nunca la habia instalado.
pub fn sync(enabled: bool) -> Result<()> {
    if !available() {
        bail!("no hay una sesion Hyprland disponible");
    }
    let Some(fragment) = fragment_path() else {
        bail!("no se pudo resolver la carpeta de configuracion de Hyprland");
    };
    if main_config().is_none() {
        bail!("Hyprland necesita hyprland.lua (0.55+); no se encontro la configuracion Lua");
    }

    if enabled {
        // Escribir primero el fragmento evita que una recarga de Hyprland lo
        // busque antes de que exista si el require se anade en el mismo paso.
        write_if_changed(&fragment, &render_fragment(true))?;
        ensure_include()?;
        return Ok(());
    }

    let has_fragment = fragment.is_file();
    let has_include = main_config()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| has_include(&text) || text.contains(INCLUDE_BEGIN))
        .unwrap_or(false);
    if has_fragment || has_include {
        reveal_apps();
        unpin_dashboards();
        write_if_changed(&fragment, &render_fragment(false))?;
    }
    Ok(())
}

/// Desactiva las reglas solo si ETOL las habia instalado y estan activas.
pub fn disable_if_exists() {
    if !available() {
        return;
    }
    if status() != Status::Enabled {
        return;
    }
    if let Err(error) = sync(false) {
        eprintln!("hyprland: no se pudieron desactivar las reglas: {error:#}");
    }
}

pub fn status() -> Status {
    if !available() {
        return Status::Unavailable;
    }
    let Some(main) = main_config() else {
        return Status::Unsupported;
    };
    let Some(fragment) = fragment_path() else {
        return Status::Unsupported;
    };
    let Ok(main_text) = std::fs::read_to_string(&main) else {
        return Status::Unsupported;
    };
    if !has_include(&main_text) && !main_text.contains(INCLUDE_BEGIN) {
        return Status::Missing;
    }
    let Ok(fragment_text) = std::fs::read_to_string(&fragment) else {
        return Status::Missing;
    };
    if fragment_text.starts_with(ACTIVE_MARKER) {
        Status::Enabled
    } else {
        Status::Disabled
    }
}

/// Genera el contenido de `etol.lua`.
pub fn render_fragment(enabled: bool) -> String {
    if !enabled {
        return format!(
            "{DISABLED_MARKER}\n-- ETOL volvera a activarlas cuando la opcion este encendida.\n"
        );
    }
    format!(
        r#"{ACTIVE_MARKER}
-- Gestionado por ETOL: se sobrescribe al arrancar la aplicacion.

local function lower(text)
    return string.lower(text or "")
end

local function window_addr(w)
    return "address:" .. w.address
end

local function is_etol(w)
    if not w then
        return false
    end
    local class = lower(w.class)
    return class == "etol-gui" or class == "es.barbas.etol" or class == "etol"
end

local function is_dashboard(w)
    if not w then
        return false
    end
    local class = lower(w.class)
    if class ~= "steam_proton" and class ~= "simhubwpf.exe" then
        return false
    end
    return string.match(w.title or "", "%(WPF Renderer%)$") ~= nil
end

local function is_simhub(w)
    if not w or is_dashboard(w) then
        return false
    end
    local class = lower(w.class)
    if class == "simhubwpf.exe" then
        return true
    end
    if class ~= "steam_proton" then
        return false
    end
    local title = w.title or ""
    return title == "SimHub" or string.match(title, "^SimHub") ~= nil
end

local function is_crewchief(w)
    if not w then
        return false
    end
    local class = lower(w.class)
    if class ~= "steam_proton" and not string.match(class, "^crewchief") then
        return false
    end
    local title = lower(w.title)
    return string.match(title, "^crew ?chief") ~= nil
end

local function is_app(w)
    if not w or is_dashboard(w) then
        return false
    end
    return is_etol(w) or is_simhub(w) or is_crewchief(w)
end

local function is_simulator(w)
    if not w then
        return false
    end
    local class = lower(w.class)
    if string.match(class, "^steam_app_%d+$") then
        return true
    end
    return string.match(class, "eurotrucks2") ~= nil
        or string.match(class, "beamng") ~= nil
end

hl.window_rule({{
    name = "etol-app-etol",
    match = {{ class = "^(etol-gui|es\\.barbas\\.etol|ETOL)$" }},
    float = true,
}})

hl.window_rule({{
    name = "etol-app-simhub",
    match = {{
        class = "(?i)^(steam_proton|simhubwpf[.]exe)$",
        title = "^SimHub($| - )",
    }},
    float = true,
}})

hl.window_rule({{
    name = "etol-app-crewchief",
    match = {{
        class = "(?i)^(steam_proton|crewchief(v4)?[.]exe)$",
        title = "(?i)^Crew ?Chief",
    }},
    float = true,
}})

hl.window_rule({{
    name = "etol-dashboard",
    match = {{
        class = "(?i)^(steam_proton|simhubwpf[.]exe)$",
        title = "(?i)\\(WPF Renderer\\)$",
    }},
    float = true,
    pin = true,
    no_blur = true,
    no_shadow = true,
    border_size = 0,
    rounding = 0,
}})

local custom_games = _etol_custom_rules or {{}}

if not custom_games["lmu"] then
    hl.window_rule({{
        name = "etol-game-lmu",
        match = {{ class = "^steam_app_2399420$" }},
        float = true,
        decorate = false,
        fullscreen_state = "0 0",
        suppress_event = "fullscreen x11configurerequest",
    }})
end

local busy = false

local function guard(fn)
    if busy then
        return
    end
    busy = true
    local ok, err = pcall(fn)
    busy = false
    if not ok then
        warn("etol: " .. tostring(err))
    end
end

local function raise_window(w)
    hl.dispatch(hl.dsp.window.alter_zorder({{ window = window_addr(w), mode = "top" }}))
end

local function set_float(w)
    if not w.floating then
        hl.dispatch(hl.dsp.window.float({{ window = window_addr(w), action = "enable" }}))
    end
end

local function set_dashboard_props(w)
    local addr = window_addr(w)
    hl.dispatch(hl.dsp.window.set_prop({{ window = addr, prop = "no_blur", value = "1" }}))
    hl.dispatch(hl.dsp.window.set_prop({{ window = addr, prop = "no_shadow", value = "1" }}))
    hl.dispatch(hl.dsp.window.set_prop({{ window = addr, prop = "border_size", value = "0" }}))
    hl.dispatch(hl.dsp.window.set_prop({{ window = addr, prop = "rounding", value = "0" }}))
end

local function ensure_dashboard(w)
    set_float(w)
    if not w.pinned then
        hl.dispatch(hl.dsp.window.pin({{ window = window_addr(w), action = "enable" }}))
    end
    set_dashboard_props(w)
    raise_window(w)
end

local function ensure_window(w)
    if not w then
        return
    end
    if is_dashboard(w) then
        ensure_dashboard(w)
    elseif is_app(w) then
        set_float(w)
    end
end

-- LMU puede ocupar tres monitores contiguos de la misma fila (triple screen)
-- o el monitor activo cuando se juega en una sola pantalla.
local function lmu_geometry()
    local groups = {{}}
    for _, m in ipairs(hl.get_monitors()) do
        if m.enabled ~= false then
            local group = nil
            for _, g in ipairs(groups) do
                if g.y == m.y and g.height == m.height then
                    group = g
                    break
                end
            end
            if not group then
                group = {{ y = m.y, height = m.height, items = {{}} }}
                groups[#groups + 1] = group
            end
            group.items[#group.items + 1] = m
        end
    end

    local best = nil
    for _, g in ipairs(groups) do
        table.sort(g.items, function(a, b) return a.x < b.x end)
        local x = g.items[1] and g.items[1].x or 0
        local right = x
        local count = 0
        local contiguous = true
        for _, m in ipairs(g.items) do
            if count > 0 and m.x ~= right then
                contiguous = false
                break
            end
            right = m.x + m.width
            count = count + 1
        end
        if contiguous and count > 0 then
            local width = right - x
            local area = width * g.height
            if not best or area > best.area then
                best = {{
                    x = x,
                    y = g.y,
                    width = width,
                    height = g.height,
                    count = count,
                    area = area,
                }}
            end
        end
    end

    if best and best.count == 3 then
        return best
    end
    local active = hl.get_active_monitor()
    if active then
        return {{ x = active.x, y = active.y, width = active.width, height = active.height }}
    end
    return best
end

local function place_lmu(w)
    if custom_games["lmu"] or not w then
        return
    end
    local geometry = lmu_geometry()
    if not geometry then
        return
    end
    local addr = window_addr(w)
    hl.timer(function()
        if not hl.get_window(addr) then
            return
        end
        hl.dispatch(hl.dsp.window.resize({{
            window = addr,
            x = geometry.width,
            y = geometry.height,
            relative = false,
        }}))
        hl.dispatch(hl.dsp.window.move({{
            window = addr,
            x = geometry.x,
            y = geometry.y,
            relative = false,
        }}))
    end, {{ timeout = 400, type = "oneshot" }})
end

local function ensure_existing()
    guard(function()
        for _, w in ipairs(hl.get_windows()) do
            ensure_window(w)
            if lower(w.class) == "steam_app_2399420" and not custom_games["lmu"] then
                place_lmu(w)
            end
        end
    end)
end

local function reveal_apps(focus_addr)
    guard(function()
        local apps = {{}}
        for _, w in ipairs(hl.get_windows()) do
            if is_app(w) then
                apps[#apps + 1] = w
            end
        end
        for _, w in ipairs(apps) do
            raise_window(w)
        end

        local focus = nil
        if focus_addr then
            for _, w in ipairs(apps) do
                if w.address == focus_addr then
                    focus = w
                    break
                end
            end
        end
        if not focus then
            for _, w in ipairs(apps) do
                if is_etol(w) then
                    focus = w
                    break
                end
            end
        end
        if not focus and #apps > 0 then
            focus = apps[1]
        end
        if focus then
            raise_window(focus)
            hl.dispatch(hl.dsp.focus({{ window = window_addr(focus) }}))
        end
    end)
end

hl.on("window.active", function(w)
    if busy or not w then
        return
    end
    if is_simulator(w) then
        -- Al pulsar el simulador queda por encima de las ventanas flotantes
        -- normales; los dashboards anclados siguen por encima del juego.
        guard(function()
            raise_window(w)
        end)
    elseif is_dashboard(w) then
        guard(function()
            ensure_dashboard(w)
        end)
    elseif is_app(w) then
        guard(function()
            set_float(w)
        end)
    end
end)

hl.on("window.open", function(w)
    if busy or not w then
        return
    end
    guard(function()
        ensure_window(w)
    end)
    if lower(w.class) == "steam_app_2399420" and not custom_games["lmu"] then
        place_lmu(w)
    end
end)

hl.on("config.reloaded", function()
    ensure_existing()
end)

function _etol_reveal_apps(focus_addr)
    reveal_apps(focus_addr)
end
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_fragment_contains_rules_and_events() {
        let text = render_fragment(true);
        assert!(text.starts_with(ACTIVE_MARKER));
        assert!(text.contains("etol-app-etol"));
        assert!(text.contains("etol-app-simhub"));
        assert!(text.contains("etol-app-crewchief"));
        assert!(text.contains("etol-dashboard"));
        assert!(text.contains("etol-game-lmu"));
        assert!(text.contains("lmu_geometry"));
        assert!(text.contains("pin = true"));
        assert!(text.contains("no_blur = true"));
        assert!(text.contains("no_shadow = true"));
        assert!(text.contains("border_size = 0"));
        assert!(text.contains("rounding = 0"));
        assert!(text.contains("set_dashboard_props"));
        assert!(text.contains("hl.dsp.window.set_prop"));
        assert!(text.contains("hl.on(\"window.active\""));
        assert!(text.contains("_etol_reveal_apps"));
        assert!(!text.contains("special:etol"));
    }

    #[test]
    fn disabled_fragment_is_inert() {
        let text = render_fragment(false);
        assert!(text.starts_with(DISABLED_MARKER));
        assert!(!text.contains("window_rule"));
        assert!(!text.contains("hl.on"));
    }

    #[test]
    fn include_is_added_once() {
        let original = "hl.config({})\n";
        let once = with_include(original);
        assert!(once.contains(INCLUDE_BEGIN));
        assert!(once.contains("require(\"etol\")"));
        assert_eq!(with_include(&once), once);

        let manual = "require('etol')\n";
        assert_eq!(with_include(manual), manual);
    }

    #[test]
    fn include_detection_ignores_comments() {
        assert!(!has_include("-- require(\"etol\")\n"));
        assert!(has_include("require(\"etol\")\n"));
        assert!(has_include("  require( 'etol' )  \n"));
    }
}
