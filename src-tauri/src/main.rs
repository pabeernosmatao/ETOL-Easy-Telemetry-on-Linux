#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Interfaz grafica de etol.
//!
//! Toda la logica vive en la libreria `etol`; aqui solo se exponen los
//! comandos que usa la pagina de `ui/`.

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use ksni::blocking::TrayMethods;
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use etol::autostart;
use etol::config::{self, Config};
use etol::daemon::{self, Action};
use etol::detect;
use etol::doctor::{self, Check};
use etol::envgen;
use etol::hyprland;
use etol::i18n;
use etol::kwin;
use etol::launch::{self, AppKind, Launched, Mode, StopReport};
use etol::logs;
use etol::monitors;
use etol::state;
use etol::status::{self, Snapshot};

mod grupo;
mod payload;
mod portcheck;

/// Intervalo entre comprobaciones del vigilante.
const DAEMON_TICK: Duration = Duration::from_secs(1);
/// Separacion entre CrewChief y SimHub, como en los scripts de arranque.
const DAEMON_APP_GAP: Duration = Duration::from_secs(8);
/// Espera maxima a que el puente publique su puerto.
const DAEMON_BRIDGE_TIMEOUT: Duration = Duration::from_secs(25);

/// Se activa al salir para que el vigilante no reabra nada mientras se limpia.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// La limpieza de salida solo debe ejecutarse una vez.
static CLEANED: AtomicBool = AtomicBool::new(false);

/// Estado compartido del vigilante (hilo de fondo, comandos y bandeja).
fn watcher() -> &'static Arc<Mutex<daemon::Watcher>> {
    static WATCHER: OnceLock<Arc<Mutex<daemon::Watcher>>> = OnceLock::new();
    WATCHER.get_or_init(|| Arc::new(Mutex::new(daemon::Watcher::new())))
}

fn with_watcher<T>(f: impl FnOnce(&mut daemon::Watcher) -> T) -> T {
    let mut guard = watcher().lock().unwrap_or_else(|error| error.into_inner());
    f(&mut guard)
}

fn bridge_running(game: &str) -> bool {
    let needle = detect::game_def(game)
        .map(|def| def.bridge_needle())
        .unwrap_or_else(|| format!("{game}_shm_mirror"));
    if game.eq_ignore_ascii_case("dirt2") {
        // El relay UDP es un proceso Linux, no un .exe de Wine.
        state::any_matching("dirt2_udp_relay.py")
    } else {
        // Solo procesos Wine reales del espejo: evita que una shell, un editor
        // o un log con el nombre del binario se confundan con el puente.
        !state::running_drive_exe(&needle).is_empty()
    }
}

fn wait_until(timeout: Duration, step: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(step);
    }
}

#[derive(Serialize)]
struct Bootstrap {
    config: Config,
    config_path: String,
    env_path: String,
    logs_path: String,
    first_run: bool,
    payload: payload::PayloadInfo,
    language: String,
    version: String,
}

#[derive(Serialize)]
struct DoctorReport {
    checks: Vec<Check>,
    failures: usize,
    warnings: usize,
}

/// Ejecuta trabajo bloqueante fuera del hilo de la interfaz.
async fn blocking<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|error| format!("tarea interrumpida: {error}"))?
        .map_err(|error| format!("{error:#}"))
}

fn bootstrap_inner() -> Result<Bootstrap> {
    let first_run = !config::config_path().exists();
    let mut cfg = if first_run {
        detect::detect()
    } else {
        Config::load()?
    };

    // Simuladores nuevos o que acaban de instalarse: si falta alguno o la
    // configuracion guardada lo tiene como no instalado, se vuelve a detectar
    // para actualizar rutas/prefijos sin pedir "Redetectar".
    let missing_game = !first_run
        && detect::GAMES.iter().any(|def| {
            match cfg.games.get(def.id) {
                None => true,
                Some(game) => {
                    !game.installed
                        || !game
                            .path
                            .as_ref()
                            .map(|path| path.is_dir())
                            .unwrap_or(false)
                        || !game
                            .exe
                            .as_ref()
                            .map(|path| path.is_file())
                            .unwrap_or(false)
                }
            }
        });
    if missing_game {
        let mut fresh = detect::detect();
        detect::preserve_manual_wine(&mut fresh);
        cfg = fresh;
    }

    // Sonda de entorno: se refresca en cada arranque para detectar cambios
    // tras un rpm-ostree upgrade o un cambio de ambito Flatpak.
    let system_changed = cfg.refresh_system();
    if system_changed {
        logs::info(
            "system",
            format!(
                "{} / {} · escritorio={} ({}) · home_real={} · flatpak={} · paquetes={}",
                cfg.system.kind,
                cfg.system.distro,
                cfg.system.desktop,
                cfg.system.session,
                cfg.system.home_real,
                cfg.system.flatpak_scope,
                cfg.system.package_backend
            ),
        );
    }

    // SimHub necesita libraryfolders.vdf y appmanifest_*.acf para detectar
    // los juegos. Se recrean en cada arranque si faltan (idempotente).
    let links = detect::links::ensure(&cfg);
    detect::links::log_report(&links);

    // Si la carpeta de scripts desaparecio (por ejemplo tras reinstalar el
    // sistema), usa la copia incluida en el AppImage o cualquier ruta valida.
    let mut changed = first_run || missing_game || system_changed;
    let current_valid = cfg
        .app_dir()
        .map(detect::is_app_dir)
        .unwrap_or(false);

    if let Some(dir) = detect::app_dir_override() {
        // El AppImage instalo su payload: es la copia de trabajo.
        if cfg.bridge.app_dir.as_deref() != Some(dir.as_path()) {
            cfg.bridge.app_dir = Some(dir.clone());
            changed = true;
        }
    } else if !current_valid {
        if let Some(dir) = detect::find_app_dir() {
            cfg.bridge.app_dir = Some(dir);
            changed = true;
        }
    }

    // Steam puede cambiar el runner de un juego entre arranques. Se relee sin
    // repetir todo el escaneo; si cambia, la ficha vuelve a pedir configuracion.
    if detect::refresh_compat(&mut cfg) {
        logs::info("detect", "runner de Steam actualizado");
        changed = true;
    }

    // Enlaces de Steam dentro de la botella (tambien al arrancar, no solo al
    // pulsar Redetectar).
    let links = detect::links::ensure(&cfg);
    detect::links::log_report(&links);

    if changed {
        cfg.save()?;
    }

    let env_path = envgen::default_path();
    if changed || !env_path.exists() {
        envgen::write(&cfg)?;
    }

    Ok(Bootstrap {
        config: cfg,
        config_path: config::config_path().display().to_string(),
        env_path: env_path.display().to_string(),
        logs_path: logs::dir().display().to_string(),
        first_run,
        payload: payload::info(),
        language: i18n::code(i18n::current()).to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[tauri::command]
async fn bootstrap() -> Result<Bootstrap, String> {
    // Marca de que la pagina ha cargado y el IPC funciona.
    logs::info("gui", "interfaz conectada");
    blocking(bootstrap_inner).await
}

#[tauri::command]
async fn detect(app: tauri::AppHandle) -> Result<Bootstrap, String> {
    blocking(move || {
        let mut cfg = detect::detect();
        detect::preserve_manual_wine(&mut cfg);
        cfg.refresh_system();
        cfg.save()?;
        i18n::set_from_setting(&cfg.ui.language);
        envgen::write(&cfg)?;
        refresh_tray(&app);
        Ok(Bootstrap {
            config: cfg,
            config_path: config::config_path().display().to_string(),
            env_path: envgen::default_path().display().to_string(),
            logs_path: logs::dir().display().to_string(),
            first_run: false,
            payload: payload::info(),
            language: i18n::code(i18n::current()).to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        })
    })
    .await
}

#[tauri::command]
async fn get_config() -> Result<Config, String> {
    blocking(Config::load).await
}

/// Vuelve a sondear el entorno (Atomic/clasico, distro, home real, Flatpak y
/// gestor de paquetes) y lo guarda en `[system]`.
#[tauri::command]
async fn detect_system() -> Result<etol::system::SystemInfo, String> {
    blocking(|| {
        let mut cfg = Config::load()?;
        let info = etol::system::detect();
        cfg.system = info.clone();
        cfg.save()?;
        logs::info(
            "system",
            format!(
                "redetectado: {} / {} · escritorio={} ({}) · home_real={} · flatpak={} · paquetes={}",
                info.kind,
                info.distro,
                info.desktop,
                info.session,
                info.home_real,
                info.flatpak_scope,
                info.package_backend
            ),
        );
        Ok(info)
    })
    .await
}

/// Estado del arranque automatico (fichero XDG, no `config.toml`).
#[tauri::command]
async fn autostart_status() -> Result<autostart::Status, String> {
    blocking(|| Ok(autostart::status())).await
}

/// Activa o desactiva el arranque automatico con la sesion.
#[tauri::command]
async fn set_autostart(enabled: bool) -> Result<autostart::Status, String> {
    blocking(move || {
        if enabled {
            autostart::enable()
        } else {
            autostart::disable()
        }
    })
    .await
}

#[tauri::command]
async fn set_config(app: tauri::AppHandle, key: String, value: String) -> Result<Bootstrap, String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        cfg.apply_override(&key, &value)?;
        cfg.save()?;
        i18n::set_from_setting(&cfg.ui.language);
        if key == "logs.enabled" {
            logs::set_enabled(cfg.logs.enabled);
        } else if key == "logs.retention_days" {
            logs::set_retention(cfg.logs.retention_days);
        }
        logs::info("config", format!("{key}={value}"));
        envgen::write(&cfg)?;
        refresh_tray(&app);
        Ok(Bootstrap {
            config: cfg,
            config_path: config::config_path().display().to_string(),
            env_path: envgen::default_path().display().to_string(),
            logs_path: logs::dir().display().to_string(),
            first_run: false,
            payload: payload::info(),
            language: i18n::code(i18n::current()).to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        })
    })
    .await
}

#[tauri::command]
async fn status(app: tauri::AppHandle) -> Result<Snapshot, String> {
    blocking(move || {
        let cfg = Config::load()?;
        refresh_tray(&app);
        Ok(status::snapshot(&cfg))
    })
    .await
}

#[tauri::command]
async fn doctor_report() -> Result<DoctorReport, String> {
    blocking(|| {
        let cfg = Config::load()?;
        let checks = doctor::run(&cfg);
        let failures = checks
            .iter()
            .filter(|check| check.level == doctor::Level::Fail)
            .count();
        let warnings = checks
            .iter()
            .filter(|check| check.level == doctor::Level::Warn)
            .count();
        Ok(DoctorReport {
            checks,
            failures,
            warnings,
        })
    })
    .await
}

#[tauri::command]
async fn fix_locks() -> Result<Vec<String>, String> {
    blocking(|| {
        let cfg = Config::load()?;
        Ok(doctor::fix_stale_locks(&cfg)
            .into_iter()
            .map(|path| path.display().to_string())
            .collect())
    })
    .await
}

#[tauri::command]
async fn launch(
    game: String,
    mode: String,
    no_hf8: Option<bool>,
) -> Result<Launched, String> {
    blocking(move || {
        let cfg = Config::load()?;
        let mode = match mode.as_str() {
            "todo" => Mode::Todo,
            "puente" => Mode::Puente,
            "stop" | "parar" => Mode::Stop,
            other => return Err(anyhow!("modo desconocido: {other}")),
        };
        if detect::game_def(&game).is_none() {
            return Err(anyhow!("juego desconocido: {game}"));
        }
        let no_hf8 = no_hf8.unwrap_or(false) || cfg.hf8_disabled();
        let stopped = matches!(mode, Mode::Stop);
        if stopped {
            with_watcher(|watcher| watcher.note_manual_stop(&game));
        } else {
            // Se marca ANTES de lanzar: el vigilante no debe arrancar el
            // puente ni las apps mientras el script todavia lo esta haciendo.
            with_watcher(|watcher| watcher.note_manual_start(&game));
        }
        let result = launch::spawn(&cfg, &game, mode, no_hf8, &[]);
        if !stopped && result.is_err() {
            with_watcher(|watcher| watcher.cancel_manual_start());
        }
        result
    })
    .await
}

#[tauri::command]
async fn stop(game: String) -> Result<StopReport, String> {
    blocking(move || {
        let cfg = Config::load()?;
        if detect::game_def(&game).is_none() {
            return Err(anyhow!("juego desconocido: {game}"));
        }
        if !cfg.games.contains_key(&game) {
            return Err(anyhow!(
                "el juego {game} no esta en la configuracion; pulsa Detectar"
            ));
        }
        let report = launch::stop_all(&cfg, &game);
        with_watcher(|watcher| watcher.note_manual_stop(&game));
        Ok(report)
    })
    .await
}

#[tauri::command]
async fn start_app(app: String) -> Result<Launched, String> {
    blocking(move || {
        let kind = AppKind::parse(&app).ok_or_else(|| anyhow!("aplicacion desconocida: {app}"))?;
        let cfg = Config::load()?;
        match launch::start_app(&cfg, kind) {
            Ok(value) => Ok(value),
            Err(error) => {
                logs::error("apps", format!("{}: {error:#}", kind.tag()));
                Err(error)
            }
        }
    })
    .await
}

#[tauri::command]
async fn stop_app(app: String) -> Result<launch::AppReport, String> {
    blocking(move || {
        let kind = AppKind::parse(&app).ok_or_else(|| anyhow!("aplicacion desconocida: {app}"))?;
        let cfg = Config::load()?;
        let report = launch::stop_app(&cfg, kind);
        logs::info(
            "apps",
            format!(
                "{}: {} ({})",
                kind.tag(),
                if report.closed { "cerrado" } else { "sigue abierto" },
                report.detail
            ),
        );
        Ok(report)
    })
    .await
}

#[derive(Serialize)]
struct FfbHubInstall {
    version: String,
    exe: String,
    dest: String,
    updated: bool,
}

/// Instala o actualiza FFB-HUB en la botella de ETOL.
///
/// Descarga el ultimo release del repositorio oficial y lo descomprime en
/// `C:\FFBHUB`. Conserva `config.ini` y los perfiles del usuario.
#[tauri::command]
async fn install_ffbhub(update: bool) -> Result<FfbHubInstall, String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        let bottle = cfg
            .apps
            .bottle
            .clone()
            .context("no se conoce la botella de ETOL")?;
        let app_dir = cfg
            .app_dir()
            .context("no se conoce la carpeta de scripts; usa Redetectar")?
            .to_path_buf();
        let script = app_dir.join("ffbhub/instalar_ffbhub.py");
        if !script.is_file() {
            bail!("no existe {}", script.display());
        }

        let mut command = Command::new("python3");
        command
            .arg(&script)
            .arg("--bottle")
            .arg(&bottle)
            .arg("--json")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        launch::clean_child_env(&mut command);

        let output = command
            .output()
            .with_context(|| format!("no se pudo ejecutar {}", script.display()))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let detail = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            bail!("no se pudo instalar FFB-HUB: {detail}");
        }

        let value: serde_json::Value = serde_json::from_str(stdout.trim())
            .with_context(|| format!("respuesta inesperada del instalador: {}", stdout.trim()))?;
        let version = value
            .get("version")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let exe = value
            .get("exe")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let dest = value
            .get("dest")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        if exe.is_empty() {
            bail!("el instalador no devolvio la ruta de FFBHUB.exe");
        }

        cfg.apps.ffbhub_exe = Some(PathBuf::from(&exe));
        cfg.save()?;
        logs::info(
            "ffbhub",
            format!(
                "{} {} en {}",
                if update { "actualizado" } else { "instalado" },
                version,
                exe
            ),
        );
        Ok(FfbHubInstall {
            version,
            exe,
            dest,
            updated: update,
        })
    })
    .await
}

#[derive(Serialize)]
struct DcPedalsInstall {
    version: String,
    exe: String,
    dest: String,
    updated: bool,
}

/// Instala o actualiza DC Pedals Calibration en la botella de ETOL.
///
/// Descarga el RAR oficial de DC Simracing y copia el ejecutable y `mcHID.dll`
/// a `C:\DC Pedals Calibration`. Los presets (`*.txt`) del usuario se quedan
/// donde estan: el instalador solo reemplaza el programa y la DLL.
#[tauri::command]
async fn install_dcpedals(update: bool) -> Result<DcPedalsInstall, String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        let bottle = cfg
            .apps
            .bottle
            .clone()
            .context("no se conoce la botella de ETOL")?;
        let app_dir = cfg
            .app_dir()
            .context("no se conoce la carpeta de scripts; usa Redetectar")?
            .to_path_buf();
        let script = app_dir.join("dcpedals/instalar_dcpedals.py");
        if !script.is_file() {
            bail!("no existe {}", script.display());
        }

        // En Bazzite el 7z de Fedora no abre RAR5 y puede que no haya ningun
        // extractor. Antes de descargar, se instala el paquete correcto.
        if let Some(output) = etol::dcpedals::ensure_archive_tool(&cfg.system)? {
            logs::info(
                "dcpedals",
                format!("extractor instalado antes de continuar: {output}"),
            );
        }

        let mut command = Command::new("python3");
        command
            .arg(&script)
            .arg("--bottle")
            .arg(&bottle)
            .arg("--json")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        launch::clean_child_env(&mut command);

        let output = command
            .output()
            .with_context(|| format!("no se pudo ejecutar {}", script.display()))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let detail = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            bail!("no se pudo instalar DC Pedals: {detail}");
        }

        let value: serde_json::Value = serde_json::from_str(stdout.trim())
            .with_context(|| format!("respuesta inesperada del instalador: {}", stdout.trim()))?;
        let version = value
            .get("version")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let exe = value
            .get("exe")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let dest = value
            .get("dest")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        if exe.is_empty() {
            bail!("el instalador no devolvio la ruta de DC Pedals Calibration.exe");
        }

        cfg.apps.dcpedals_exe = Some(PathBuf::from(&exe));
        cfg.apps.dcpedals_enabled = true;
        cfg.save()?;
        logs::info(
            "dcpedals",
            format!(
                "{} {} en {}",
                if update { "actualizado" } else { "instalado" },
                version,
                exe
            ),
        );
        // La utilidad necesita el HID real: se prepara WineBus al instalar,
        // antes de que se abra por primera vez.
        if let (Some(bottle), Some(wine)) = (cfg.apps.bottle.as_ref(), cfg.apps.wine.as_ref()) {
            match etol::dcpedals::prepare_wine(bottle, wine) {
                Ok(true) => logs::info(
                    "dcpedals",
                    "WineBus: SDL desactivado y hidraw preferido para el pedal",
                ),
                Ok(false) => {}
                Err(error) => logs::warn(
                    "dcpedals",
                    format!("no se pudo preparar WineBus: {error:#}"),
                ),
            }
        }

        Ok(DcPedalsInstall {
            version,
            exe,
            dest,
            updated: update,
        })
    })
    .await
}

#[derive(Serialize)]
struct GameAppStart {
    launched: Launched,
    bridge_started: bool,
    bridge_ok: bool,
}

/// Arranca una app sola, levantando antes el puente del juego si hace falta.
#[tauri::command]
async fn start_app_for_game(game: String, app: String) -> Result<GameAppStart, String> {
    blocking(move || {
        let cfg = Config::load()?;
        let def = detect::game_def(&game)
            .with_context(|| format!("juego desconocido: {game}"))?;
        let kind = AppKind::parse(&app).ok_or_else(|| anyhow!("aplicacion desconocida: {app}"))?;

        for other in detect::GAMES {
            if other.id != def.id
                && state::any_matching(&other.bridge_needle())
            {
                bail!(
                    "hay un puente activo de {}; pulsa Parar en su ficha antes",
                    other.name
                );
            }
        }

        let mut bridge_started = false;
        if !state::any_matching(&def.bridge_needle()) {
            launch::spawn(&cfg, &game, Mode::Puente, cfg.hf8_disabled(), &[])?;
            bridge_started = true;
            for _ in 0..30 {
                let ready = state::any_matching(&def.bridge_needle())
                    && (def.port == 0 || state::udp_in_use(def.port));
                if ready {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }

        let launched = launch::start_app(&cfg, kind)?;
        with_watcher(|watcher| watcher.note_manual_start(&game));
        let bridge_ok = state::any_matching(&def.bridge_needle());
        logs::info(
            "apps",
            format!(
                "{}: arrancado con puente {} ({})",
                kind.tag(),
                game,
                if bridge_started { "nuevo" } else { "ya activo" }
            ),
        );
        Ok(GameAppStart {
            launched,
            bridge_started,
            bridge_ok,
        })
    })
    .await
}

#[tauri::command]
async fn configure_hf8() -> Result<String, String> {
    blocking(|| {
        let cfg = Config::load()?;
        launch::run_hf8(&cfg)
    })
    .await
}

/// Anade el usuario al grupo serie, instala la regla udev `uaccess` y
/// enmascara brltty si esta instalado. Pide autorizacion con pkexec.
#[tauri::command]
async fn fix_usb_access() -> Result<String, String> {
    blocking(|| etol::usbaccess::fix()).await
}

#[tauri::command]
async fn set_fanatec_setting(key: String, value: i64) -> Result<i64, String> {
    blocking(move || {
        let cfg = Config::load()?;
        if !cfg.apps.fanatec_enabled {
            bail!("Fanatec esta desactivado; activalo en Dispositivos");
        }
        etol::fanatec::set(&key, value)
    })
    .await
}

#[tauri::command]
async fn fix_fanatec_access() -> Result<String, String> {
    blocking(|| {
        let cfg = Config::load()?;
        if !cfg.apps.fanatec_enabled {
            bail!("Fanatec esta desactivado; activalo en Dispositivos");
        }
        etol::fanatec::fix_access()
    })
    .await
}

/// Crea la regla udev que da acceso al hidraw del Fanatec (Bazzite/Fedora).
#[tauri::command]
async fn fix_fanatec_hidraw() -> Result<String, String> {
    blocking(etol::fanatec::fix_hidraw).await
}

#[tauri::command]
async fn set_fanatec_profile(game: String, key: String, value: i64) -> Result<(), String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        if !cfg.apps.fanatec_enabled {
            bail!("Fanatec esta desactivado; activalo en Dispositivos");
        }
        etol::fanatec::set_profile(&mut cfg, &game, &key, value)?;
        cfg.save()?;
        Ok(())
    })
    .await
}

#[tauri::command]
async fn copy_fanatec_profile(game: String) -> Result<(), String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        if !cfg.apps.fanatec_enabled {
            bail!("Fanatec esta desactivado; activalo en Dispositivos");
        }
        etol::fanatec::copy_profile(&mut cfg, &game)?;
        cfg.save()?;
        Ok(())
    })
    .await
}

#[tauri::command]
async fn apply_fanatec_profile(game: String) -> Result<usize, String> {
    blocking(move || {
        let cfg = Config::load()?;
        etol::fanatec::apply_profile(&cfg, &game)
    })
    .await
}

#[derive(Serialize)]
struct FanatecFileSaved {
    path: String,
    game: String,
    name: String,
    settings: usize,
}

#[derive(Serialize)]
struct FanatecFileLoaded {
    path: String,
    settings: usize,
    applied: usize,
    source_game: Option<String>,
    source_name: Option<String>,
    apply_error: Option<String>,
}

/// Guarda el perfil actual del juego en un `.ini` elegido por el usuario.
#[tauri::command]
async fn save_fanatec_profile_file(
    app: tauri::AppHandle,
    game: String,
) -> Result<Option<FanatecFileSaved>, String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        if !cfg.apps.fanatec_enabled {
            bail!("Fanatec esta desactivado; activalo en Dispositivos");
        }
        let def = etol::detect::game_def(&game)
            .with_context(|| format!("juego desconocido: {game}"))?;
        let name = def.name.to_string();

        let Some(file) = app
            .dialog()
            .file()
            .set_title("Guardar perfil Fanatec")
            .set_file_name(format!("etol-fanatec-{game}.ini"))
            .add_filter("Perfil Fanatec", &["ini", "txt"])
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let mut path = file
            .into_path()
            .map_err(|error| anyhow!("ruta no valida: {error}"))?;
        if path.extension().is_none() {
            path = path.with_extension("ini");
        }

        // El volante es la fuente de verdad: se copia al elegir el destino.
        etol::fanatec::copy_profile(&mut cfg, &game)?;
        cfg.save()?;
        let (content, settings) = etol::fanatec::profile_file(&cfg, &game)?;
        std::fs::write(&path, content.as_bytes())
            .with_context(|| format!("no se pudo escribir {}", path.display()))?;
        let written = std::fs::read_to_string(&path)
            .with_context(|| format!("no se pudo leer {}", path.display()))?;
        if written != content {
            bail!("el archivo se escribio incompleto: {}", path.display());
        }
        logs::info(
            "fanatec",
            format!("perfil {} guardado en {}", game, path.display()),
        );
        Ok(Some(FanatecFileSaved {
            path: path.display().to_string(),
            game,
            name,
            settings,
        }))
    })
    .await
}

/// Carga un `.ini` elegido por el usuario en el perfil del juego y, si se
/// puede, lo aplica al volante.
#[tauri::command]
async fn load_fanatec_profile_file(
    app: tauri::AppHandle,
    game: String,
) -> Result<Option<FanatecFileLoaded>, String> {
    blocking(move || {
        let mut cfg = Config::load()?;
        etol::detect::game_def(&game)
            .with_context(|| format!("juego desconocido: {game}"))?;

        let Some(file) = app
            .dialog()
            .file()
            .set_title("Cargar perfil Fanatec")
            .add_filter("Perfil Fanatec", &["ini", "txt"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file
            .into_path()
            .map_err(|error| anyhow!("ruta no valida: {error}"))?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("no se pudo leer {}", path.display()))?;
        let (settings, meta) = etol::fanatec::parse_profile_file(&text)?;
        let count = settings.len();
        etol::fanatec::import_profile(&mut cfg, &game, settings)?;
        cfg.save()?;

        let (applied, apply_error) = match etol::fanatec::apply_profile(&cfg, &game) {
            Ok(applied) => (applied, None),
            Err(error) => (0, Some(format!("{error:#}"))),
        };
        logs::info(
            "fanatec",
            format!(
                "perfil {} cargado desde {} ({} ajustes, {} aplicados)",
                game,
                path.display(),
                count,
                applied
            ),
        );
        Ok(Some(FanatecFileLoaded {
            path: path.display().to_string(),
            settings: count,
            applied,
            source_game: meta.game,
            source_name: meta.name,
            apply_error,
        }))
    })
    .await
}

#[tauri::command]
async fn fix_dcpedals_access() -> Result<String, String> {
    blocking(|| {
        let mut text = etol::dcpedals::fix()?;
        let cfg = Config::load()?;
        let (Some(bottle), Some(wine)) = (cfg.apps.bottle.as_ref(), cfg.apps.wine.as_ref()) else {
            return Ok(text);
        };
        match etol::dcpedals::prepare_wine(bottle, wine) {
            Ok(true) => text.push_str(
                "\nWine: SDL desactivado en la botella y HID real del pedal preferido.",
            ),
            Ok(false) => {}
            Err(error) => {
                text.push_str(&format!("\nAviso: no se pudo ajustar Wine: {error:#}"))
            }
        }
        Ok(text)
    })
    .await
}

#[tauri::command]
async fn env_preview() -> Result<String, String> {
    blocking(|| {
        let cfg = Config::load()?;
        Ok(envgen::render(&cfg))
    })
    .await
}

#[tauri::command]
async fn open_path(which: String) -> Result<String, String> {
    blocking(move || {
        let path: PathBuf = match which.as_str() {
            "config" => config::config_path()
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(config::root),
            "env" => envgen::default_path(),
            "logs" => logs::dir(),
            other => return Err(anyhow!("ruta desconocida: {other}")),
        };

        let target = if path.is_dir() {
            path
        } else {
            path.parent().map(PathBuf::from).unwrap_or(path)
        };

        if !target.exists() {
            return Err(anyhow!("no existe {}", target.display()));
        }

        Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .with_context(|| format!("no se pudo abrir {}", target.display()))?;

        Ok(target.display().to_string())
    })
    .await
}

/// Abre la guía de uso incluida en el payload, en el idioma de la interfaz.
#[tauri::command]
async fn open_guide() -> Result<(), String> {
    blocking(move || {
        let lang = i18n::code(i18n::current());
        let base = etol::payload::dest();
        let mut guide = base.join(format!("guia-{lang}.html"));
        if !guide.is_file() {
            guide = base.join("guia-es.html");
        }
        if !guide.is_file() {
            bail!("no existe la guía en {}", guide.display());
        }
        let mut command = Command::new("xdg-open");
        command.arg(&guide).stdin(Stdio::null());
        launch::clean_child_env(&mut command);
        command
            .spawn()
            .with_context(|| format!("no se pudo abrir {}", guide.display()))?;
        Ok(())
    })
    .await
}

// ---------------------------------------------------------------------------
// Bandeja del sistema
// ---------------------------------------------------------------------------

fn notify_send(title: &str, message: &str) {
    let _ = Command::new("notify-send")
        .arg("-a")
        .arg("ETOL")
        .arg(title)
        .arg(message)
        .status();
}

/// Estado de la bandeja. `key` evita reconstruir el menu en cada refresco.
struct TrayState {
    ready: AtomicBool,
    key: Mutex<String>,
}

/// Juego que aparece en el menu de la bandeja.
struct TrayGame {
    id: String,
    name: String,
}

/// Perfil de monitores que aparece en la bandeja.
struct TrayMonitor {
    id: String,
    name: String,
}

fn active_monitor_id(cfg: &Config) -> Option<String> {
    let backend = monitors::backend();
    cfg.monitors
        .last_profile_id(&backend, &cfg.monitors.profiles)
}

/// Perfiles habilitados para el escritorio activo, ordenados por uso y luego
/// por nombre (como en la bandeja de OnOffScreens).
fn tray_monitors(cfg: &Config) -> Vec<TrayMonitor> {
    let backend = monitors::backend();
    let usage = &cfg.monitors.profile_usage;
    let mut list: Vec<TrayMonitor> = cfg
        .monitors
        .profiles
        .iter()
        .filter(|profile| profile.supports(&backend))
        .map(|profile| TrayMonitor {
            id: profile.id.clone(),
            name: profile.name.clone(),
        })
        .collect();
    list.sort_by(|a, b| {
        let a_uses = usage.get(&a.id).copied().unwrap_or(0);
        let b_uses = usage.get(&b.id).copied().unwrap_or(0);
        b_uses
            .cmp(&a_uses)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    list
}

/// Bandeja StatusNotifierItem por D-Bus. No usa libappindicator y funciona en
/// cualquier escritorio que tenga un host SNI (Plasma, niri con barra, GNOME
/// con la extension AppIndicator).
struct NativeTray {
    app: tauri::AppHandle,
    games: Vec<TrayGame>,
    monitors: Vec<TrayMonitor>,
    active_monitor: Option<String>,
}

static NATIVE_TRAY: OnceLock<Mutex<Option<ksni::blocking::Handle<NativeTray>>>> = OnceLock::new();
/// Serializa las actualizaciones del menu para que la ultima configuracion gane.
static TRAY_UPDATE_LOCK: Mutex<()> = Mutex::new(());

fn native_tray() -> &'static Mutex<Option<ksni::blocking::Handle<NativeTray>>> {
    NATIVE_TRAY.get_or_init(|| Mutex::new(None))
}

fn tray_icon() -> Vec<ksni::Icon> {
    static ICON: OnceLock<Vec<ksni::Icon>> = OnceLock::new();
    ICON.get_or_init(|| {
        // El icono de la aplicacion tiene mucho margen interior y en la
        // bandeja parece pequeno. `tray-*.png` es una version con el medidor
        // mas grande; se ofrecen varios tamanos para que el host SNI elija el
        // que mejor encaje con el panel (16, 22, 24, 32, 48, 64, 128).
        const SOURCES: &[&[u8]] = &[
            include_bytes!("../icons/tray-16.png"),
            include_bytes!("../icons/tray-22.png"),
            include_bytes!("../icons/tray-24.png"),
            include_bytes!("../icons/tray-32.png"),
            include_bytes!("../icons/tray-48.png"),
            include_bytes!("../icons/tray-64.png"),
            include_bytes!("../icons/tray-128.png"),
        ];
        SOURCES
            .iter()
            .filter_map(|bytes| {
                let image = tauri::image::Image::from_bytes(*bytes).ok()?;
                let mut data = image.rgba().to_vec();
                for pixel in data.chunks_exact_mut(4) {
                    pixel.rotate_right(1); // RGBA -> ARGB
                }
                Some(ksni::Icon {
                    width: image.width() as i32,
                    height: image.height() as i32,
                    data,
                })
            })
            .collect()
    })
    .clone()
}

fn menu_item<F>(label: &'static str, ca: &'static str, en: &'static str, activate: F) -> ksni::MenuItem<NativeTray>
where
    F: Fn(&mut NativeTray) + Send + 'static,
{
    ksni::MenuItem::Standard(ksni::menu::StandardItem {
        label: i18n::t(label, ca, en).to_string(),
        activate: Box::new(activate),
        ..Default::default()
    })
}

fn tray_app_item(
    label: &'static str,
    ca: &'static str,
    en: &'static str,
    kind: AppKind,
    start: bool,
) -> ksni::MenuItem<NativeTray> {
    menu_item(label, ca, en, move |_| {
        std::thread::spawn(move || {
            let cfg = Config::load().unwrap_or_else(|_| detect::detect());
            let result = if start {
                launch::start_app(&cfg, kind).map(|_| ())
            } else {
                let report = launch::stop_app(&cfg, kind);
                if report.closed {
                    Ok(())
                } else {
                    Err(anyhow!("no se pudo cerrar {}", kind.name()))
                }
            };
            if let Err(error) = result {
                eprintln!("bandeja: {}: {error:#}", kind.name());
            }
        });
    })
}

impl ksni::Tray for NativeTray {
    fn id(&self) -> String {
        "etol".into()
    }

    fn title(&self) -> String {
        "ETOL".into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "ETOL".into(),
            description: i18n::t(
                "Telemetría para simuladores",
                "Telemetria per a simuladors",
                "Telemetry for simulators",
            )
            .to_string(),
            ..Default::default()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        tray_icon()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        show_main(&self.app);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};

        let mut items: Vec<MenuItem<Self>> = Vec::new();
        let app = self.app.clone();
        items.push(
            StandardItem {
                label: i18n::t("Mostrar ventana", "Mostra la finestra", "Show window").to_string(),
                activate: Box::new(move |_| show_main(&app)),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        if self.games.is_empty() {
            items.push(
                StandardItem {
                    label: i18n::t(
                        "No hay simuladores instalados",
                        "No hi ha simuladors instal·lats",
                        "No simulators installed",
                    )
                    .to_string(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        } else {
            for game in &self.games {
                let launch_id = game.id.clone();
                let stop_id = game.id.clone();
                let launch = menu_item("Lanzar", "Llança", "Launch", move |_| {
                    let id = launch_id.clone();
                    std::thread::spawn(move || {
                        if let Err(error) = tray_launch(&id) {
                            eprintln!("bandeja: no se pudo arrancar {id}: {error:#}");
                        }
                    });
                });
                let stop = menu_item("Parar todo", "Atura-ho tot", "Stop everything", move |_| {
                    let id = stop_id.clone();
                    std::thread::spawn(move || {
                        if let Err(error) = tray_stop(&id) {
                            eprintln!("bandeja: no se pudo parar {id}: {error:#}");
                        }
                    });
                });
                items.push(
                    SubMenu {
                        label: game.name.clone(),
                        submenu: vec![launch, stop],
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }

        items.push(MenuItem::Separator);
        let mut monitor_items: Vec<MenuItem<Self>> = Vec::new();
        if self.monitors.is_empty() {
            monitor_items.push(
                StandardItem {
                    label: i18n::t(
                        "No hay perfiles de monitores",
                        "No hi ha perfils de monitors",
                        "No monitor profiles",
                    )
                    .to_string(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        } else {
            for profile in &self.monitors {
                let app = self.app.clone();
                let id = profile.id.clone();
                monitor_items.push(
                    CheckmarkItem {
                        label: profile.name.replace('_', "__"),
                        checked: self.active_monitor.as_deref() == Some(profile.id.as_str()),
                        activate: Box::new(move |_: &mut NativeTray| {
                            let app = app.clone();
                            let id = id.clone();
                            std::thread::spawn(move || {
                                let result = monitors::apply_profile(&id);
                                match result {
                                    Ok(name) => {
                                        notify_send(
                                            i18n::t(
                                                "Monitores",
                                                "Pantalles",
                                                "Screens",
                                            ),
                                            &format!(
                                                "{}: {name}",
                                                i18n::t(
                                                    "Perfil aplicado",
                                                    "Perfil aplicat",
                                                    "Profile applied",
                                                )
                                            ),
                                        );
                                    }
                                    Err(error) => notify_send(
                                        i18n::t(
                                            "No se pudo aplicar el perfil",
                                            "No s'ha pogut aplicar el perfil",
                                            "Could not apply the profile",
                                        ),
                                        &error,
                                    ),
                                }
                                refresh_tray(&app);
                                let _ = app.emit("monitors-changed", ());
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }
        monitor_items.push(MenuItem::Separator);
        let open_monitors_app = self.app.clone();
        monitor_items.push(
            StandardItem {
                label: i18n::t("Abrir Monitores", "Obre Pantalles", "Open Screens").to_string(),
                activate: Box::new(move |_| {
                    show_main(&open_monitors_app);
                    let _ = open_monitors_app.emit("open-monitors", ());
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            SubMenu {
                label: i18n::t("Monitores", "Pantalles", "Screens").to_string(),
                submenu: monitor_items,
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        items.push(
            SubMenu {
                label: i18n::t("Aplicaciones", "Aplicacions", "Applications").to_string(),
                submenu: vec![
                    tray_app_item(
                        "Abrir CrewChief",
                        "Obre CrewChief",
                        "Open CrewChief",
                        AppKind::CrewChief,
                        true,
                    ),
                    tray_app_item(
                        "Cerrar CrewChief",
                        "Tanca CrewChief",
                        "Close CrewChief",
                        AppKind::CrewChief,
                        false,
                    ),
                    tray_app_item(
                        "Abrir SimHub",
                        "Obre SimHub",
                        "Open SimHub",
                        AppKind::SimHub,
                        true,
                    ),
                    tray_app_item(
                        "Cerrar SimHub",
                        "Tanca SimHub",
                        "Close SimHub",
                        AppKind::SimHub,
                        false,
                    ),
                ],
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        let quit_app = self.app.clone();
        items.push(
            StandardItem {
                label: i18n::t("Salir", "Sortir", "Quit").to_string(),
                activate: Box::new(move |_| {
                    QUITTING.store(true, Ordering::Relaxed);
                    let app = quit_app.clone();
                    std::thread::spawn(move || {
                        cleanup_before_exit();
                        release_single_instance();
                        logs::info("quit", "saliendo de ETOL");
                        app.exit(0);
                    });
                }),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

fn tray_games(cfg: &Config) -> Vec<TrayGame> {
    detect::GAMES
        .iter()
        .filter_map(|def| {
            let game = cfg.games.get(def.id)?;
            game.installed.then(|| TrayGame {
                id: def.id.to_string(),
                name: game.name.clone(),
            })
        })
        .collect()
}

/// Registra la bandeja nativa. Devuelve `false` si el escritorio no tiene un
/// host StatusNotifier (sin extension en GNOME, sin barra con bandeja, etc.).
fn spawn_native_tray(app: &tauri::AppHandle, cfg: &Config) -> bool {
    let tray = NativeTray {
        app: app.clone(),
        games: tray_games(cfg),
        monitors: tray_monitors(cfg),
        active_monitor: active_monitor_id(cfg),
    };
    match tray.spawn() {
        Ok(handle) => {
            *native_tray().lock().unwrap_or_else(|error| error.into_inner()) = Some(handle);
            true
        }
        Err(error) => {
            eprintln!("aviso: no se pudo crear la bandeja: {error}");
            logs::warn("gui", format!("bandeja no disponible: {error}"));
            false
        }
    }
}

/// Si la barra del escritorio arranca después que ETOL (habitual en niri),
/// reintenta registrar la bandeja durante un minuto.
fn retry_native_tray(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_secs(5));
            let cfg = Config::load().unwrap_or_else(|_| detect::detect());
            let tray = NativeTray {
                app: app.clone(),
                games: tray_games(&cfg),
                monitors: tray_monitors(&cfg),
                active_monitor: active_monitor_id(&cfg),
            };
            if let Ok(handle) = tray.spawn() {
                *native_tray().lock().unwrap_or_else(|error| error.into_inner()) = Some(handle);
                if let Some(state) = app.try_state::<TrayState>() {
                    state.ready.store(true, Ordering::Relaxed);
                    if let Ok(mut key) = state.key.lock() {
                        key.clear();
                    }
                }
                logs::info("gui", "bandeja: disponible tras reintentar");
                refresh_tray(&app);
                return;
            }
        }
        logs::warn("gui", "bandeja: el escritorio no ofrece StatusNotifier");
    });
}

fn show_main(app: &tauri::AppHandle) {
    // En Hyprland las apps flotantes pueden estar ocultas en un workspace
    // especial; al llamar a ETOL desde la bandeja se restauran todas.
    hyprland::reveal_apps();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tray_launch(game: &str) -> Result<()> {
    let cfg = Config::load()?;
    if !cfg.games.get(game).map(|game| game.installed).unwrap_or(false) {
        bail!("el juego {game} no esta instalado");
    }
    with_watcher(|watcher| watcher.note_manual_start(game));
    if let Err(error) = launch::spawn(&cfg, game, Mode::Todo, cfg.hf8_disabled(), &[]) {
        with_watcher(|watcher| watcher.cancel_manual_start());
        return Err(error);
    }
    Ok(())
}

fn tray_stop(game: &str) -> Result<()> {
    let cfg = Config::load()?;
    if !cfg.games.get(game).map(|game| game.installed).unwrap_or(false) {
        bail!("el juego {game} no esta instalado");
    }
    let report = launch::stop_all(&cfg, game);
    with_watcher(|watcher| watcher.note_manual_stop(game));
    if !report.all_ok() {
        bail!("el puente o alguna aplicacion no se pudo cerrar");
    }
    Ok(())
}

/// Juego al que afecta una accion del vigilante (si tiene uno).
fn action_game(action: &Action) -> Option<&str> {
    match action {
        Action::StopBridge(game) | Action::StartBridge(game) => Some(game),
        Action::StartApp(game, _) => Some(game),
        Action::StopApps(game) => Some(game),
    }
}

/// Ejecuta las acciones del vigilante y deja constancia en el log.
fn run_daemon_actions(app: &tauri::AppHandle, actions: Vec<Action>) {
    let Ok(cfg) = Config::load() else {
        logs::warn("daemon", "no se pudo leer la configuracion; acciones descartadas");
        return;
    };

    let mut last_app: Option<Instant> = None;
    for action in actions {
        // Si el usuario acaba de pulsar «Lanzar», el script ya esta levantando
        // el puente y las apps: el vigilante no debe duplicarlo.
        let manual = action_game(&action)
            .map(|game| with_watcher(|watcher| watcher.manual_active(game)))
            .unwrap_or(false);
        // La ventana de arranque manual solo evita duplicar arranques. Los
        // parados deben ejecutarse siempre: si el juego se cierra dentro de
        // esos 90 s, las apps tambien tienen que cerrarse.
        if manual && matches!(action, Action::StartBridge(_) | Action::StartApp(_, _)) {
            logs::info(
                "daemon",
                format!(
                    "{}: arranque manual en curso; no duplico",
                    action_game(&action).unwrap_or("etol")
                ),
            );
            continue;
        }
        match action {
            Action::StopBridge(game) => {
                if !bridge_running(&game) {
                    logs::info("daemon", format!("{game}: el puente ya estaba parado"));
                } else {
                    match launch::stop_bridge(&cfg, &game) {
                        Ok(detail) => logs::info(
                            "daemon",
                            format!(
                                "{game}: {}",
                                detail.lines().next().unwrap_or("puente parado")
                            ),
                        ),
                        Err(error) => logs::warn("daemon", format!("{game}: {error:#}")),
                    }
                    wait_until(Duration::from_secs(10), Duration::from_millis(300), || {
                        !bridge_running(&game)
                    });
                }
            }
            Action::StopApps(game) => {
                for report in launch::stop_apps_for(&cfg, &game) {
                    logs::info(
                        "daemon",
                        format!(
                            "{}: {} ({})",
                            report.app,
                            if report.closed {
                                "cerrado"
                            } else {
                                "sigue abierto"
                            },
                            report.detail
                        ),
                    );
                }
                last_app = None;
            }
            Action::StartBridge(game) => {
                // Un solo puente a la vez: retirar cualquier otro que SIGA vivo.
                for def in detect::GAMES {
                    if def.id != game && bridge_running(def.id) {
                        if let Err(error) = launch::stop_bridge(&cfg, def.id) {
                            logs::warn("daemon", format!("{}: {error:#}", def.id));
                        }
                        wait_until(Duration::from_secs(10), Duration::from_millis(300), || {
                            !bridge_running(def.id)
                        });
                    }
                }

                if bridge_running(&game) {
                    logs::info("daemon", format!("{game}: puente ya activo"));
                } else {
                    match launch::spawn(&cfg, &game, Mode::Puente, cfg.hf8_disabled(), &[]) {
                        Ok(launched) => logs::info(
                            "daemon",
                            format!(
                                "{game}: puente lanzado (pid {}, log {})",
                                launched.pid, launched.log
                            ),
                        ),
                        Err(error) => logs::error("daemon", format!("{game}: {error:#}")),
                    }
                }

                let port = detect::game_def(&game).map(|def| def.port).unwrap_or(0);
                let ready = wait_until(
                    DAEMON_BRIDGE_TIMEOUT,
                    Duration::from_millis(500),
                    || bridge_running(&game) && (port == 0 || state::udp_in_use(port)),
                );
                if ready {
                    logs::info("daemon", format!("{game}: puente listo"));
                } else {
                    logs::warn(
                        "daemon",
                        format!(
                            "{game}: el puente no publico el puerto {port} a tiempo; sigo con las apps"
                        ),
                    );
                }
            }
            Action::StartApp(game, kind) => {
                if let Some(last) = last_app {
                    let gap = DAEMON_APP_GAP.saturating_sub(last.elapsed());
                    if !gap.is_zero() {
                        std::thread::sleep(gap);
                    }
                }
                match launch::start_app(&cfg, kind) {
                    Ok(_) => logs::info("daemon", format!("{game}: {} abierto", kind.name())),
                    Err(error) => {
                        let text = format!("{error:#}");
                        if text.contains("ya esta en marcha") {
                            logs::info(
                                "daemon",
                                format!("{game}: {} ya estaba abierto", kind.name()),
                            );
                        } else {
                            logs::error(
                                "daemon",
                                format!("{game}: {}: {text}", kind.name()),
                            );
                        }
                    }
                }
                last_app = Some(Instant::now());
            }
        }
        refresh_tray(app);
    }
}

/// Hilo de fondo: cada segundo mira si hay un simulador abierto y reacciona.
fn spawn_daemon(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        logs::info("daemon", "vigilante iniciado");
        let mut overlay_on = kwin::status() == kwin::Status::Enabled;
        let mut overlay_error = false;
        // Ultimo estado (escritorio Hyprland, opcion activa) aplicado.
        let mut hypr_key: Option<(String, bool)> = None;
        let mut hypr_error = false;
        // La configuracion solo se relee cuando cambia el fichero.
        let mut cached: Option<(Option<std::time::SystemTime>, Arc<Config>)> = None;
        let mut last_diag: Option<std::time::Instant> = None;
        let mut app_placement = etol::app_placement::AppPlacement::new();

        // Al arrancar no deben quedar puentes de una sesion anterior. Si el
        // juego esta abierto, su puente se conserva; los demas se paran.
        if let Ok(cfg) = Config::load() {
            etol::window_rules::sync_saved(&cfg);
            if cfg.daemon.enabled {
                let running = daemon::running_games(&cfg);
                let running_ids: Vec<&str> = running.iter().map(|def| def.id).collect();
                for def in detect::GAMES {
                    if !running_ids.contains(&def.id) && bridge_running(def.id) {
                        logs::info(
                            "daemon",
                            format!("{}: puente de una sesion anterior; lo paro", def.id),
                        );
                        if let Err(error) = launch::stop_bridge(&cfg, def.id) {
                            logs::warn("daemon", format!("{}: {error:#}", def.id));
                        }
                        if cfg.daemon.close_apps {
                            launch::stop_apps_for(&cfg, def.id);
                        }
                    }
                }
            }
        }

        loop {
            std::thread::sleep(DAEMON_TICK);
            if QUITTING.load(Ordering::Relaxed) {
                break;
            }
            let stamp = std::fs::metadata(config::config_path())
                .and_then(|meta| meta.modified())
                .ok();
            let cfg: Arc<Config> = match &cached {
                Some((cached_stamp, cfg)) if *cached_stamp == stamp => Arc::clone(cfg),
                _ => match Config::load() {
                    Ok(cfg) => {
                        let cfg = Arc::new(cfg);
                        cached = Some((stamp, Arc::clone(&cfg)));
                        cfg
                    }
                    Err(error) => {
                        logs::warn("daemon", format!("config: {error:#}"));
                        continue;
                    }
                },
            };

            // Un solo barrido de /proc por tick: lo usan las reglas y el vigilante.
            let running = daemon::running_games(&cfg);
            app_placement.tick(&cfg, &running);
            if running.is_empty()
                && last_diag
                    .map(|at: std::time::Instant| at.elapsed() > Duration::from_secs(60))
                    .unwrap_or(true)
            {
                let candidates = daemon::undiscovered(&cfg);
                if !candidates.is_empty() {
                    for (game, cmdline) in candidates {
                        let short: String = cmdline.chars().take(160).collect();
                        logs::warn(
                            "daemon",
                            format!("{game}: proceso no reconocido: {short}"),
                        );
                    }
                    last_diag = Some(std::time::Instant::now());
                }
            }
            if cfg.system.is_hyprland() {
                // Hyprland permite reglas persistentes en Lua: se escriben una
                // vez por cambio de opcion/escritorio y Hyprland recarga solo.
                let key = (cfg.system.desktop.clone(), cfg.overlays.hyprland);
                if hypr_key.as_ref() != Some(&key) {
                    match hyprland::sync(cfg.overlays.hyprland) {
                        Ok(()) => {
                            hypr_error = false;
                            logs::info(
                                "hyprland",
                                format!(
                                    "reglas de ventana: {}",
                                    if cfg.overlays.hyprland {
                                        "activadas"
                                    } else {
                                        "desactivadas"
                                    }
                                ),
                            );
                        }
                        Err(error) => {
                            if !hypr_error {
                                logs::warn(
                                    "hyprland",
                                    format!(
                                        "no se pudieron {} las reglas: {error:#}",
                                        if cfg.overlays.hyprland {
                                            "activar"
                                        } else {
                                            "desactivar"
                                        }
                                    ),
                                );
                                hypr_error = true;
                            }
                        }
                    }
                    hypr_key = Some(key);
                }
            } else {
                if hypr_key.is_some() {
                    hyprland::disable_if_exists();
                    hypr_key = None;
                }
                let desired = cfg.overlays.kwin && !running.is_empty();
                if desired != overlay_on {
                    match kwin::set_enabled(desired) {
                        Ok(()) => {
                            overlay_on = desired;
                            overlay_error = false;
                            logs::info(
                                "kwin",
                                format!(
                                    "dashboards sobre el juego: {}",
                                    if desired { "activados" } else { "desactivados" }
                                ),
                            );
                        }
                        Err(error) => {
                            if !overlay_error {
                                logs::warn(
                                    "kwin",
                                    format!(
                                        "no se pudo {} la regla de overlays: {error:#}",
                                        if desired { "activar" } else { "desactivar" }
                                    ),
                                );
                                overlay_error = true;
                            }
                        }
                    }
                }
            }

            let actions = with_watcher(|watcher| {
                watcher.tick_with(&cfg, Instant::now(), &running)
            });
            if actions.is_empty() {
                continue;
            }
            logs::info("daemon", format!("acciones: {actions:?}"));
            run_daemon_actions(&app, actions);
        }
    });
}

/// Para los puentes y cierra SimHub/CrewChief antes de salir de la app.
fn cleanup_before_exit() {
    if CLEANED.swap(true, Ordering::SeqCst) {
        return;
    }
    QUITTING.store(true, Ordering::Relaxed);
    // Las reglas de overlays no deben quedar activas sin ETOL.
    kwin::disable_if_exists();
    hyprland::disable_if_exists();

    let Ok(cfg) = Config::load() else {
        logs::warn("quit", "no se pudo leer la configuracion; salgo sin limpiar");
        return;
    };

    logs::capture_run(&cfg.bridge.run_base);

    for def in detect::GAMES {
        let running = state::any_matching(&def.bridge_needle())
            || state::any_matching(&format!("{}_bridge_watchdog", def.id));
        if !running {
            continue;
        }
        match launch::stop_bridge(&cfg, def.id) {
            Ok(detail) => logs::info(
                "quit",
                format!(
                    "{}: {}",
                    def.id,
                    detail.lines().next().unwrap_or("puente parado")
                ),
            ),
            Err(error) => logs::warn("quit", format!("{}: {error:#}", def.id)),
        }
    }

    for report in launch::stop_apps(&cfg) {
        if !report.closed {
            logs::warn(
                "quit",
                format!("{}: sigue abierto ({})", report.app, report.detail),
            );
        }
    }
}

/// Clave del menu: cambia cuando cambian juegos, perfiles de monitores o idioma.
fn tray_key(cfg: &Config) -> String {
    let games = detect::GAMES
        .iter()
        .filter_map(|def| {
            let game = cfg.games.get(def.id)?;
            game.installed.then(|| format!("{}:{}", def.id, game.name))
        })
        .collect::<Vec<_>>()
        .join("|");
    let monitors = cfg
        .monitors
        .profiles
        .iter()
        .map(|profile| {
            format!(
                "{}:{}:{}",
                profile.id,
                profile.name,
                profile.backends.join(",")
            )
        })
        .collect::<Vec<_>>()
        .join("|");
    let active_monitor = active_monitor_id(cfg).unwrap_or_default();
    let usage = cfg
        .monitors
        .profile_usage
        .iter()
        .map(|(id, uses)| format!("{id}:{uses}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{}|{}|{}|{}|{}|{}",
        games,
        monitors,
        active_monitor,
        usage,
        cfg.monitors.share_last_profile,
        i18n::code(i18n::current())
    )
}

/// Reconstruye el menu si cambiaron los juegos o los perfiles de monitores.
///
/// ksni debe hacer `block_on` para actualizar el menu; hacerlo desde el hilo
/// async de Tauri provoca un panic ("Cannot start a runtime from within a
/// runtime") y el menu se queda con los datos anteriores. Por eso la
/// actualizacion se hace en un hilo propio y serializada.
fn refresh_tray(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    if !state.ready.load(Ordering::Relaxed) {
        return;
    }
    let cfg = Config::load().unwrap_or_else(|_| detect::detect());
    let key = tray_key(&cfg);
    let unchanged = match state.key.lock() {
        Ok(current) => *current == key,
        Err(_) => return,
    };
    if unchanged {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _guard = TRAY_UPDATE_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        refresh_tray_now(&app);
    });
}

fn refresh_tray_now(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    if !state.ready.load(Ordering::Relaxed) {
        return;
    }

    let cfg = Config::load().unwrap_or_else(|_| detect::detect());
    let key = tray_key(&cfg);
    let mut current = match state.key.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    if *current == key {
        return;
    }

    let games = tray_games(&cfg);
    let monitors_now = tray_monitors(&cfg);
    let active_monitor = active_monitor_id(&cfg);
    let handle = {
        let guard = native_tray().lock().unwrap_or_else(|error| error.into_inner());
        guard.as_ref().cloned()
    };
    let Some(handle) = handle else {
        return;
    };
    if handle
        .update(|tray| {
            tray.games = games;
            tray.monitors = monitors_now;
            tray.active_monitor = active_monitor;
        })
        .is_some()
    {
        *current = key;
    }
}

#[derive(Serialize)]
struct ScriptPreview {
    key: String,
    path: String,
    content: String,
}

#[derive(Serialize)]
struct ScriptRun {
    ok: bool,
    code: Option<i32>,
    path: String,
    output: String,
}

/// Devuelve el script de sistema tal y como se ejecutaria (para inspeccionarlo).
#[tauri::command]
async fn script_preview(key: String) -> Result<ScriptPreview, String> {
    blocking(move || {
        let path = etol::payload::system_script(&key)
            .with_context(|| format!("no existe el script «{key}»; pulsa Redetectar"))?;
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("no se pudo leer {}", path.display()))?;
        Ok(ScriptPreview {
            key,
            path: path.display().to_string(),
            content,
        })
    })
    .await
}

#[derive(Serialize)]
struct SetupProgress {
    percent: u8,
    stage: String,
}

/// Lee el progreso que el script deja en `logs/setup-<clave>.progress`.
#[tauri::command]
fn setup_progress(key: String) -> SetupProgress {
    let path = logs::dir().join(format!("setup-{key}.progress"));
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let (percent, stage) = text
        .split_once('|')
        .map(|(value, stage)| (value.trim().parse::<u8>().unwrap_or(0).min(100), stage.trim()))
        .unwrap_or((0, ""));
    SetupProgress {
        percent,
        stage: stage.to_string(),
    }
}

/// Guarda la salida de un script en `logs/` para poder revisarla después.
fn save_script_output(kind: &str, key: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let path = logs::dir().join(format!("{kind}-{key}.log"));
    match std::fs::write(&path, text) {
        Ok(()) => logs::info(kind, format!("{key}: salida en {}", path.display())),
        Err(error) => logs::warn(
            kind,
            format!("{key}: no se pudo guardar la salida: {error}"),
        ),
    }
}

/// Resumen legible de las últimas líneas de un script fallido.
fn script_error_summary(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let start = lines.len().saturating_sub(8);
    let mut summary = lines[start..].join(" | ");
    if summary.chars().count() > 700 {
        summary = summary.chars().take(700).collect::<String>() + "…";
    }
    summary
}

/// Ejecuta un script de sistema y devuelve su salida completa.
///
/// Los instaladores abren su propia ventana; el comando espera a que el
/// script termine (puede tardar varios minutos).
#[tauri::command]
async fn run_setup_script(key: String) -> Result<ScriptRun, String> {
    blocking(move || {
        let path = etol::payload::system_script(&key)
            .with_context(|| format!("no existe el script «{key}»; pulsa Redetectar"))?;
        logs::info(
            "setup",
            format!("ejecutando {} ({key})", path.display()),
        );
        let progress = logs::dir().join(format!("setup-{key}.progress"));
        let _ = std::fs::remove_file(&progress);
        let mut command = Command::new("bash");
        command
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .env("ETOL_PROGRESS_FILE", &progress);
        launch::clean_child_env(&mut command);
        let output = command
            .output()
            .with_context(|| format!("no se pudo ejecutar {}", path.display()))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        let ok = output.status.success();
        save_script_output("setup", &key, &text);
        logs::info(
            "setup",
            format!("{key}: {}", if ok { "ok" } else { "error" }),
        );
        if !ok {
            let summary = script_error_summary(&text);
            if !summary.is_empty() {
                logs::error("setup", format!("{key}: {summary}"));
            }
        }
        Ok(ScriptRun {
            ok,
            code: output.status.code(),
            path: path.display().to_string(),
            output: text,
        })
    })
    .await
}

#[derive(Serialize)]
struct GameConfigRun {
    ok: bool,
    code: Option<i32>,
    script: String,
    output: String,
    warnings: Vec<String>,
}

/// Avisos que deben verse en la ventana del engranaje (no solo en el log).
fn lmu_config_warnings(cfg: &Config) -> Vec<String> {
    let mut warnings = Vec::new();
    let Some(game) = cfg.games.get("lmu") else {
        return warnings;
    };
    let Some(dir) = &game.path else {
        return warnings;
    };

    fn entry_enabled(path: &std::path::Path, key: &str) -> bool {
        let Ok(text) = std::fs::read_to_string(path) else {
            return false;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return false;
        };
        value
            .get(key)
            .and_then(|entry| entry.get(" Enabled"))
            .and_then(|value| value.as_u64())
            .map(|value| value == 1)
            .unwrap_or(false)
    }

    fn plugin_enabled(path: &std::path::Path) -> bool {
        // CrewChief 4.18+ reutiliza el plugin de rFactor 2 para LMU; las
        // versiones anteriores esperaban LMU.3.8. Vale cualquiera de los dos.
        ["rFactor2SharedMemoryMapPlugin64.dll", "LMU.3.8.SharedMemoryMapPlugin.dll"]
            .iter()
            .any(|key| entry_enabled(path, key))
    }

    let player = dir.join("UserData/player/CustomPluginVariables.JSON");
    let global = dir.join("Plugins/CustomPluginVariables.JSON");
    if !plugin_enabled(&player) && !plugin_enabled(&global) {
        warnings.push(
            "No se pudo activar el plugin de memoria compartida en LMU. \
             Actívalo en el juego o revisa los permisos de la carpeta."
                .to_string(),
        );
    }

    let lmu_dll = [
        "Plugins/LMU.3.8.SharedMemoryMapPlugin.dll",
        "Bin64/Plugins/LMU.3.8.SharedMemoryMapPlugin.dll",
    ]
    .iter()
    .any(|rel| dir.join(rel).is_file());
    if !lmu_dll {
        warnings.push(
            "El juego no tiene LMU.3.8.SharedMemoryMapPlugin.dll; \
             pulsa de nuevo el engranaje para copiarlo desde ETOL."
                .to_string(),
        );
    }

    let running = state::running_drive_exe("Le Mans Ultimate.exe")
        .iter()
        .any(|proc| !proc.cmdline.contains("lmu_mirror") && !proc.cmdline.contains("/tmp/etol"));
    if running {
        warnings.push(
            "LMU está abierto. Si el plugin SMMP no estaba activo antes, cierra LMU y \
             vuelve a abrirlo para que lo cargue; si no, CrewChief no tendrá datos."
                .to_string(),
        );
    }
    warnings
}

/// Aplica solo la configuracion del juego (sin arrancar el puente ni apps).
#[tauri::command]
async fn configure_game(game: String) -> Result<GameConfigRun, String> {
    blocking(move || {
        let cfg = Config::load()?;
        detect::game_def(&game)
            .with_context(|| format!("juego desconocido: {game}"))?;
        let links = detect::links::ensure(&cfg);
        detect::links::log_report(&links);
        let app_dir = cfg
            .app_dir()
            .context("no se conoce la carpeta de scripts; usa Redetectar")?;
        let script = app_dir.join("configurar_juego.sh");
        if !script.is_file() {
            bail!("no existe {}", script.display());
        }

        logs::info(
            "config",
            format!("{game}: {}", script.display()),
        );
        let mut command = Command::new("bash");
        command
            .arg(&script)
            .arg(&game)
            .stdin(Stdio::null());
        for (key, value) in launch::env_for(&cfg, &game) {
            command.env(key, value);
        }
        launch::clean_child_env(&mut command);

        let output = command
            .output()
            .with_context(|| format!("no se pudo ejecutar {}", script.display()))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        let ok = output.status.success();
        save_script_output("config", &game, &text);
        if ok {
            // El engranaje deja de estar rojo en cuanto la configuracion pasa.
            status::mark_configured(&cfg, &game);
        }
        logs::info(
            "config",
            format!("{game}: {}", if ok { "ok" } else { "error" }),
        );
        if !ok {
            let summary = script_error_summary(&text);
            if !summary.is_empty() {
                logs::error("config", format!("{game}: {summary}"));
            }
        }
        let mut warnings = if game.eq_ignore_ascii_case("lmu") {
            lmu_config_warnings(&cfg)
        } else {
            Vec::new()
        };
        let native = detect::game_def(&game)
            .map(|def| def.native)
            .unwrap_or(false);
        if !game.eq_ignore_ascii_case("lmu")
            && !native
            && cfg
                .games
                .get(&game)
                .map(|state| state.wine.is_none())
                .unwrap_or(false)
        {
            let name = detect::game_def(&game)
                .map(|def| def.name)
                .unwrap_or(game.as_str());
            warnings.push(format!(
                "No se detectó el Proton de {name}. Se usará el wine de Bottles para configurar; si el puente no lee la memoria del juego, revisa el runner del juego en Steam."
            ));
        }
        Ok(GameConfigRun {
            ok,
            code: output.status.code(),
            script: script.display().to_string(),
            output: text,
            warnings,
        })
    })
    .await
}

#[tauri::command]
async fn window_rule_setup() -> Result<etol::window_rules::WindowRuleSetup, String> {
    blocking(etol::window_rules::setup).await
}

#[tauri::command]
async fn window_rule_monitors(desktop: String) -> Result<etol::window_rules::MonitorsResult, String> {
    blocking(move || Ok(etol::window_rules::monitors(&desktop))).await
}

#[tauri::command]
async fn save_window_rule(
    rule: etol::config::WindowRuleConfig,
) -> Result<etol::window_rules::SaveRuleResult, String> {
    blocking(move || etol::window_rules::save_rule(rule)).await
}

#[tauri::command]
async fn delete_window_rule(
    desktop: String,
    game: String,
) -> Result<etol::window_rules::DeleteRuleResult, String> {
    blocking(move || etol::window_rules::delete_rule(&desktop, &game)).await
}

// ---------------------------------------------------------------------------
// Monitores
// ---------------------------------------------------------------------------

#[tauri::command]
async fn monitor_state() -> Result<monitors::MonitorState, String> {
    blocking(|| Ok(monitors::build_state())).await
}

#[tauri::command]
async fn monitor_save_profile(
    app: tauri::AppHandle,
    profile: monitors::ProfileInput,
) -> Result<monitors::MonitorState, String> {
    let state = blocking(move || {
        monitors::rename_or_add_profile(profile).map_err(anyhow::Error::msg)?;
        Ok(monitors::build_state())
    })
    .await?;
    refresh_tray(&app);
    Ok(state)
}

#[tauri::command]
async fn monitor_delete_profile(
    app: tauri::AppHandle,
    id: String,
) -> Result<monitors::MonitorState, String> {
    let state = blocking(move || {
        monitors::delete_profile(&id).map_err(anyhow::Error::msg)?;
        Ok(monitors::build_state())
    })
    .await?;
    refresh_tray(&app);
    Ok(state)
}

#[tauri::command]
async fn monitor_apply_profile(
    app: tauri::AppHandle,
    id: String,
) -> Result<monitors::MonitorState, String> {
    let result = blocking(move || monitors::apply_profile(&id).map_err(anyhow::Error::msg)).await;
    match result {
        Ok(name) => {
            notify_send(
                i18n::t("Monitores", "Pantalles", "Screens"),
                &format!(
                    "{}: {name}",
                    i18n::t("Perfil aplicado", "Perfil aplicat", "Profile applied")
                ),
            );
        }
        Err(error) => {
            notify_send(
                i18n::t(
                    "No se pudo aplicar el perfil",
                    "No s'ha pogut aplicar el perfil",
                    "Could not apply the profile",
                ),
                &error,
            );
            return Err(error);
        }
    }
    let state = blocking(|| Ok(monitors::build_state())).await?;
    refresh_tray(&app);
    let _ = app.emit("monitors-changed", ());
    Ok(state)
}

#[tauri::command]
async fn monitor_reconfigure() -> Result<monitors::MonitorState, String> {
    let result = blocking(|| {
        let outputs = monitors::read_outputs().map_err(anyhow::Error::msg)?;
        monitors::force_reconfigure(&outputs).map_err(anyhow::Error::msg)
    })
    .await;
    match result {
        Ok(()) => notify_send(
            i18n::t("Monitores", "Pantalles", "Screens"),
            i18n::t(
                "Pantallas reconfiguradas",
                "Pantalles reconfigurades",
                "Screens reconfigured",
            ),
        ),
        Err(error) => {
            notify_send(
                i18n::t(
                    "No se pudieron reconfigurar las pantallas",
                    "No s'han pogut reconfigurar les pantalles",
                    "Could not reconfigure the screens",
                ),
                &error,
            );
            return Err(error);
        }
    }
    blocking(|| Ok(monitors::build_state())).await
}

#[tauri::command]
async fn monitor_renumber() -> Result<monitors::MonitorState, String> {
    blocking(|| {
        let outputs = monitors::read_outputs().map_err(anyhow::Error::msg)?;
        monitors::refresh_map(&outputs, true).map_err(anyhow::Error::msg)?;
        Ok(monitors::build_state())
    })
    .await
}

#[tauri::command]
async fn open_monitor_settings() -> Result<(), String> {
    blocking(|| monitors::open_display_settings().map_err(anyhow::Error::msg)).await
}

#[tauri::command]
async fn port_check_plan(port: u16) -> Result<portcheck::PortCheckPlan, String> {
    blocking(move || portcheck::plan(port)).await
}

#[tauri::command]
async fn open_port_check(port: u16) -> Result<portcheck::PortCheckPlan, String> {
    blocking(move || portcheck::open(port)).await
}

#[tauri::command]
async fn port_check_result(port: u16) -> Result<Option<portcheck::PortCheckResult>, String> {
    blocking(move || Ok(portcheck::result(port))).await
}

#[tauri::command]
async fn firewall_open_plan(port: u16) -> Result<portcheck::FirewallOpenPlan, String> {
    blocking(move || portcheck::open_plan(port)).await
}

#[tauri::command]
async fn open_firewall_port(port: u16) -> Result<String, String> {
    blocking(move || portcheck::open_firewall(port)).await
}

/// Evita dos instancias de la interfaz: cada una tendria su propio vigilante.
///
/// Usa un fichero con el PID. Si el proceso anterior ya no existe (o reciclo
/// el PID), se considera rancio y se reescribe.
fn acquire_single_instance() -> bool {
    let path = config::root().join("etol-gui.lock");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                let _ = writeln!(file, "{}", std::process::id());
                return true;
            }
            Err(_) => {
                let alive = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.trim().parse::<u32>().ok())
                    .map(|pid| {
                        let dir = format!("/proc/{pid}");
                        std::path::Path::new(&dir).is_dir()
                            && std::fs::read(format!("{dir}/cmdline"))
                                .map(|raw| {
                                    String::from_utf8_lossy(&raw).contains("etol-gui")
                                })
                                .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if alive {
                    return false;
                }
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    true
}

fn release_single_instance() {
    let _ = std::fs::remove_file(config::root().join("etol-gui.lock"));
}

fn main() {
    etol::sanitize_env();
    logs::init();

    // Cualquier panico (incluido el de libappindicator al crear la bandeja)
    // queda registrado en el log diario, no solo en la terminal.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        logs::error("panic", info.to_string());
        previous_hook(info);
    }));

    if !acquire_single_instance() {
        eprintln!("ETOL ya esta abierto: usando la ventana existente.");
        logs::info("gui", "segunda instancia ignorada");
        return;
    }
    logs::info("gui", "arranque de la interfaz");
    // Lo pone la entrada XDG de autostart: al iniciar sesion ETOL debe quedarse
    // en la bandeja, sin abrir la ventana encima de lo que estes haciendo.
    let start_hidden = std::env::args().any(|arg| arg == "--autostart");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let info = payload::ensure();
            if info.ok {
                if let Some(dir) = &info.dir {
                    eprintln!("usando scripts en {dir}");
                    logs::info("payload", format!("usando scripts en {dir}"));
                    detect::set_app_dir_override(PathBuf::from(dir));
                }
            } else {
                eprintln!("error: {}", info.detail);
                logs::error("payload", &info.detail);
                if let Some(fix) = &info.fix {
                    eprintln!("  -> {fix}");
                    logs::info("payload", format!("arreglo: {fix}"));
                }
            }

            // Icono de grupo de SimHub + CrewChief: sin esto KDE muestra solo
            // el icono de CrewChief en equipos nuevos.
            grupo::ensure();

            // Entradas de autostart antiguas (sin --autostart): se actualizan
            // para que el arranque con la sesion se quede en la bandeja.
            autostart::upgrade_if_needed();

            let cfg = Config::load().unwrap_or_else(|error| {
                logs::warn("gui", format!("configuracion no valida ({error}); redetecto"));
                detect::detect()
            });
            logs::info("gui", "configuracion cargada");
            logs::capture_run(&cfg.bridge.run_base);
            let key = tray_key(&cfg);
            let ready = spawn_native_tray(app.handle(), &cfg);
            logs::info(
                "gui",
                format!("bandeja: {}", if ready { "disponible" } else { "no disponible" }),
            );
            app.manage(TrayState {
                ready: AtomicBool::new(ready),
                key: Mutex::new(if ready { key } else { String::new() }),
            });
            if !ready {
                retry_native_tray(app.handle().clone());
            }

            // Sin bandeja no se oculta: el usuario no tendria forma de abrir la
            // ventana. Con bandeja, el arranque automatico es silencioso.
            if start_hidden && ready {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
                logs::info("gui", "arranque automatico: ventana en la bandeja");
            }

            // Hyprland, niri, KDE y GNOME: al arrancar con la sesion se
            // reaplica el ultimo perfil elegido.
            if start_hidden {
                std::thread::spawn(monitors::restore_last_profile_on_startup);
            }

            spawn_daemon(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let has_tray = window
                    .app_handle()
                    .try_state::<TrayState>()
                    .map(|state| state.ready.load(Ordering::Relaxed))
                    .unwrap_or(false);
                if has_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            detect,
            get_config,
            set_config,
            detect_system,
            autostart_status,
            set_autostart,
            status,
            doctor_report,
            fix_locks,
            launch,
            stop,
            start_app,
            start_app_for_game,
            stop_app,
            install_ffbhub,
            install_dcpedals,
            configure_hf8,
            fix_usb_access,
            fix_dcpedals_access,
            set_fanatec_setting,
            fix_fanatec_access,
            fix_fanatec_hidraw,
            set_fanatec_profile,
            copy_fanatec_profile,
            apply_fanatec_profile,
            save_fanatec_profile_file,
            load_fanatec_profile_file,
            env_preview,
            open_path,
            open_guide,
            script_preview,
            run_setup_script,
            setup_progress,
            configure_game,
            window_rule_setup,
            window_rule_monitors,
            save_window_rule,
            delete_window_rule,
            monitor_state,
            monitor_save_profile,
            monitor_delete_profile,
            monitor_apply_profile,
            monitor_reconfigure,
            monitor_renumber,
            open_monitor_settings,
            port_check_plan,
            open_port_check,
            port_check_result,
            firewall_open_plan,
            open_firewall_port
        ])
        .build(tauri::generate_context!())
        .expect("error al iniciar la interfaz de etol")
        .run(|_app, event| {
            // Alt+F4, cierre de sesion o salida desde la bandeja: en todos los
            // casos se paran los puentes y se desactivan las reglas de overlays.
            if matches!(event, tauri::RunEvent::Exit) {
                cleanup_before_exit();
            }
        });
    release_single_instance();
}
