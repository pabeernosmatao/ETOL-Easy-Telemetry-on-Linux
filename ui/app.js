/* Panel de etol: capa fina sobre los comandos de Tauri. */

const invoke = window.__TAURI__?.core?.invoke;

// La ventana siempre debe abrirse arriba, sin heredar scroll de sesiones previas.
if ("scrollRestoration" in history) history.scrollRestoration = "manual";

const state = {
  config: null,
  snapshot: null,
  report: null,
  autostart: null,
  monitor: null,
  paths: { config: "—", env: "—" },
  logsPath: "—",
  statusKey: "",
  lang: "es",
};

const monitorUi = {
  mapOpen: (() => {
    try {
      return localStorage.getItem("etol.monitors.mapOpen") !== "0";
    } catch (_) {
      return true;
    }
  })(),
  busy: null,
  hiddenOpen: false,
  dialog: null,
};

const MONITOR_BACKENDS = ["kde", "hyprland", "gnome", "niri"];

function monitorBackendLabel(code) {
  switch (code) {
    case "kde":
      return "KDE Plasma";
    case "hyprland":
      return "Hyprland";
    case "gnome":
      return "GNOME";
    case "niri":
      return "niri";
    default:
      return code;
  }
}

function monitorSettingsTitle(backend) {
  switch (backend) {
    case "kde":
      return t("Configuración de pantallas de KDE");
    case "hyprland":
      return t("Configuración de pantallas de Hyprland");
    case "gnome":
      return t("Configuración de pantallas de GNOME");
    case "niri":
      return t("Configuración de pantallas de niri");
    default:
      return t("Configuración de pantallas");
  }
}

function monitorSettingsHint(backend) {
  switch (backend) {
    case "kde":
      return t("Abre el panel de pantallas de Plasma.");
    case "hyprland":
      return t("Abre nwg-displays o el archivo de configuración de Hyprland.");
    case "gnome":
      return t("Abre el panel de pantallas de GNOME.");
    case "niri":
      return t("Abre el archivo de configuración activo de niri.");
    default:
      return t("Este escritorio no tiene un panel de pantallas compatible.");
  }
}

function updateMonitorOptionText(backend) {
  const label = $("#monitor-settings-label");
  if (label) label.textContent = monitorSettingsTitle(backend);
  const help = $("#monitor-settings-help");
  if (help) help.textContent = monitorSettingsHint(backend);
}

const $ = (selector, root = document) => root.querySelector(selector);

function normalizeText(value) {
  return String(value ?? "")
    .replace(/\s+/g, " ")
    .trim();
}

/** Traduce una cadena de la interfaz (clave: texto en español). */
function t(text) {
  const key = normalizeText(text);
  if (state.lang === "es") return text;
  return I18N[state.lang]?.[key] ?? text;
}

/** Traduce una cadena con marcadores {0}, {1}... */
function tf(text, ...args) {
  return t(text).replace(/\{(\d+)\}/g, (_, index) => String(args[index] ?? ""));
}

const originalText = new WeakMap();
const originalAttrs = new WeakMap();
const TRANSLATABLE_ATTRS = ["title", "placeholder", "aria-label"];

function translateValue(value) {
  const key = normalizeText(value);
  if (!key) return value;
  const dict = I18N[state.lang];
  if (!dict) return value;

  if (dict[key]) return dict[key];

  // Valores compuestos que llevan una parte traducible.
  if (key.startsWith("Configurar ")) {
    return `${dict["Configurar"]}${key.slice("Configurar".length)}`;
  }
  for (const prefix of ["Abriendo", "Lanzando", "Parando"]) {
    if (key.startsWith(`${prefix} `) && dict[prefix]) {
      return `${dict[prefix]}${key.slice(prefix.length)}`;
    }
  }
  if (key.endsWith(" arrancando (pid") || key.includes(" arrancando (pid ")) {
    return value.replace(" arrancando (pid ", ` ${dict["arrancando"] ?? "arrancando"} (pid `);
  }
  const port = key.match(/^(\d+)\s+(en uso|ocupado|libre)$/);
  if (port) return `${port[1]} ${dict[port[2]] ?? port[2]}`;
  const count = key.match(/^(\d+)\s+(fallo|fallos|aviso|avisos)$/);
  if (count) return `${count[1]} ${dict[count[2]] ?? count[2]}`;
  if (key.startsWith("botella:")) {
    return `${dict["botella:"]}${key.slice("botella:".length)}`;
  }
  let out = value;
  for (const fragment of ["(incorrecto)", "sin enlace", "no conectado", "no detectado", "no detectada"]) {
    if (dict[fragment]) out = out.split(fragment).join(dict[fragment]);
  }
  return out;
}

function translateTextNode(node) {
  let original = originalText.get(node);
  if (original === undefined) {
    original = node.nodeValue;
    originalText.set(node, original);
  }
  const trimmed = original.trim();
  if (!trimmed) return;
  // Las plantillas HTML parten las frases en varias lineas. La clave se busca
  // con espacios normalizados para que las traducciones no dependan del
  // sangrado del template.
  const lookup = trimmed.replace(/\s+/g, " ");
  const translated =
    state.lang === "es" ? trimmed : translateValue(lookup);
  if (translated === lookup) {
    node.nodeValue = original;
    return;
  }
  const start = original.indexOf(trimmed);
  node.nodeValue =
    original.slice(0, start) + translated + original.slice(start + trimmed.length);
}

function translateAttrs(element) {
  let values = originalAttrs.get(element);
  if (!values) {
    values = new Map();
    originalAttrs.set(element, values);
  }
  for (const attr of TRANSLATABLE_ATTRS) {
    if (!element.hasAttribute(attr)) continue;
    if (!values.has(attr)) values.set(attr, element.getAttribute(attr));
    const original = values.get(attr);
    const value = state.lang === "es" ? original : translateValue(original);
    if (element.getAttribute(attr) !== value) element.setAttribute(attr, value);
  }
}

function translateDom(root = document.body) {
  if (!root) return;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    if (
      node.parentElement?.closest(
        "code, pre, script, style, [data-no-i18n], #toast"
      )
    ) {
      continue;
    }
    translateTextNode(node);
  }
  if (root.nodeType === 1) translateAttrs(root);
  root.querySelectorAll?.("*").forEach(translateAttrs);
}

/** Aplica un idioma y vuelve a pintar las partes dinamicas. */
function setLanguage(lang) {
  state.lang = ["es", "ca", "en"].includes(lang) ? lang : "es";
  document.documentElement.lang = state.lang;
  if (state.snapshot) {
    renderGames(state.snapshot);
    renderApps(state.snapshot);
    renderHf8(state.snapshot);
    renderUsbAccess(state.snapshot);
    renderDcPedalsHardware(state.snapshot);
    renderFanatec(state.snapshot);
    renderMessages(state.snapshot);
    renderDaemonGames();
  }
  if (state.report) renderDoctor(state.report);
  if (state.config) {
    renderOptions({ config: state.config });
    renderSystem(state.config.system);
  }
  if (state.monitor) renderMonitors();
  if (monitorUi.dialog) renderMonitorDialog();
  renderDisplayConfig();
  if ($("#window-rule-dialog")?.open) {
    renderRuleNote();
    updateRuleVisibility();
  }
  translateDom(document);
}

const esc = (value) =>
  String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

const base = (path) => {
  if (!path) return "";
  const parts = String(path).split("/").filter(Boolean);
  return parts.length ? parts[parts.length - 1] : String(path);
};

/* ------------------------------------------------------------------ toast */

let toastTimer;
function toast(message, kind = "") {
  const node = $("#toast");
  node.textContent = translateValue(message);
  node.className = `toast show ${kind}`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    node.className = "toast";
  }, kind === "error" ? 6000 : 3200);
}

function fail(error) {
  const text = typeof error === "string" ? error : error?.message ?? String(error);
  toast(text, "error");
}

async function call(command, args) {
  if (!invoke) throw new Error("Esta página necesita abrirse desde la aplicación.");
  return invoke(command, args);
}

/* ------------------------------------------------------------------ modal */

function resetModal() {
  const body = $("#modal-body");
  const rich = $("#modal-rich");
  const actions = $("#modal-actions");
  body.hidden = true;
  body.textContent = "";
  rich.hidden = true;
  rich.innerHTML = "";
  actions.hidden = true;
  actions.innerHTML = "";
}

/**
 * Abre el modal compartido.
 * - `text`: contenido literal (scripts, entorno) en <pre>.
 * - `html`: contenido con formato (avisos y explicaciones).
 * - `actions`: botones {label, primary, onClick}.
 */
function openModal({ title, text, html, actions = [] }) {
  resetModal();
  $("#modal-title").textContent = title;

  if (html) {
    $("#modal-rich").innerHTML = html;
    $("#modal-rich").hidden = false;
  } else {
    $("#modal-body").textContent = text ?? "";
    $("#modal-body").hidden = false;
  }

  if (actions.length) {
    const box = $("#modal-actions");
    actions.forEach((action) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = action.primary ? "btn" : "btn ghost";
      button.textContent = action.label;
      button.addEventListener("click", action.onClick);
      box.appendChild(button);
    });
    box.hidden = false;
  }

  translateDom($("#modal"));
  const modal = $("#modal");
  if (!modal.open) modal.showModal();
  return modal;
}

/* ------------------------------------------------------------------ games */

const GAME_SETUP = {
  lmu: {
    html: `Copia al espejo los plugins de Le Mans Ultimate
      (<code>ChatTransceiver.dll</code> y el plugin de shared memory), activa el
      plugin de LMU en SimHub y deja CrewChief en LMU, tanto en el perfil como
      en el <code>user.config</code>.`,
  },
  ams2: {
    html: `Deja CrewChief en Automobilista 2 (perfil y
      <code>user.config</code>) y desactiva el plugin LMU de SimHub para que no
      interfiera con la telemetría de AMS2.`,
  },
  acevo: {
    html: `Deja CrewChief en Assetto Corsa EVO, añade <code>ASSETTO_EVO</code>
      a la lista de juegos disponibles y desactiva el plugin LMU de SimHub.`,
  },
  assetto: {
    html: `Instala la app de SimHub para rivales (<code>acpmf_simhub_v2</code>)
      y el plugin <code>CrewChiefEx</code>, enlaza la biblioteca de Steam de la
      botella y prepara el <code>python.ini</code> del juego.`,
  },
  acc: {
    html: `Deja CrewChief en Assetto Corsa Competizione (<code>ACC</code>) y
      activa la entrada <code>AssettoCorsaCompetizione</code> de SimHub. El
      puente publica los tres mappings <code>acpmf_*</code> en la botella; no
      toca el juego.`,
  },
  rf2: {
    html: `Copia el plugin <code>rF2 Shared Memory Map</code> a
      <code>Bin64/Plugins</code>, enlaza la biblioteca de Steam de la botella,
      deja CrewChief en RF2 y activa el lector de RF2 en SimHub.`,
  },
  r3e: {
    html: `Deja CrewChief en RaceRoom (<code>RACE_ROOM</code>), añade
      <code>RACE_ROOM</code> a la lista de juegos y activa la entrada
      <code>RRRE</code> de SimHub. El puente copia el mapping <code>$R3E</code>
      al prefijo de Bottles; no toca el juego.`,
  },
  ets2: {
    html: `Instala el plugin SCS del juego y deja SimHub listo para leer la telemetría por el puente de memoria compartida. Es la versión nativa de Linux y no usa CrewChief.`,
  },
  beamng: {
    html: `Deja BeamNG con el protocolo OutGauge en 127.0.0.1:63392 y fija en SimHub el modo «Outgauge + motionsim».`,
    alert: `SimHub está abierto: ciérralo antes de aplicar. El modo de telemetría se escribe en su configuración y, con SimHub abierto, no se puede cambiar.`,
  },
};

function configGameDialog(gameId) {
  const game = (state.snapshot?.games ?? []).find((item) => item.id === gameId);
  const info = GAME_SETUP[gameId] ?? {
    html: "Aplica la configuración que necesita este simulador para SimHub y CrewChief.",
  };
  // Aviso en rojo solo si de verdad impide aplicar la configuracion.
  const simhubRunning = Boolean(state.snapshot?.apps?.simhub?.running);
  const alert =
    info.alert && simhubRunning
      ? `<p class="setup-alert">${esc(info.alert)}</p>`
      : "";
  openModal({
    title: `Configurar ${game?.name ?? gameId}`,
    html: `
      <p>${info.html}</p>${alert}
      <p class="setup-note">No arranca ni cierra el juego, el puente, SimHub ni
      CrewChief. Se puede repetir sin riesgo.</p>`,
    actions: [
      {
        label: "Aplicar configuración",
        primary: true,
        onClick: () => applyGameConfig(gameId),
      },
      { label: "Cancelar", onClick: () => $("#modal").close() },
    ],
  });
}

async function applyGameConfig(gameId) {
  const actions = $("#modal-actions");
  const rich = $("#modal-rich");
  actions.querySelectorAll("button").forEach((button) => {
    button.disabled = true;
  });
  rich.innerHTML = `<p class="setup-note">Aplicando configuración…</p>`;

  try {
    const result = await call("configure_game", { game: gameId });
    const badge = result.ok
      ? '<span class="chip ok">Configuración aplicada</span>'
      : '<span class="chip bad">Error</span>';
    const warnings = Array.isArray(result.warnings) ? result.warnings : [];
    const warningHtml = warnings
      .map((warning) => `<p class="setup-warning">${esc(warning)}</p>`)
      .join("");
    rich.innerHTML = `
      <p>${badge}</p>
      ${warningHtml}
      <pre class="config-output">${esc(result.output || "(sin salida)")}</pre>
      <p class="setup-note">${esc(result.script)}</p>`;

    actions.innerHTML = "";
    const close = document.createElement("button");
    close.type = "button";
    close.className = "btn";
    close.textContent = "Cerrar";
    close.addEventListener("click", () => $("#modal").close());
    actions.appendChild(close);

    if (result.ok) {
      toast("Configuración aplicada", "ok");
      await Promise.all([refreshStatus(true), refreshDoctor()]);
    } else {
      toast("No se pudo aplicar la configuración", "error");
    }
  } catch (error) {
    fail(error);
    actions.querySelectorAll("button").forEach((button) => {
      button.disabled = false;
    });
  }
}

function gameBadge(game) {
  if (game.bridge_running) return `<span class="state on"><span class="dot"></span>Puente activo</span>`;
  return `<span class="state"><span class="dot"></span>Parado</span>`;
}

function renderGames(snapshot) {
  const container = $("#games");
  const installed = snapshot.games.filter((game) => game.installed);

  if (!installed.length) {
    container.innerHTML = `
      <div class="card empty-games">
        <p>No hay simuladores instalados.</p>
        <button class="btn" data-detect>Detectar simuladores</button>
      </div>`;
    translateDom(container);
    return;
  }

  const anyBridge = (snapshot.games ?? []).some((game) => game.bridge_running);

  container.innerHTML = installed
    .map((game) => {
      const running = game.bridge_running;
      const apps = snapshot.apps ?? {};
      // Cada juego declara que apps usa: ETS2 solo SimHub.
      const supported =
        Array.isArray(game.apps) && game.apps.length
          ? game.apps
          : ["crewchief", "simhub"];
      const usesCrew = supported.includes("crewchief");
      const usesSim = supported.includes("simhub");
      const native = Boolean(game.native);
      // Deja claro en el titulo que la ficha es para la version Linux nativa.
      const label = native ? `${game.name} (Linux)` : game.name;
      // Con un puente activo, solo esa ficha muestra las apps en rojo. Si no
      // hay ningun puente, las apps abiertas se muestran en rojo en todas para
      // poder cerrarlas desde cualquier ficha.
      const appScope = running || !anyBridge;
      const crewRunning = appScope && usesCrew && Boolean(apps.crewchief?.running);
      const simRunning = appScope && usesSim && Boolean(apps.simhub?.running);
      const proton = native
        ? "Linux nativo"
        : game.proton
        ? base(game.proton)
        : "Proton no detectado";

      const portClass = game.port_in_use ? (running ? "ok" : "warn") : "quiet";
      const portText = game.port_in_use ? (running ? "en uso" : "ocupado") : "libre";

      const prefixClass = game.prefix ? "ok" : "bad";
      const prefixText = game.prefix ? "listo" : "falta";

      let lockText = "—";
      let lockClass = "quiet";
      if (game.lock) {
        lockText = "activo";
        lockClass = "ok";
      }

      const pids = game.bridge_pids.length ? ` · pid ${game.bridge_pids.join(", ")}` : "";
      // Engranaje en rojo si el juego nunca se ha configurado o ETOL ve algo mal.
      const needsConfig =
        game.config_state === "bad" || game.config_state === "pending";

      const metas = [];
      if (game.port) {
        metas.push(`
            <div>
              <dt>Puerto</dt>
              <dd class="${portClass}" title="${game.port} ${portText}">${game.port}<br><span class="quiet">${portText}</span></dd>
            </div>`);
      } else {
        // Los juegos nativos no tienen puerto UDP. Se mantiene la columna
        // para que la caja tenga el mismo tamano que en el resto de fichas.
        metas.push(`
            <div>
              <dt>Puerto</dt>
              <dd class="quiet" title="Sin puerto UDP">—<br><span class="quiet">no aplica</span></dd>
            </div>`);
      }
      if (native) {
        if (game.plugin_ok === true || game.plugin_ok === false) {
          const pluginOk = game.plugin_ok === true;
          metas.push(`
            <div>
              <dt>Plugin</dt>
              <dd class="${pluginOk ? "ok" : "bad"}" title="${esc(game.exe ?? "")}">${pluginOk ? "listo" : "falta"}</dd>
            </div>`);
        } else {
          // Juego nativo sin plugin: la telemetria viaja por UDP.
          metas.push(`
            <div>
              <dt>Puente</dt>
              <dd class="ok">UDP</dd>
            </div>`);
        }
      } else {
        metas.push(`
            <div>
              <dt>Prefijo</dt>
              <dd class="${prefixClass}" title="${esc(game.prefix ?? "no detectado")}">${prefixText}</dd>
            </div>`);
      }
      metas.push(`
            <div>
              <dt>Arranque</dt>
              <dd class="${lockClass}" title="${esc(game.lock ?? "sin lock")}">${lockText}</dd>
            </div>`);

      return `
        <article class="game ${running ? "running" : ""}">
          <div class="game-head">
            <div class="game-title">
              <h3>${esc(label)}<button type="button" class="game-config ${needsConfig ? "warn" : ""}" data-config="${game.id}"
                title="Configurar ${esc(game.name)}" aria-label="Configurar ${esc(game.name)}">⚙</button></h3>
              <span class="sub">${esc(proton)}</span>
            </div>
            ${gameBadge(game)}
          </div>

          <dl class="meta">${metas.join("")}
          </dl>

          <div class="game-actions${usesSim && !usesCrew ? " solo-simhub" : ""}">
            <button class="btn ${running ? "danger" : "blue"}" data-game="${game.id}"
              data-mode="${running ? "stop" : "todo"}">
              ${running ? "Parar" : "Lanzar"}
            </button>
            ${
              usesCrew
                ? `<button class="btn app-btn ${crewRunning ? "running" : "blue"}"
              data-app="crewchief" data-game="${game.id}"
              title="${crewRunning ? "Cerrar CrewChief" : "Arrancar CrewChief"}">
              <span class="app-dot"></span>CrewChief
            </button>`
                : ""
            }
            ${
              usesSim
                ? `<button class="btn app-btn ${simRunning ? "running" : "blue"}"
              data-app="simhub" data-game="${game.id}"
              title="${simRunning ? "Cerrar SimHub" : "Arrancar SimHub"}">
              <span class="app-dot"></span>SimHub
            </button>`
                : ""
            }
          </div>
          <span class="path" style="display:${pids ? "block" : "none"}">${esc(pids)}</span>
        </article>`;
    })
    .join("");
  translateDom(container);
}

/* ------------------------------------------------------------------- apps */

function renderApps(snapshot) {
  const { apps } = snapshot;
  const origin = apps.bottle_origin ? ` · ${apps.bottle_origin}` : "";
  $("#bottle-tag").textContent = `${apps.bottle ?? "sin botella"}${origin}`;

  const rows = [
    { key: "simhub", label: "SimHub", status: apps.simhub },
    { key: "crewchief", label: "CrewChief", status: apps.crewchief },
  ];

  $("#apps").innerHTML = rows
    .map(({ key, label, status }) => {
      const pids = status.pids.length ? `pid ${status.pids.join(", ")}` : "parado";
      return `
        <div class="row">
          <span class="dot ${status.running ? "on" : ""}"></span>
          <div class="row-main">
            <div class="label">${label}</div>
            <div class="value">${esc(pids)}</div>
          </div>
          <button class="btn ghost" data-app="${key}" ${status.running ? "disabled" : ""}>
            ${status.running ? "En marcha" : "Abrir"}
          </button>
        </div>`;
    })
    .join("");

  const wineSource = apps.wine_source ? ` (${apps.wine_source})` : "";
  $("#apps-paths").innerHTML = `
    <span class="path" title="${esc(apps.bottle_path ?? "")}">botella: ${esc(apps.bottle_path ?? "no detectada")}</span>
    <span class="path" title="${esc(apps.wine ?? "")}">wine: ${esc(apps.wine ?? "no detectado")}${esc(wineSource)}</span>`;
  renderFfbHub(apps);
  renderDcPedals(apps);
  translateDom(document);
}

/**
 * Ficha de DC Pedals Calibration: utilidad oficial de DC Simracing.
 *
 * Es una app de calibracion, no un acompanante del juego: no se abre sola en
 * modo automatico. El interruptor solo marca que el usuario la quiere tener
 * disponible; los botones instalan/actualizan y abren/cierran.
 */
function renderDcPedals(apps) {
  const box = $("#dcpedals-card");
  if (!box) return;

  const info = apps.dcpedals ?? {};
  const installed = Boolean(apps.dcpedals_installed);
  const running = Boolean(info.running);
  const pids = info.pids ?? [];
  const version = apps.dcpedals_version ? ` · ${apps.dcpedals_version}` : "";
  const status = !installed
    ? "No instalado"
    : running
      ? `En marcha · pid ${pids.join(", ")}`
      : "Instalado";
  const dot = running ? "on" : installed ? "" : "warn";
  const access = state.snapshot?.dcpedals ?? {};
  const blocked = installed && access.needs_fix;
  const warning = blocked
    ? `<p class="dcpedals-warning">Sin acceso HID: abre <strong>Dispositivos → DC Pedals</strong> y prepara la regla udev antes de usar el programa.</p>`
    : "";
  const description = t(
    "Utilidad oficial de DC Simracing para leer y enviar la calibración de los pedales DC2/DC3: zonas muertas y curvas de cada pedal. ETOL la instala en su propia botella, no en el prefijo del juego, y la abre solo cuando tú quieras.",
  );

  box.innerHTML = `
    <div class="app-card-top">
      <p class="option-help">${esc(description)}</p>
      <label class="switch" title="Activar DC Pedals">
        <input type="checkbox" id="dcpedals-enabled"${apps.dcpedals_enabled ? " checked" : ""}>
        <span class="switch-track"><span class="switch-thumb"></span></span>
      </label>
    </div>
    <div class="dcpedals-status">
      <span class="dot ${dot}"></span>
      <span>${esc(status)}${esc(version)}</span>
      ${apps.dcpedals_path ? `<span class="path" title="${esc(apps.dcpedals_path)}">${esc(apps.dcpedals_path)}</span>` : ""}
    </div>
    ${warning}
    <div class="dcpedals-actions">
      <button class="btn" data-dcpedals="launch"${running || (installed && apps.dcpedals_enabled) ? "" : " disabled"}>
        ${running ? "Cerrar" : "Lanzar"}
      </button>
      <button class="btn ghost" data-dcpedals="update">
        ${installed ? "Actualizar" : "Instalar"}
      </button>
    </div>`;
  translateDom(box);
}

/** Explica la descarga oficial antes de instalar DC Pedals. */
function dcPedalsInstallDialog() {
  openModal({
    title: t("Instalar DC Pedals"),
    html: `
      <p>${esc(
        t(
          "DC Pedals Calibration es la utilidad oficial de DC Simracing para calibrar los pedales DC2/DC3. ETOL descargará el paquete oficial (~0,9 MB, RAR) desde dcsimracing.com.",
        ),
      )}</p>
      <ul>
        <li>${esc(
          t(
            "Se instala en C:\\DC Pedals Calibration, dentro de la botella de ETOL. No se toca el juego ni su prefijo.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Solo se reemplazan el ejecutable y mcHID.dll; tus presets .txt se conservan al actualizar.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Si no hay un extractor de RAR (bsdtar, 7z, unrar o unar), ETOL instalará el paquete del sistema con autorización de administrador y reintentará.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Es software de DC Simracing: ETOL no lo redistribuye; se descarga bajo su licencia.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Para que Wine vea el pedal, prepara el acceso HID en Dispositivos → DC Pedals. La instalación no escribe nada en los pedales.",
          ),
        )}</li>
      </ul>`,
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Instalar ahora"),
        primary: true,
        onClick: () => {
          $("#modal").close();
          installDcPedals(false);
        },
      },
    ],
  });
}

async function setDcPedalsEnabled(enabled) {
  try {
    const payload = await call("set_config", {
      key: "apps.dcpedals_enabled",
      value: enabled ? "true" : "false",
    });
    state.config = payload.config;
    await refreshStatus(true);
    toast(`DC Pedals ${enabled ? "activado" : "desactivado"}`, "ok");
  } catch (error) {
    fail(error);
  }
}

async function installDcPedals(update) {
  toast(update ? "Actualizando DC Pedals…" : "Instalando DC Pedals…");
  try {
    const result = await call("install_dcpedals", { update });
    await call("set_config", {
      key: "apps.dcpedals_enabled",
      value: "true",
    });
    toast(
      `DC Pedals ${result.version} ${result.updated ? "actualizado" : "instalado"}`,
      "ok",
    );
    await refreshStatus(true);
  } catch (error) {
    fail(error);
    await refreshStatus(true);
  }
}

async function toggleDcPedalsLaunch(button) {
  busy(button, true);
  try {
    await refreshStatus(true);
    const apps = state.snapshot?.apps ?? {};
    if (!apps.dcpedals_installed) {
      dcPedalsInstallDialog();
      return;
    }
    if (!apps.dcpedals_enabled && !apps.dcpedals?.running) {
      toast("Activa DC Pedals primero", "error");
      return;
    }
    if (apps.dcpedals?.running) {
      const report = await call("stop_app", { app: "dcpedals" });
      toast(
        report.closed ? "DC Pedals cerrado" : `DC Pedals: ${report.detail}`,
        report.closed ? "ok" : "error",
      );
    } else {
      const access = state.snapshot?.dcpedals ?? {};
      if (access.needs_fix) {
        dcPedalsAccessDialog(() => openApp(button, "dcpedals"));
        return;
      }
      await openApp(button, "dcpedals");
    }
    setTimeout(() => refreshStatus(true), 1200);
    setTimeout(() => refreshStatus(true), 6000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

/**
 * Ficha de FFB-HUB: explicacion, interruptor, estado y botones.
 *
 * El interruptor es la activacion global. El boton «Lanzar» es el arranque
 * manual y «Actualizar» baja el ultimo release oficial. En modo automatico
 * ETOL solo lo abre si el interruptor esta activo y el juego lo tiene marcado
 * en Opciones.
 */
function renderFfbHub(apps) {
  const box = $("#ffbhub-card");
  if (!box) return;

  const info = apps.ffbhub ?? {};
  const installed = Boolean(apps.ffbhub_installed);
  const running = Boolean(info.running);
  const pids = info.pids ?? [];
  const version = apps.ffbhub_version ? ` · ${apps.ffbhub_version}` : "";
  const status = !installed
    ? "No instalado"
    : running
      ? `En marcha · pid ${pids.join(", ")}`
      : "Instalado";
  const dot = running ? "on" : installed ? "" : "warn";
  const description = t(
    "Fuerza de dirección basada en telemetría: sustituye el FFB del juego por uno más informativo (subviraje, bloqueo de ruedas, derrapes y carga de dirección). ETOL lo instala en su propia botella, junto a SimHub y CrewChief.",
  );

  box.innerHTML = `
    <div class="app-card-top">
      <p class="option-help">${esc(description)}</p>
      <label class="switch" title="Activar FFB-HUB">
        <input type="checkbox" id="ffbhub-enabled"${apps.ffbhub_enabled ? " checked" : ""}>
        <span class="switch-track"><span class="switch-thumb"></span></span>
      </label>
    </div>
    <div class="ffbhub-status">
      <span class="dot ${dot}"></span>
      <span>${esc(status)}${esc(version)}</span>
      ${apps.ffbhub_path ? `<span class="path" title="${esc(apps.ffbhub_path)}">${esc(apps.ffbhub_path)}</span>` : ""}
    </div>
    <div class="ffbhub-actions">
      <button class="btn" data-ffbhub="launch"${installed ? "" : " disabled"}>
        ${running ? "Cerrar" : "Lanzar"}
      </button>
      <button class="btn ghost" data-ffbhub="update">
        ${installed ? "Actualizar" : "Instalar"}
      </button>
    </div>`;
  translateDom(box);
}

/* -------------------------------------------------------------------- hf8 */

function renderHf8(snapshot) {
  const hf8 = snapshot.hf8;

  const tag = $("#hf8-tag");
  if (tag) {
    const ready = hf8.enabled && Boolean(hf8.device) && hf8.com_ok;
    tag.textContent = !hf8.enabled
      ? t("Desactivado")
      : hf8.usb_scan === false
        ? t("Revisar")
        : ready
          ? t("Listo")
          : hf8.device
            ? t("Revisar")
            : t("No detectado");
    tag.className = `tag ${ready ? "ok" : "warn"}`;
  }

  if (hf8.usb_scan === false) {
    $("#hf8").innerHTML = `
      <div class="row">
        <span class="dot warn"></span>
        <div class="row-main">
          <div class="label">Escaneo USB desactivado</div>
          <div class="value">Actívalo en Opciones para buscar el HF8 y otros dispositivos.</div>
        </div>
      </div>`;
    translateDom($("#hf8"));
    return;
  }

  const toggle = $("#opt-hf8-enabled");
  toggle.checked = hf8.enabled;

  if (!hf8.enabled) {
    $("#hf8").innerHTML = `
      <div class="row">
        <span class="dot"></span>
        <div class="row-main">
          <div class="label">Desactivado</div>
          <div class="value">Actívalo para configurar el pad al arrancar</div>
        </div>
      </div>`;
    translateDom($("#hf8"));
    return;
  }

  const device = hf8.device;
  const deviceValue = device
    ? `${device}${hf8.device_name ? ` · ${hf8.device_name}` : ""}`
    : "no conectado";

  const comValue = hf8.com_target
    ? `${hf8.com_port} → ${hf8.com_target}${hf8.com_ok ? "" : " (incorrecto)"}`
    : `${hf8.com_port} → sin enlace`;

  const holders = hf8.holders.length ? hf8.holders.join(", ") : "nadie";
  const usbHint = snapshot.usb?.needs_fix
    ? `<div class="row">
        <span class="dot warn"></span>
        <div class="row-main">
          <div class="label">${esc(t("Acceso USB"))}</div>
          <div class="value">${esc(t("Revisa la tarjeta «Acceso a dispositivos USB»."))}</div>
        </div>
      </div>`
    : "";

  $("#hf8").innerHTML = `
    <div class="row">
      <span class="dot ${device ? "on" : "bad"}"></span>
      <div class="row-main">
        <div class="label">Dispositivo</div>
        <div class="value" title="${esc(deviceValue)}">${esc(deviceValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${hf8.com_ok ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">Puerto</div>
        <div class="value" title="${esc(comValue)}">${esc(comValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot"></span>
      <div class="row-main">
        <div class="label">Abierto por</div>
        <div class="value" title="${esc(holders)}">${esc(holders)}</div>
      </div>
    </div>
    ${usbHint}`;
  translateDom($("#hf8"));
}

/* ------------------------------------------------------ acceso usb */

function renderUsbAccess(snapshot) {
  const usb = snapshot?.usb;
  const box = $("#usb-access");
  if (!usb || !box) return;

  const tag = $("#usb-tag");
  if (tag) {
    tag.textContent = usb.needs_fix ? t("Revisar") : t("Correcto");
    tag.className = `tag ${usb.needs_fix ? "warn" : "ok"}`;
  }

  const groupValue = usb.serial_group
    ? usb.in_group
      ? tf("{0} · usuario incluido", usb.serial_group)
      : tf("{0} · falta añadir el usuario", usb.serial_group)
    : t("No se detectó el grupo serie (uucp/dialout)");

  const brlttyValue = !usb.brltty_present
    ? t("No instalado")
    : usb.brltty_active
      ? t("Activo (puede bloquear el puerto)")
      : usb.brltty_masked
        ? t("Enmascarado")
        : t("Instalado y sin enmascarar");

  const ruleValue = usb.rule_ok
    ? t("Instalada")
    : usb.rule_present
      ? t("Instalada pero incompleta")
      : t("No instalada");

  const devValue = usb.devices.length
    ? usb.devices
        .map((device) =>
          esc(
            `${device.dev}${device.name ? ` · ${device.name}` : ""}${
              device.accessible ? "" : ` (${t("sin acceso")})`
            }`
          )
        )
        .join("<br>")
    : esc(t("No hay puertos serie USB conectados"));

  const devicesOk = usb.devices.length
    ? usb.devices.every((device) => device.accessible)
    : usb.in_group || usb.rule_ok;

  const relogin = usb.needs_relogin
    ? `<div class="row">
        <span class="dot warn"></span>
        <div class="row-main">
          <div class="label">${esc(t("Sesión"))}</div>
          <div class="value">${esc(t("Cierra sesión o reinicia para aplicar el grupo."))}</div>
        </div>
      </div>`
    : "";

  box.innerHTML = `
    <div class="row">
      <span class="dot ${usb.in_group ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Grupo serie"))}</div>
        <div class="value">${esc(groupValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${usb.brltty_present && (!usb.brltty_masked || usb.brltty_active) ? "warn" : "on"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("brltty"))}</div>
        <div class="value">${esc(brlttyValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${usb.rule_ok ? "on" : ""}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Regla udev"))}</div>
        <div class="value">${esc(ruleValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${devicesOk ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Dispositivos serie"))}</div>
        <div class="value">${devValue}</div>
      </div>
    </div>
    ${relogin}`;
}

/* --------------------------------------------------------------- mensajes */

const BANNERS = {
  install: {
    kicker: "requisito",
    title: "Falta Bottles Flatpak",
  },
  permissions: {
    kicker: "permisos",
    title: "Bottles no tiene los permisos necesarios",
  },
  library: {
    kicker: "permisos",
    title: "Nueva biblioteca de Steam: Bottles necesita permisos",
  },
  prefix: {
    kicker: "prefijo",
    title: "Falta la botella de SimHub y CrewChief",
  },
  device: {
    kicker: "dispositivo",
    title: "El HF8 necesita reconfigurarse",
  },
};

/* ------------------------------------------------------ DC Pedals (HID) */

function renderDcPedalsHardware(snapshot) {
  const dc = snapshot?.dcpedals;
  const box = $("#dcpedals-hw");
  if (!dc || !box) return;

  const devices = dc.devices ?? [];
  const present = Boolean(dc.present);
  const enabled = snapshot?.apps?.dcpedals_enabled === true;
  const tag = $("#dcpedals-hw-tag");
  const toggle = $("#opt-dcpedals-enabled");
  if (toggle) toggle.checked = enabled;
  const fixButton = $("#btn-dcpedals-fix");
  if (fixButton) fixButton.disabled = !enabled;

  if (!enabled) {
    if (tag) {
      tag.textContent = t("Desactivado");
      tag.className = "tag warn";
    }
    box.innerHTML = `
      <div class="row">
        <span class="dot"></span>
        <div class="row-main">
          <div class="label">${esc(t("Desactivado"))}</div>
          <div class="value">${esc(t("Actívalo para detectar y preparar el acceso HID."))}</div>
        </div>
      </div>`;
    translateDom(box);
    return;
  }

  const ready = present && !dc.needs_fix;
  if (tag) {
    tag.textContent = !present ? t("No detectado") : ready ? t("Listo") : t("Revisar");
    tag.className = `tag ${ready ? "ok" : "warn"}`;
  }

  const deviceValue = devices.length
    ? devices
        .map((device) =>
          esc(
            `${device.dev}${device.name ? ` · ${device.name}` : ""}${
              device.accessible ? "" : ` (${t("sin acceso")})`
            }`,
          ),
        )
        .join("<br>")
    : esc(t("Conecta los pedales por USB"));

  const accessOk = present && devices.every((device) => device.accessible);
  const accessValue = !present ? "—" : accessOk ? t("Sí") : t("No");

  const ruleValue = dc.rule_ok
    ? t("Instalada")
    : dc.rule_present
      ? t("Incompleta")
      : t("No instalada");

  const detail = dc.detail
    ? `<div class="row">
        <span class="dot ${ready ? "on" : "warn"}"></span>
        <div class="row-main">
          <div class="label">${esc(t("Estado"))}</div>
          <div class="value">${esc(dc.detail)}</div>
        </div>
      </div>`
    : "";

  box.innerHTML = `
    <div class="row">
      <span class="dot ${dc.present ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Dispositivo"))}</div>
        <div class="value">${deviceValue}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot"></span>
      <div class="row-main">
        <div class="label">VID / PID</div>
        <div class="value">0444 : 20DC</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${accessOk ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Acceso del usuario"))}</div>
        <div class="value">${esc(accessValue)}</div>
      </div>
    </div>
    <div class="row">
      <span class="dot ${dc.rule_ok ? "on" : "warn"}"></span>
      <div class="row-main">
        <div class="label">${esc(t("Regla udev"))}</div>
        <div class="value">${esc(ruleValue)}</div>
      </div>
    </div>
    ${detail}`;
  translateDom(box);
}

/* ------------------------------------------------------ Fanatec (nativo) */

function fanatecFormat(kind, value) {
  if (kind === "toggle") return value ? t("Sí") : t("No");
  if (kind === "degrees") return `${value}°`;
  if (kind === "percent") return `${value} %`;
  return `${value}`;
}

function fanatecValue(setting) {
  return fanatecFormat(setting.kind, setting.value);
}

function fanatecStep(key) {
  return ["SEN", "brF", "FEI"].includes(key) ? 10 : 1;
}

function fanatecRow(ok, label, value, title = "") {
  return `<div class="row">
    <span class="dot ${ok ? "on" : "warn"}"></span>
    <div class="row-main">
      <div class="label">${esc(label)}</div>
      <div class="value"${title ? ` title="${esc(title)}"` : ""}>${esc(value)}</div>
    </div>
  </div>`;
}

/**
 * Pinta el estado (Dispositivos) y la configuracion (Aplicaciones) del CSL DD.
 *
 * Los valores vienen del driver hid-fanatecff por sysfs y corresponden al SET
 * activo en el propio volante.
 */
function renderFanatec(snapshot) {
  const fan = snapshot?.fanatec;
  if (!fan) return;
  const enabled = snapshot?.apps?.fanatec_enabled === true;
  const toggle = $("#opt-fanatec-enabled");
  if (toggle) toggle.checked = enabled;
  renderFanatecStatus(fan, enabled);
  renderFanatecConfig(fan, enabled);
}

function renderFanatecStatus(fan, enabled) {
  const box = $("#fanatec");
  if (!box) return;

  const system = state.config?.system ?? {};
  const atomic =
    system.kind === "atomic" ||
    system.distro === "bazzite" ||
    system.distro === "fedora";
  const hidrawButton = $("#btn-fanatec-hidraw");
  const hidrawHelp = $("#fanatec-hidraw-help");
  if (hidrawButton) {
    hidrawButton.hidden = !atomic || Boolean(fan.hidraw_rule_ok);
  }
  if (hidrawHelp) {
    hidrawHelp.hidden = !atomic || Boolean(fan.hidraw_rule_ok);
  }

  const present = Boolean(fan.present);
  const ready = present && Boolean(fan.tuning);
  const tag = $("#fanatec-tag");
  if (tag) {
    tag.textContent = !enabled
      ? t("Desactivado")
      : !present
        ? t("No detectado")
        : ready
          ? t("Listo")
          : t("Sin driver");
    tag.className = `tag ${enabled && ready ? "ok" : "warn"}`;
  }

  if (!enabled) {
    box.innerHTML = fanatecRow(
      false,
      t("Desactivado"),
      t("Actívalo para leer los ajustes del volante."),
    );
    translateDom(box);
    return;
  }

  const title = document.querySelector("#fanatec-details h2");
  if (title) title.textContent = fan.model ? `Fanatec ${fan.model}` : "Fanatec";

  if (!present) {
    box.innerHTML = fanatecRow(false, t("Estado"), t("Conecta la base Fanatec por USB."));
    translateDom(box);
    return;
  }

  const device = fan.device
    ? `${fan.device}${fan.name ? ` · ${fan.name}` : ""}`
    : "—";
  const rows = [
    fanatecRow(true, t("Dispositivo"), device),
    fanatecRow(
      Boolean(fan.tuning),
      t("Driver"),
      fan.tuning ? "hid-fanatecff" : t("Sin driver"),
    ),
  ];
  if (fan.slot_label) {
    rows.push(
      fanatecRow(
        true,
        t("SET activo"),
        fan.slot_label,
        fan.slot != null ? `slot ${fan.slot}` : "",
      ),
    );
  }
  if (fan.range != null) rows.push(fanatecRow(true, t("Rango"), `${fan.range}°`));
  if (fan.firmware) rows.push(fanatecRow(true, t("Firmware"), fan.firmware));
  if (fan.wheel_id) rows.push(fanatecRow(true, t("Wheel ID"), fan.wheel_id));
  rows.push(
    fanatecRow(
      Boolean(fan.writable),
      t("Acceso"),
      fan.writable ? t("Lectura y escritura") : t("Solo lectura"),
    ),
  );
  if (atomic) {
    rows.push(
      fanatecRow(
        Boolean(fan.hidraw_rule_ok),
        t("Regla hidraw"),
        fan.hidraw_rule_ok
          ? `${t("instalada")}${fan.hidraw_rule_path ? ` · ${base(fan.hidraw_rule_path)}` : ""}`
          : t("falta (LMU puede cerrarse)"),
      ),
    );
  }
  if (fan.detail) {
    rows.push(fanatecRow(false, t("Estado"), t(fan.detail)));
  }

  box.innerHTML = rows.join("");
  translateDom(box);
}

function fanatecControl(setting, writable, game = "") {
  const key = esc(setting.key);
  const name = esc(t(setting.label));
  const gameAttr = game ? ` data-fanatec-game="${esc(game)}"` : "";
  const disabled = writable ? "" : " disabled";
  if (setting.kind === "toggle") {
    return `<div class="setting" data-fanatec-setting="${key}"${gameAttr}>
      <div class="setting-head">
        <span class="setting-name">${name}</span>
        <label class="switch small">
          <input type="checkbox" data-fanatec-key="${key}"${gameAttr} data-fanatec-kind="toggle"${setting.value ? " checked" : ""}${disabled}>
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
      <div class="setting-value" data-fanatec-value>${esc(fanatecValue(setting))}</div>
    </div>`;
  }
  const max = setting.max > 0 ? setting.max : 1080;
  const range = setting.max > 0 ? ` title="${setting.min}–${max}"` : "";
  return `<div class="setting" data-fanatec-setting="${key}"${gameAttr}${range}>
    <div class="setting-head">
      <span class="setting-name">${name} <span class="setting-key">${key}</span></span>
      <span class="setting-value" data-fanatec-value>${esc(fanatecValue(setting))}</span>
    </div>
    <input type="range" min="${setting.min}" max="${max}" step="${fanatecStep(setting.key)}" value="${setting.value}" data-fanatec-key="${key}"${gameAttr} data-fanatec-kind="${esc(setting.kind)}"${disabled}>
  </div>`;
}

const FANATEC_LIVE_OPEN_KEY = "etol.apps.fanatec.liveOpen";

function fanatecLiveOpenPreference() {
  try {
    return localStorage.getItem(FANATEC_LIVE_OPEN_KEY) !== "0";
  } catch (_) {
    return true;
  }
}

/** SET activo: valores reales del volante, actualizados en cada refresco. */
function fanatecLiveSection(fan, writable) {
  const controls = (fan.settings ?? [])
    .map((setting) => fanatecControl(setting, writable))
    .join("");
  return `<details class="fanatec-game" data-fanatec-live>
    <summary class="fanatec-game-head">
      <span class="fanatec-game-name">${esc(t("SET activo (en vivo)"))}</span>
      <span class="tag ok">${esc(t("En vivo"))}</span>
      <span class="chevron" aria-hidden="true">›</span>
    </summary>
    <div class="fanatec-game-body">
      <p class="option-help">${esc(
        t(
          "Estos deslizadores actúan sobre el volante ahora mismo y se actualizan al cambiarlo desde el propio volante.",
        ),
      )}</p>
      <div class="settings-grid">${controls}</div>
    </div>
  </details>`;
}

/** Perfil de un juego: desplegable con sus propios deslizables. */
function fanatecGameSection(fan, game, writable) {
  const profile = fan.profiles?.[game.id] ?? {};
  const hasProfile = Object.keys(profile).length > 0;
  const canApply = writable && hasProfile;
  const running = Boolean(game.bridge_running);
  const tagText = running
    ? t("En marcha")
    : hasProfile
      ? t("Perfil")
      : t("Sin perfil");
  const tagClass = running || hasProfile ? "ok" : "";
  const id = esc(game.id);
  const controls = (fan.settings ?? [])
    .map((setting) =>
      fanatecControl(
        { ...setting, value: profile[setting.key] ?? setting.value },
        writable,
        game.id,
      ),
    )
    .join("");

  return `<details class="fanatec-game" data-fanatec-game="${id}">
    <summary class="fanatec-game-head">
      <span class="fanatec-game-name">${esc(game.name)}</span>
      <span class="fanatec-game-head-actions">
        <button type="button" class="btn ghost fanatec-head-btn" data-fanatec-save-file="${id}"
          title="Guardar los ajustes actuales del volante en un archivo">
          ${esc(t("Guardar perfil"))}
        </button>
        <button type="button" class="btn ghost fanatec-head-btn" data-fanatec-load-file="${id}"
          title="Cargar un perfil guardado desde un archivo">
          ${esc(t("Cargar perfil"))}
        </button>
      </span>
      <span class="tag ${tagClass}">${esc(tagText)}</span>
      <span class="chevron" aria-hidden="true">›</span>
    </summary>
    <div class="fanatec-game-body">
      <div class="settings-grid">${controls}</div>
      <div class="fanatec-game-actions">
        <button class="btn" data-fanatec-apply="${id}"${canApply ? "" : " disabled"}>
          <span class="icon">⬇</span> ${esc(t("Cargar en el volante"))}
        </button>
        <button class="btn ghost" data-fanatec-copy="${id}">
          <span class="icon">⧉</span> ${esc(t("Copiar del volante"))}
        </button>
      </div>
    </div>
  </details>`;
}

function renderFanatecConfig(fan, enabled) {
  const box = $("#fanatec-config");
  if (!box) return;

  const present = Boolean(fan.present);
  const ready = present && Boolean(fan.tuning);
  const writable = Boolean(fan.writable);
  const tag = $("#fanatec-config-tag");
  if (tag) {
    tag.textContent = !enabled
      ? t("Desactivado")
      : !present
        ? t("No detectado")
        : !ready
          ? t("Sin driver")
          : writable
            ? t("Editable")
            : t("Solo lectura");
    tag.className = `tag ${enabled && ready ? (writable ? "ok" : "warn") : "warn"}`;
  }

  const title = document.querySelector("#fanatec-config-details h2");
  if (title) title.textContent = fan.model ? `Fanatec ${fan.model}` : "Fanatec";

  const note = $("#fanatec-config-note");
  if (note) {
    note.textContent = !enabled
      ? t("Actívalo en Dispositivos → Fanatec CSL DD.")
      : !present
        ? t("Conecta la base Fanatec por USB.")
        : !ready
          ? t("El driver no expone el menú de tuning.")
          : writable
            ? t(
                "Los ajustes se guardan por juego, se aplican en vivo y se cargan al arrancar el juego.",
              )
            : t("Solo lectura: los ajustes se leen del volante. Cambia de SET en el propio volante.");
  }
  const access = $("#btn-fanatec-access");
  if (access) access.hidden = !enabled || !present || !ready || writable;

  if (!enabled) {
    box.innerHTML = fanatecRow(
      false,
      t("Desactivado"),
      t("Actívalo en Dispositivos → Fanatec CSL DD."),
    );
    translateDom(box);
    return;
  }

  if (!present || !ready) {
    box.innerHTML = fanatecRow(
      false,
      t("Estado"),
      !present
        ? t("Conecta la base Fanatec por USB.")
        : t("El driver no expone el menú de tuning."),
    );
    translateDom(box);
    return;
  }

  const meta = [];
  if (fan.slot_label) meta.push(`${t("SET activo")}: ${fan.slot_label}`);
  if (fan.range != null) meta.push(`${t("Rango")}: ${fan.range}°`);
  if (fan.firmware) meta.push(`${t("Firmware")}: ${fan.firmware}`);
  const header = meta.length
    ? `<div class="fanatec-meta">${meta
        .map((item) => `<span>${esc(item)}</span>`)
        .join("")}</div>`
    : "";

  const games = (state.snapshot?.games ?? []).filter((game) => game.installed);
  const live = fanatecLiveSection(fan, writable);
  const sections = games
    .map((game) => fanatecGameSection(fan, game, writable))
    .join("");
  const empty = sections
    ? ""
    : `<p class="option-help">${esc(
        t("No hay juegos instalados; instala un juego para crear su perfil."),
      )}</p>`;

  // Conserva que un juego estuviera desplegado tras guardar o refrescar.
  const openGames = new Set(
    [...box.querySelectorAll("details.fanatec-game[open]:not([data-fanatec-live])")].map(
      (details) => details.dataset.fanatecGame,
    ),
  );
  const liveWasOpen =
    box.querySelector("[data-fanatec-live]")?.open ?? fanatecLiveOpenPreference();
  box.innerHTML = header + live + sections + empty;
  const liveDetails = box.querySelector("[data-fanatec-live]");
  if (liveDetails) {
    liveDetails.open = liveWasOpen;
    liveDetails.addEventListener("toggle", () => {
      try {
        localStorage.setItem(
          FANATEC_LIVE_OPEN_KEY,
          liveDetails.open ? "1" : "0",
        );
      } catch (_) {
        // sin almacenamiento local: solo afecta a esta sesion
      }
    });
  }
  box.querySelectorAll("details.fanatec-game").forEach((details) => {
    if (openGames.has(details.dataset.fanatecGame)) details.open = true;
  });
  translateDom(box);
}

/** Escritura de ajustes: delegacion para sobrevivir a los refrescos. */
function bindFanatecControls() {
  const box = $("#fanatec-config");
  if (!box || box.dataset.bound === "1") return;
  box.dataset.bound = "1";

  box.addEventListener("input", (event) => {
    const input = event.target.closest("[data-fanatec-key]");
    if (!input) return;
    const tile = input.closest("[data-fanatec-setting]");
    const out = tile?.querySelector("[data-fanatec-value]");
    if (!out) return;
    const kind = input.dataset.fanatecKind;
    if (kind === "toggle") {
      out.textContent = input.checked ? t("Sí") : t("No");
    } else {
      out.textContent = fanatecFormat(kind, Number(input.value));
    }
  });

  // Rueda del raton sobre un deslizador: pasos de 5 (o el paso nativo si el
  // driver solo admite multiplos mayores, como 10). Se agrupa el cambio para
  // no lanzar una escritura por cada muesca de la rueda.
  const wheelTimers = new WeakMap();
  box.addEventListener(
    "wheel",
    (event) => {
      const input = event.target.closest('input[type="range"][data-fanatec-key]');
      if (!input || input.disabled || !event.deltaY) return;
      event.preventDefault();
      const nativeStep = Number(input.step) || 1;
      const delta = nativeStep > 5 ? nativeStep : 5;
      const min = Number(input.min);
      const max = Number(input.max);
      const current = Number(input.value);
      const direction = event.deltaY < 0 ? 1 : -1;
      const next = Math.max(min, Math.min(max, current + direction * delta));
      if (next === current) return;
      input.value = String(next);
      input.dispatchEvent(new Event("input", { bubbles: true }));
      const pending = wheelTimers.get(input);
      if (pending) clearTimeout(pending);
      wheelTimers.set(
        input,
        setTimeout(() => {
          wheelTimers.delete(input);
          if (!input.isConnected || input.disabled) return;
          input.dispatchEvent(new Event("change", { bubbles: true }));
        }, 180),
      );
    },
    { passive: false },
  );

  box.addEventListener("change", async (event) => {
    const input = event.target.closest("[data-fanatec-key]");
    if (!input) return;
    const key = input.dataset.fanatecKey;
    const game = input.dataset.fanatecGame;
    const value =
      input.type === "checkbox" ? (input.checked ? 1 : 0) : Number(input.value);
    input.disabled = true;
    try {
      if (game) {
        await call("set_fanatec_profile", { game, key, value });
        let applied = null;
        let applyError = null;
        try {
          applied = await call("set_fanatec_setting", { key, value });
        } catch (error) {
          applyError = error;
        }
        const tile = input.closest("[data-fanatec-setting]");
        const out = tile?.querySelector("[data-fanatec-value]");
        if (applied != null && out) {
          out.textContent = fanatecFormat(input.dataset.fanatecKind, applied);
          toast(t("Perfil guardado y aplicado al volante"), "ok");
        } else {
          toast(t("Perfil guardado"), "ok");
          if (applyError) fail(applyError);
        }
      } else {
        const applied = await call("set_fanatec_setting", { key, value });
        const tile = input.closest("[data-fanatec-setting]");
        const out = tile?.querySelector("[data-fanatec-value]");
        if (out) out.textContent = fanatecFormat(input.dataset.fanatecKind, applied);
        toast(t("Ajuste aplicado"), "ok");
      }
      await refreshStatus(true);
    } catch (error) {
      fail(error);
      await refreshStatus(true);
    }
  });

  // Los botones de la cabecera viven dentro del <summary>. El clic debe
  // ejecutar la accion sin abrir ni cerrar los ajustes.
  box.addEventListener(
    "click",
    (event) => {
      const action = event.target.closest(
        "[data-fanatec-save-file], [data-fanatec-load-file]",
      );
      if (action && action.closest("summary")) event.preventDefault();
    },
    true,
  );

  box.addEventListener("click", async (event) => {
    const apply = event.target.closest("[data-fanatec-apply]");
    const copy = event.target.closest("[data-fanatec-copy]");
    const save = event.target.closest("[data-fanatec-save-file]");
    const load = event.target.closest("[data-fanatec-load-file]");
    if (apply || copy || save || load) {
      event.preventDefault();
      event.stopPropagation();
    }

    if (apply) {
      apply.disabled = true;
      try {
        const applied = await call("apply_fanatec_profile", {
          game: apply.dataset.fanatecApply,
        });
        toast(
          applied > 0
            ? tf("{0} ajustes cargados en el volante", applied)
            : t("No hay perfil guardado para este juego."),
          "ok",
        );
        await refreshStatus(true);
      } catch (error) {
        fail(error);
        apply.disabled = false;
      }
      return;
    }

    if (copy) {
      copy.disabled = true;
      try {
        await call("copy_fanatec_profile", {
          game: copy.dataset.fanatecCopy,
        });
        toast(t("Perfil copiado del volante"), "ok");
        await refreshStatus(true);
      } catch (error) {
        fail(error);
        copy.disabled = false;
      }
      return;
    }

    if (save) {
      save.disabled = true;
      try {
        const result = await call("save_fanatec_profile_file", {
          game: save.dataset.fanatecSaveFile,
        });
        if (!result) {
          toast(t("Guardado cancelado"));
          return;
        }
        toast(tf("Perfil guardado en {0}", result.path), "ok");
        await refreshStatus(true);
      } catch (error) {
        fail(error);
      } finally {
        save.disabled = false;
      }
      return;
    }

    if (load) {
      load.disabled = true;
      try {
        const result = await call("load_fanatec_profile_file", {
          game: load.dataset.fanatecLoadFile,
        });
        if (!result) {
          toast(t("Carga cancelada"));
          return;
        }
        if (result.apply_error) {
          toast(
            tf(
              "Perfil cargado desde {0}; no se pudo aplicar: {1}",
              base(result.path),
              result.apply_error,
            ),
            "error",
          );
        } else if (result.applied > 0) {
          toast(
            tf("Perfil cargado y aplicado ({0} ajustes)", result.applied),
            "ok",
          );
        } else {
          toast(
            tf(
              "Perfil cargado ({0} ajustes); se aplicará al lanzar el juego",
              result.settings,
            ),
            "ok",
          );
        }
        await refreshStatus(true);
      } catch (error) {
        fail(error);
      } finally {
        load.disabled = false;
      }
    }
  });
}

function fanatecAccessDialog() {
  openModal({
    title: t("Preparar escritura de Fanatec"),
    html: `
      <p>${esc(
        t(
          "Para editar los ajustes, ETOL dará permiso de escritura al usuario sobre los atributos del driver. Solo ajustes: no toca el firmware.",
        ),
      )}</p>
      <p>${esc(t("Se creará esta regla udev:"))}</p>
      <pre class="games-tip-code">${esc(`/etc/udev/rules.d/70-etol-fanatec.rules
ACTION=="add|change", SUBSYSTEM=="ftec_tuning", RUN+="/bin/sh -c 'cd %S%p && chown -f <usuario> SEN FF FEI FOR SPR DPR NDP NFR NIN INT FFS FUL SHO BLI brF ACP DRI advanced_mode 2>/dev/null || true'"`)}</pre>
      <p class="option-help">${esc(
        t(
          "Se pedirá tu contraseña con pkexec. No se escribe nada en el volante al preparar el acceso.",
        ),
      )}</p>`,
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Preparar escritura"),
        primary: true,
        onClick: () => {
          $("#modal").close();
          fixFanatecAccess();
        },
      },
    ],
  });
}

async function fixFanatecAccess() {
  try {
    const text = await call("fix_fanatec_access");
    toast(text || t("Acceso preparado"), "ok");
    await refreshStatus(true);
  } catch (error) {
    fail(error);
  }
}

async function setFanatecEnabled(enabled) {
  try {
    const payload = await call("set_config", {
      key: "apps.fanatec_enabled",
      value: enabled ? "true" : "false",
    });
    state.config = payload.config;
    await refreshStatus(true);
    toast(`Fanatec ${enabled ? "activado" : "desactivado"}`, "ok");
    return true;
  } catch (error) {
    fail(error);
    return false;
  }
}

async function activateFanatec() {
  if (await setFanatecEnabled(true)) {
    await fixFanatecAccess();
  }
}

/** Explica que se va a preparar al activar Fanatec en Dispositivos. */
function fanatecEnableDialog() {
  const fan = state.snapshot?.fanatec ?? {};
  const driverText = fan.driver
    ? t("Driver hid-fanatecff detectado.")
    : t(
        "No se detecta el driver hid-fanatecff (fanatec-dkms). Instálalo antes de usar la configuración.",
      );
  openModal({
    title: t("Activar Fanatec CSL DD"),
    html: `
      <p>${esc(
        t(
          "Al activar Fanatec, ETOL preparará el acceso de escritura a los ajustes del volante.",
        ),
      )}</p>
      <ul>
        <li>${esc(
          t(
            "Creará /etc/udev/rules.d/70-etol-fanatec.rules con pkexec: solo da permiso sobre los ajustes, nunca sobre el firmware.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Necesita el driver hid-fanatecff (fanatec-dkms) cargado; sin él no se pueden leer ni aplicar los ajustes.",
          ),
        )}</li>
        <li>${esc(
          t(
            "Los cambios se aplican al SET activo del volante. No se actualiza firmware.",
          ),
        )}</li>
      </ul>
      <p class="option-help">${esc(driverText)}</p>`,
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Activar"),
        primary: true,
        onClick: () => {
          $("#modal").close();
          activateFanatec();
        },
      },
    ],
  });
}

/** Explica exactamente que regla udev se va a crear. */
function dcPedalsAccessDialog(after = null) {
  const extra = after
    ? `<p class="option-help">${esc(
        t(
          "Si prefieres no crearla ahora, puedes abrir la utilidad igualmente; no verá el pedal hasta que el acceso esté preparado.",
        ),
      )}</p>`
    : "";
  openModal({
    title: t("Preparar acceso HID de DC Pedals"),
    html: `
      <p>${esc(
        t(
          "Wine necesita permiso para abrir el dispositivo HID de los pedales (VID 0444, PID 20DC). ETOL creará esta regla udev:",
        ),
      )}</p>
      <pre class="games-tip-code">${esc(`/etc/udev/rules.d/70-etol-dcpedals.rules
# ETOL: DC Simracing pedals (DC2/DC3) - acceso HID para Wine.
KERNEL=="hidraw*", SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0444", ATTRS{idProduct}=="20dc", TAG+="uaccess"`)}</pre>
      <p>${esc(
        t(
          "Después recargará las reglas udev. Se pedirá tu contraseña con pkexec. No se escribe nada en los pedales: solo se concede acceso al usuario.",
        ),
      )}</p>
      <p>${esc(
        t(
          "Además, ETOL ajustará Wine en la botella de las utilidades para que la app reciba los informes reales del pedal. Wine 11 lo sustituía por un mando virtual SDL vacío; los juegos usan su propio prefijo y no se ven afectados.",
        ),
      )}</p>
      <p class="option-help">${esc(
        t(
          "Si SimHub o CrewChief están abiertos, ciérralos una vez para que Wine aplique el cambio.",
        ),
      )}</p>
      <p class="option-help">${esc(
        t(
          "Si el acceso sigue denegado, desconecta y vuelve a conectar el USB de los pedales.",
        ),
      )}</p>
      ${extra}`,
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      ...(after
        ? [
            {
              label: t("Abrir sin acceso"),
              onClick: () => {
                $("#modal").close();
                after();
              },
            },
          ]
        : []),
      {
        label: t("Preparar acceso"),
        primary: true,
        onClick: () => {
          $("#modal").close();
          fixDcPedalsAccess(after);
        },
      },
    ],
  });
}

async function fixDcPedalsAccess(then = null) {
  toast("Creando regla udev…");
  try {
    const text = await call("fix_dcpedals_access");
    const line = String(text ?? "")
      .split("\n")
      .map((value) => value.trim())
      .find(Boolean);
    toast(line || "Acceso HID preparado", "ok");
    await refreshStatus(true);
    if (then) await then();
  } catch (error) {
    fail(error);
  }
}

const SETUP_SCRIPTS = {
  install: "bottles-install",
  permissions: "bottles-user",
  library: "bottles-user",
  prefix: "prefix",
};

/** Devuelve el aviso que debe sustituir al mensaje por defecto. */
function setupBanner(snapshot) {
  const setup = snapshot.setup ?? {};
  const flatpak = setup.flatpak ?? {};
  if (!flatpak.available || flatpak.needs_install) return "install";
  if (!flatpak.permissions_ok) {
    const paths = flatpak.missing_paths ?? [];
    const onlyPaths =
      paths.length &&
      !flatpak.missing_home &&
      !flatpak.missing_host_etc &&
      !flatpak.missing_devices;
    return onlyPaths ? "library" : "permissions";
  }
  if (!setup.bottle_ready) return "prefix";
  if (setup.device_needs_fix) return "device";
  return null;
}

function renderMessages(snapshot) {
  const box = $("#messages");
  if (!box) return;
  const kind = setupBanner(snapshot);
  const automatic =
    snapshot.daemon_enabled ?? (state.config?.daemon?.enabled === true);
  if (!kind) {
    box.innerHTML = automatic
      ? `
      <div class="message default">
        <div class="message-kicker">modo automático</div>
        <strong>Abre el simulador. ETOL hace el resto.</strong>
        <p>La vigilancia automática levanta el puente y las apps elegidas al
        abrir el juego, y al cerrarlo para el puente y cierra CrewChief y
        SimHub. Si pulsas «Parar», se respeta hasta que cierres y vuelvas a
        abrir ese juego. Se cambia en Opciones.</p>
      </div>`
      : `
      <div class="message default">
        <div class="message-kicker">modo manual</div>
        <strong>Primero el simulador; después CrewChief y SimHub.</strong>
        <p>Abre el simulador y pulsa «Lanzar» en su ficha: ETOL arranca el
        puente, CrewChief y SimHub. Si vas a cambiar de simulador, pulsa «Parar»
        en la ficha del anterior antes de lanzar el siguiente. La vigilancia
        automática se activa en Opciones.</p>
      </div>`;
    translateDom(box);
    return;
  }
  const info = BANNERS[kind];
  box.innerHTML = `
    <button type="button" class="message important" data-setup="${kind}"
      title="Pulsa para ver qué se va a hacer y por qué">
      <span class="message-kicker">${info.kicker}</span>
      <strong>${info.title}</strong>
      <span class="message-more">Ver detalles y arreglarlo →</span>
    </button>`;
  translateDom(box);
}

function missingPermissions(flatpak) {
  const items = [];
  if (flatpak.missing_home) items.push("home");
  if (flatpak.missing_host_etc) items.push("host-etc");
  if (flatpak.missing_devices) items.push("devices=all (pad HF8)");
  (flatpak.missing_paths ?? []).forEach((path) => items.push(path));
  return items;
}

function setupDialog(kind) {
  const setup = state.snapshot?.setup ?? {};
  const flatpak = setup.flatpak ?? {};
  const scriptKey = SETUP_SCRIPTS[kind];
  const scopeHtml =
    flatpak.scope === "system"
      ? "Se aplicarán al Flatpak de sistema; ETOL pedirá autorización de administrador con <code>pkexec</code>."
      : "Se aplicarán con <code>flatpak override --user</code>.";
  let title = "";
  let html = "";
  let accept = "Aceptar";

  if (kind === "install") {
    title = "Instalar Bottles Flatpak";
    accept = "Instalar Bottles";
    html = `
      <p><strong>ETOL necesita Bottles Flatpak</strong> (de usuario o de
      sistema) para ejecutar SimHub y CrewChief en un prefijo aislado, sin
      mezclarlo con el resto del sistema.</p>
      <p>Se instalará <code>com.usebottles.bottles</code> desde flathub y se le
      darán solo estos permisos:</p>
      <ul>
        <li><code>home</code> y <code>host-etc</code>: lo normal para que Wine
        encuentre las fuentes y la configuración del sistema.</li>
        <li>Las bibliotecas de Steam que estén fuera del home (otros discos).</li>
        <li><code>devices=all</code>: para que el pad HF8 aparezca como
        <code>COM33</code>.</li>
      </ul>
      <p><strong>No se da acceso total al sistema</strong>: se quitan
      <code>host</code> y <code>host-os</code>.</p>
      <p class="setup-note">No se usa <code>sudo</code>. La instalación es para
      tu usuario y no toca Steam, los juegos ni sus prefijos.</p>`;
  } else if (kind === "library") {
    title = "Permisos para la nueva biblioteca de Steam";
    accept = "Aplicar permisos";
    const paths = (flatpak.missing_paths ?? [])
      .map((path) => `<li><code>${esc(path)}</code></li>`)
      .join("");
    html = `
      <p>Se ha detectado una nueva biblioteca de Steam:</p>
      <ul>${paths}</ul>
      <p>Bottles es Flatpak y necesita permiso para acceder a ella. Al aplicar
      los permisos también se revisan <code>home</code>, <code>host-etc</code>
      y <code>devices=all</code>. ${scopeHtml}</p>
      <p class="setup-note">Después reinicia Bottles/SimHub para que vean la
      biblioteca. No se toca el prefijo ni la configuración de los juegos.</p>`;
  } else if (kind === "permissions") {
    title = "Aplicar permisos a Bottles";
    accept = "Aplicar permisos";
    const missing = missingPermissions(flatpak);
    html = `
      <p>Bottles es Flatpak, pero le faltan permisos para que ETOL pueda
      trabajar:</p>
      <ul>${missing.map((item) => `<li><code>${esc(item)}</code></li>`).join("")}</ul>
      <p>${scopeHtml} Se aplican <code>home</code>, <code>host-etc</code>, las
      bibliotecas de Steam de otros discos y <code>devices=all</code> (pad
      HF8). Se quitan <code>host</code> y <code>host-os</code>.</p>
      <p class="setup-note">No se toca el prefijo ni la configuración de
      SimHub/CrewChief.</p>`;
  } else if (kind === "prefix") {
    title = "Crear la botella de SimHub y CrewChief";
    accept = "Crear prefijo e instalar";
    html = `
      <p>No existe la botella que ETOL usa para SimHub y CrewChief. El script
      hará, en este orden:</p>
      <ol>
        <li>Descargar el último <strong>GE-Proton</strong> de GitHub y
        registrarlo como runner de Bottles.</li>
        <li>Crear la botella <code>simhub</code> (64 bits, Windows 11).</li>
        <li>Instalar las dependencias: <code>dotnet48</code>,
        <code>vcrun2022</code>, <code>d3dcompiler_43</code>,
        <code>d3dx9</code> y fuentes.</li>
        <li>Descargar la última versión de <strong>CrewChief</strong> (MSI) y de
        <strong>SimHub</strong> (ZIP de GitHub) y abrir sus instaladores.</li>
      </ol>
      <div class="setup-callout">
        <strong>En los instaladores:</strong>
        <ul>
          <li><strong>CrewChief:</strong> al terminar, no marques
          «Run CrewChiefV4».</li>
          <li><strong>SimHub:</strong> desmarca <em>Install .NET Runtime</em>,
          <em>Install USB Display Drivers</em> e
          <em>Install Visual C++ Redistributables</em>. Al terminar, no lo
          ejecutes.</li>
        </ul>
        <p>Las dependencias ya las instala el script dentro del prefijo.</p>
      </div>
      <p class="setup-note">CrewChief se descarga del espejo oficial y puede ser
      una versión anterior. Ábrelo una vez al terminar y acepta la
      actualización antes de usarlo con los juegos.</p>
      <p class="setup-note">Puede tardar bastante: GE-Proton y SimHub son
      descargas grandes. No se toca ningún juego ni prefijo de Steam.</p>`;
  } else if (kind === "device") {
    title = "Reconfigurar el HF8";
    accept = "Reconfigurar HF8";
    html = `
      <p>${esc(setup.device_hint ?? "El pad está conectado, pero su puerto COM no apunta al dispositivo.")}</p>
      <p>Se volverá a crear el enlace <code>dosdevices/${esc(state.config?.hf8?.com_port ?? "COM33")}</code>
      hacia el dispositivo USB y se comprobará el registro del prefijo. No se
      escribe nada en el juego.</p>`;
  }

  const actions = [];
  if (scriptKey) {
    actions.push({
      label: "Ver script",
      onClick: () => previewScript(scriptKey, kind),
    });
  }
  if (kind === "device") {
    actions.push({
      label: "Ver Dispositivos",
      onClick: () => {
        $("#modal").close();
        showTab("dispositivos");
      },
    });
  }
  actions.push({
    label: accept,
    primary: true,
    onClick: () => (kind === "device" ? runDeviceFix() : runSetup(kind)),
  });

  openModal({ title, html, actions });
}

async function previewScript(key, backKind) {
  try {
    const data = await call("script_preview", { key });
    openModal({
      title: `script · ${data.path}`,
      text: data.content,
      actions: [
        {
          label: "Volver",
          onClick: () => setupDialog(backKind),
        },
      ],
    });
  } catch (error) {
    fail(error);
  }
}

const SETUP_TEXT = {
  install: {
    running: "Instalando Bottles Flatpak y aplicando permisos…",
    done: "Bottles Flatpak instalado.",
    toast: "Bottles Flatpak instalado",
  },
  permissions: {
    running: "Aplicando permisos al Flatpak de Bottles…",
    done: "Permisos aplicados.",
    toast: "Permisos de Bottles aplicados",
  },
  library: {
    running: "Aplicando permisos para la nueva biblioteca…",
    done: "Permisos aplicados.",
    toast: "Permisos de Bottles aplicados",
  },
  prefix: {
    running: "Creando runner, botella, dependencias e instaladores…",
    done: "Botella preparada. Revisa los instaladores que se hayan abierto.",
    toast: "Prefijo preparado",
  },
};

async function runSetup(kind) {
  const key = SETUP_SCRIPTS[kind];
  const info = SETUP_TEXT[kind];
  openModal({
    title: BANNERS[kind].title,
    html: `<div class="setup-state" id="setup-state">${info.running}</div>
      <div class="setup-progress" aria-hidden="true"><span id="setup-bar"></span></div>
      <p class="setup-stage" id="setup-stage">Preparando…</p>
      <pre class="setup-log" id="setup-log" hidden></pre>`,
    actions: [{ label: "Cerrar", onClick: () => $("#modal").close() }],
  });
  const closeButton = $("#modal-actions").querySelector("button");
  if (closeButton) closeButton.disabled = true;
  const bar = $("#setup-bar");
  const stage = $("#setup-stage");

  // El script deja su avance en un fichero; se consulta mientras corre.
  const timer = setInterval(async () => {
    try {
      const progress = await call("setup_progress", { key });
      if (progress?.stage) stage.textContent = progress.stage;
      if (typeof progress?.percent === "number") {
        bar.style.width = `${progress.percent}%`;
      }
    } catch {
      // La ventana puede haberse cerrado o el comando haber terminado.
    }
  }, 900);

  try {
    const result = await call("run_setup_script", { key });
    clearInterval(timer);
    const log = $("#setup-log");
    log.textContent = result.output || "(sin salida)";
    log.hidden = false;
    const stateBox = $("#setup-state");
    stateBox.className = `setup-state ${result.ok ? "ok" : "bad"}`;
    stateBox.textContent = result.ok
      ? translateValue(info.done)
      : `El script terminó con errores${result.code != null ? ` (código ${result.code})` : ""}. Revisa la salida.`;
    if (result.ok) {
      bar.style.width = "100%";
      stage.textContent = translateValue(info.done);
    } else {
      stage.textContent = "El script se detuvo; revisa la salida de abajo.";
    }
    if (closeButton) closeButton.disabled = false;
    if (result.ok) {
      toast(info.toast, "ok");
      const payload = await call("detect");
      await applyBootstrap(payload);
    }
  } catch (error) {
    clearInterval(timer);
    const stateBox = $("#setup-state");
    if (stateBox) {
      stateBox.className = "setup-state bad";
      stateBox.textContent = String(error?.message ?? error);
    }
    if (stage) stage.textContent = "No se pudo ejecutar el script.";
    if (closeButton) closeButton.disabled = false;
    fail(error);
  }
}

async function runDeviceFix() {
  openModal({
    title: "Reconfigurar el HF8",
    html: `<div class="setup-state" id="setup-state">Recreando el enlace del pad…</div>
      <pre class="setup-log" id="setup-log" hidden></pre>`,
    actions: [{ label: "Cerrar", onClick: () => $("#modal").close() }],
  });
  const closeButton = $("#modal-actions").querySelector("button");
  if (closeButton) closeButton.disabled = true;
  try {
    const output = await call("configure_hf8");
    const log = $("#setup-log");
    log.textContent = output || "(sin salida)";
    log.hidden = false;
    const stateBox = $("#setup-state");
    stateBox.className = "setup-state ok";
    stateBox.textContent = "Pad reconfigurado.";
    if (closeButton) closeButton.disabled = false;
    toast(output || "Pad HF8 configurado", "ok");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    const stateBox = $("#setup-state");
    if (stateBox) {
      stateBox.className = "setup-state bad";
      stateBox.textContent = String(error?.message ?? error);
    }
    if (closeButton) closeButton.disabled = false;
    fail(error);
  }
}

/* ----------------------------------------------------------------- doctor */

function renderDoctor(report) {
  const summary = $("#doctor-summary");
  const chips = [];
  if (report.failures) chips.push(`<span class="chip bad">${report.failures} fallo${report.failures === 1 ? "" : "s"}</span>`);
  if (report.warnings) chips.push(`<span class="chip warn">${report.warnings} aviso${report.warnings === 1 ? "" : "s"}</span>`);
  if (!report.failures && !report.warnings) chips.push(`<span class="chip ok">todo correcto</span>`);
  summary.innerHTML = chips.join("");
  translateDom(summary);

  $("#checks").innerHTML = report.checks
    .map(
      (check) => `
      <li class="check ${check.level}">
        <span class="mark"></span>
        <div class="check-main">
          <div class="check-title">${esc(check.title)}</div>
          <div class="check-detail">${esc(check.detail)}</div>
          ${check.fix ? `<code class="check-fix">${esc(check.fix)}</code>` : ""}
        </div>
      </li>`
    )
    .join("");
}

/* --------------------------------------------------------- puerto 8888 */

const PORT_8888 = 8888;

async function portCheckDialog() {
  try {
    const plan = await call("port_check_plan", { port: PORT_8888 });
    openModal({
      title: "Comprobar el puerto 8888",
      html: `
        <p>SimHub usa TCP <code>${PORT_8888}</code> para los dashboards por
        wifi. El doctor no puede leer las reglas del firewall sin permisos, así
        que esta comprobación se hace en una terminal con <code>sudo</code>.</p>
        <p>Comando que se ejecutará:</p>
        <pre class="config-output">${esc(plan.command)}</pre>
        <p>Comprobaciones internas:</p>
        <pre class="config-output">${esc(plan.checks.join("\n"))}</pre>
        <p class="setup-note">Cuando cierres la terminal, pulsa «Leer resultado».
        Si el puerto no está abierto, se mostrará el comando para abrirlo.</p>`,
      actions: [
        {
          label: "Abrir terminal",
          primary: true,
          onClick: () => openPortCheck(),
        },
        { label: "Leer resultado", onClick: () => readPortResult() },
        { label: "Cerrar", onClick: () => $("#modal").close() },
      ],
    });
  } catch (error) {
    fail(error);
  }
}

async function openPortCheck() {
  try {
    const plan = await call("open_port_check", { port: PORT_8888 });
    $("#modal-rich").innerHTML = `
      <p class="setup-note">Se ha abierto <code>${esc(plan.terminal)}</code> con
      <code>${esc(plan.command)}</code>. Escribe tu contraseña si te la pide,
      espera el resultado y cierra la terminal. Después pulsa «Leer resultado».</p>`;
    toast("Terminal abierta: escribe tu contraseña y espera el resultado", "ok");
  } catch (error) {
    fail(error);
  }
}

async function readPortResult() {
  try {
    const result = await call("port_check_result", { port: PORT_8888 });
    if (!result) {
      toast("Todavía no hay resultado; termina la comprobación en la terminal", "error");
      return;
    }
    const chip = result.ok
      ? '<span class="chip ok">● puerto abierto</span>'
      : '<span class="chip bad">● puerto cerrado o bloqueado</span>';
    const firewallFix =
      result.fix && /ufw|firewalld|firewall/i.test(result.fix);
    const fix = result.fix
      ? `<p>Para abrirlo:</p><pre class="config-output">${esc(result.fix)}</pre>`
      : "";
    const openButton = !result.ok && firewallFix
      ? `<div class="panel-actions"><button class="btn" id="btn-open-port-result"><span class="icon">⚡</span> ${esc(t("Abrir puerto"))}</button></div>`
      : "";
    $("#modal-rich").innerHTML = `
      <p>${chip}</p>
      <p>${esc(result.detail)}</p>${fix}${openButton}`;
    const openPort = $("#btn-open-port-result");
    if (openPort) {
      openPort.addEventListener("click", () => {
        $("#modal").close();
        firewallOpenDialog();
      });
    }
    toast(result.detail, result.ok ? "ok" : "error");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    fail(error);
  }
}

async function firewallOpenDialog() {
  try {
    const plan = await call("firewall_open_plan", { port: PORT_8888 });
    if (plan.firewall === "inactive") {
      openModal({
        title: t("Abrir el puerto 8888"),
        html: `<p>${esc(t("No hay un firewall activo; el puerto 8888 ya no está bloqueado."))}</p>`,
        actions: [{ label: t("Cerrar"), onClick: () => $("#modal").close() }],
      });
      return;
    }
    if (plan.firewall === "none" || !plan.available) {
      openModal({
        title: t("Abrir el puerto 8888"),
        html: `<p>${esc(t("No se detectó ufw ni firewalld. Abre el puerto 8888 en el firewall que uses."))}</p>`,
        actions: [{ label: t("Cerrar"), onClick: () => $("#modal").close() }],
      });
      return;
    }

    const lan = plan.lan || "—";
    openModal({
      title: t("Abrir el puerto 8888"),
      html: `
        <p>${esc(t("Se permitirá TCP 8888 solo a los equipos de tu red local, no a Internet."))}</p>
        <p><strong>${esc(t("Red local"))}:</strong> <code>${esc(lan)}</code></p>
        <p>${esc(t("Comando que se aplicará:"))}</p>
        <pre class="games-tip-code">${esc(plan.command || "")}</pre>
        <p class="option-help">${esc(t("Se pedirá tu contraseña con pkexec."))}</p>`,
      actions: [
        { label: t("Cancelar"), onClick: () => $("#modal").close() },
        {
          label: t("Abrir puerto"),
          primary: true,
          onClick: () => {
            $("#modal").close();
            applyFirewallPort();
          },
        },
      ],
    });
  } catch (error) {
    fail(error);
  }
}

async function applyFirewallPort() {
  try {
    const text = await call("open_firewall_port", { port: PORT_8888 });
    toast(text || t("Puerto abierto"), "ok");
    await refreshDoctor();
  } catch (error) {
    fail(error);
  }
}

async function refreshPortBadge() {
  const button = $("#btn-port");
  if (!button) return;
  try {
    const result = await call("port_check_result", { port: PORT_8888 });
    const wsCheck = (state.report?.checks ?? []).find(
      (check) => check.title === "SimHub WebSocket"
    );
    const listening = wsCheck ? wsCheck.level === "ok" : null;
    const warn = !result || !result.ok || listening === false;
    button.classList.toggle("warn", warn);
    button.title = !result
      ? "Aún no se ha comprobado el puerto 8888"
      : listening === false
        ? "SimHub no está escuchando en el puerto 8888"
        : result.ok
          ? "Puerto 8888 comprobado: abierto"
          : `Puerto 8888: ${result.detail}`;
  } catch {
    button.classList.add("warn");
  }
}

/* --------------------------------------------------------------- opciones */

function daemonGameList() {
  const snapshot = state.snapshot;
  if (snapshot?.games?.length) {
    return snapshot.games.filter((game) => game.installed);
  }
  const config = state.config ?? {};
  return Object.values(config.games ?? {}).filter((game) => game.installed);
}

function renderDaemonGames() {
  const container = $("#daemon-games");
  if (!container) return;

  const daemon = state.config?.daemon ?? {};
  const enabled = daemon.enabled === true;
  const row = $("#daemon-games-row");
  if (row) row.hidden = !enabled;
  container.classList.toggle("idle", !enabled);

  const games = daemonGameList();
  state.daemonGamesKey = games.map((game) => game.id).join("|");
  if (!enabled) return;

  if (!games.length) {
    container.innerHTML = `<p class="option-help">No hay simuladores instalados.</p>`;
    return;
  }

  container.innerHTML = games
    .map((game) => {
      const choice = (daemon.games ?? {})[game.id] ?? {};
      const checked = (value) => (value === false ? "" : " checked");
      const supported =
        Array.isArray(game.apps) && game.apps.length
          ? game.apps
          : ["crewchief", "simhub"];
      const crew = supported.includes("crewchief")
        ? `
          <label class="switch small" title="Abrir CrewChief con ${esc(game.name)}">
            <input type="checkbox" data-daemon-game="${esc(game.id)}" data-daemon-app="crewchief"${checked(choice.crewchief)}>
            <span class="switch-track"><span class="switch-thumb"></span></span>
            <span class="daemon-app-name">CrewChief</span>
          </label>`
        : "";
      const simhub = supported.includes("simhub")
        ? `
          <label class="switch small" title="Abrir SimHub con ${esc(game.name)}">
            <input type="checkbox" data-daemon-game="${esc(game.id)}" data-daemon-app="simhub"${checked(choice.simhub)}>
            <span class="switch-track"><span class="switch-thumb"></span></span>
            <span class="daemon-app-name">SimHub</span>
          </label>`
        : "";
      const ffbhub = supported.includes("ffbhub")
        ? `
          <label class="switch small" title="Abrir FFB-HUB con ${esc(game.name)}">
            <input type="checkbox" data-daemon-game="${esc(game.id)}" data-daemon-app="ffbhub"${choice.ffbhub === true ? " checked" : ""}>
            <span class="switch-track"><span class="switch-thumb"></span></span>
            <span class="daemon-app-name">FFB-HUB</span>
          </label>`
        : "";
      return `
        <div class="daemon-game">
          <span class="daemon-game-name">${esc(game.name)}</span>${ffbhub}${crew}${simhub}
        </div>`;
    })
    .join("");
}

function renderAutostart(status) {
  const input = $("#opt-autostart");
  if (!input) return;
  input.checked = status?.enabled === true;
  input.dataset.path = status?.path ?? "";
}

async function refreshAutostart() {
  try {
    const status = await call("autostart_status");
    state.autostart = status;
    renderAutostart(status);
  } catch (error) {
    // No es critico para arrancar ETOL: la opcion se queda como este.
    console.error("autostart:", error);
  }
}

function renderSystem(system) {
  const box = $("#system-info");
  if (!box) return;
  const info = system ?? {};
  const kind =
    info.kind === "atomic"
      ? t("Atomic")
      : info.kind === "classic"
        ? t("Clásico")
        : t("Desconocido");
  const distro = info.distro_name || info.distro || "—";
  const desktop = info.desktop_name || info.desktop || "—";
  const session =
    info.session === "wayland" ? "Wayland" : info.session === "x11" ? "X11" : "";
  const desktopText = session ? `${desktop} · ${session}` : desktop;
  const scope =
    info.flatpak_scope === "system"
      ? t("sistema")
      : info.flatpak_scope === "user"
        ? t("usuario")
        : t("no instalado");
  const paths = info.needs_path_normalization ? t("normalizadas") : t("sin cambios");
  const items = [
    [t("Sistema"), `${kind} · ${distro}`, info.kind === "unknown" ? "warn" : "ok"],
    [t("Escritorio"), desktopText, info.desktop === "unknown" ? "warn" : "ok"],
    [t("Home real"), info.home_real || "—", ""],
    [t("Flatpak"), scope, info.flatpak_scope === "none" ? "warn" : "ok"],
    [t("Paquetes"), info.package_backend || "—", ""],
    [t("Rutas"), paths, info.needs_path_normalization ? "ok" : ""],
  ];
  box.innerHTML = items
    .map(
      ([label, value, cls]) => `
      <div class="system-item">
        <div class="label">${esc(label)}</div>
        <div class="value ${cls}">${esc(value)}</div>
      </div>`
    )
    .join("");
  translateDom(box);
}

function renderOptions(payload = {}) {
  const cfg = payload.config ?? state.config ?? {};
  const logs = cfg.logs ?? {};
  const devices = cfg.devices ?? {};
  const daemon = cfg.daemon ?? {};
  const overlays = cfg.overlays ?? {};
  const ui = cfg.ui ?? {};

  $("#opt-logs-enabled").checked = logs.enabled !== false;
  document.querySelectorAll("[data-retention]").forEach((button) => {
    button.classList.toggle(
      "active",
      button.dataset.retention === String(logs.retention_days ?? 7)
    );
  });
  document.querySelectorAll("#opt-language [data-language]").forEach((button) => {
    button.classList.toggle(
      "active",
      button.dataset.language === String(ui.language ?? "auto")
    );
  });
  $("#opt-scan-usb").checked = devices.scan_usb !== false;
  $("#opt-daemon-enabled").checked = daemon.enabled === true;
  const desktop = cfg.system?.desktop ?? "unknown";
  const overlaySupported = desktop === "kde" || desktop === "hyprland";
  const overlayInput = $("#opt-kwin-overlay");
  overlayInput.checked =
    desktop === "hyprland"
      ? overlays.hyprland !== false
      : desktop === "kde"
        ? overlays.kwin !== false
        : false;
  overlayInput.disabled = !overlaySupported;
  $("#opt-share-last-profile").checked =
    cfg.monitors?.share_last_profile !== false;
  updateMonitorOptionText(state.monitor?.backend ?? desktop);
  renderDaemonGames();

  const path = payload.logs_path ?? state.logsPath;
  state.logsPath = path;
  $("#opt-logs-path").textContent = path || "—";
  $("#opt-logs-path").title = path || "";
  translateDom(document);
}

function showTab(name) {
  const tabs = [
    "juegos",
    "aplicaciones",
    "monitores",
    "dispositivos",
    "diagnostico",
    "opciones",
  ];
  const tab = tabs.includes(name) ? name : "juegos";
  document.querySelectorAll("[data-tab]").forEach((button) => {
    button.classList.toggle("active", button.dataset.tab === tab);
  });
  document.querySelectorAll("[data-panel]").forEach((panel) => {
    panel.hidden = panel.dataset.panel !== tab;
  });
  if (tab === "opciones") {
    if (state.config) refreshAutostart();
    if (state.config && !state.monitor) refreshMonitors();
  }
  if (tab === "monitores") {
    if (state.config) refreshMonitors();
    else if (state.monitor) renderMonitors();
  }
  try {
    localStorage.setItem("etol.tab", tab);
  } catch (_) {
    // sin almacenamiento local: seguimos igual
  }
}

/* --------------------------------------------------------------- refresco */

function renderPaths() {
  $("#path-config").textContent = `config: ${state.paths.config}`;
  $("#path-env").textContent = `entorno: ${state.paths.env}`;
  $("#path-config").title = state.paths.config;
  $("#path-env").title = state.paths.env;
}

async function refreshStatus(force = false) {
  try {
    const snapshot = await call("status");
    state.snapshot = snapshot;
    $("#clock").textContent = `actualizado ${new Date().toLocaleTimeString()}`;

    const key = JSON.stringify(snapshot);
    if (force || key !== state.statusKey) {
      state.statusKey = key;
      renderGames(snapshot);
      renderApps(snapshot);
      renderHf8(snapshot);
      renderUsbAccess(snapshot);
      renderDcPedalsHardware(snapshot);
      renderFanatec(snapshot);
      renderMessages(snapshot);
      const ids = daemonGameList().map((game) => game.id).join("|");
      if (ids !== state.daemonGamesKey) renderDaemonGames();
    }
  } catch (error) {
    fail(error);
  }
}

async function refreshDoctor() {
  try {
    state.report = await call("doctor_report");
    renderDoctor(state.report);
    await refreshPortBadge();
  } catch (error) {
    fail(error);
  }
}

function showPayloadBanner(info) {
  const banner = $("#banner");
  if (!banner) return;
  if (info && !info.ok) {
    const fix = info.fix ? `<code>${esc(info.fix)}</code>` : "";
    banner.innerHTML = `<strong>No se pudo preparar el payload de scripts.</strong>
      <span>${esc(info.detail)}</span>${fix}`;
    banner.hidden = false;
  } else {
    banner.hidden = true;
    banner.innerHTML = "";
  }
  translateDom(banner);
}

async function applyBootstrap(payload) {
  state.config = payload.config;
  const version = payload.version ? `v${payload.version}` : "v…";
  const versionNode = document.getElementById("app-version");
  if (versionNode) versionNode.textContent = version;
  state.lang = payload.language || "es";
  state.paths = { config: payload.config_path, env: payload.env_path };
  state.logsPath = payload.logs_path ?? state.logsPath;
  showPayloadBanner(payload.payload);
  renderPaths();
  renderOptions(payload);
  renderSystem(payload.config?.system);
  setLanguage(state.lang);
  await Promise.all([refreshStatus(true), refreshDoctor(), refreshAutostart()]);
  const activeTab = document.querySelector(".tab.active")?.dataset.tab;
  if (activeTab === "monitores" || activeTab === "opciones") {
    refreshMonitors();
  }
}

/* --------------------------------------------------------------- acciones */

function busy(button, value) {
  if (!button) return;
  button.classList.toggle("busy", value);
}

async function launchGame(button, game, mode = "todo") {
  if (mode === "stop") {
    await stopGame(button, game);
    return;
  }

  busy(button, true);
  try {
    const noHf8 =
      !$("#opt-hf8").checked ||
      state.config?.hf8?.enabled === false ||
      state.config?.devices?.scan_usb === false;
    const result = await call("launch", { game, mode, noHf8 });
    toast(`Lanzando ${game.toUpperCase()} · ${mode} (pid ${result.pid})`, "ok");
    setTimeout(() => refreshStatus(true), 1200);
    setTimeout(() => refreshStatus(true), 6000);
    setTimeout(refreshDoctor, 6000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

/* Para el puente y cierra SimHub y CrewChief. */
async function stopGame(button, game) {
  busy(button, true);
  toast(`Parando ${game.toUpperCase()}, SimHub y CrewChief…`);
  try {
    const report = await call("stop", { game });
    const parts = [report.bridge.ok ? "puente parado" : "el puente no se pudo parar"];

    const closed = report.apps.filter((app) => app.closed).map((app) => app.app);
    const open = report.apps.filter((app) => !app.closed).map((app) => app.app);
    if (closed.length) parts.push(`${closed.join(" y ")} cerrado${closed.length > 1 ? "s" : ""}`);
    if (open.length) parts.push(`${open.join(" y ")} sigue${open.length > 1 ? "n" : ""} abierto${open.length > 1 ? "s" : ""}`);

    const ok = report.bridge.ok && !open.length;
    toast(`${game.toUpperCase()} · ${parts.join(" · ")}`, ok ? "ok" : "error");
    setTimeout(() => refreshStatus(true), 800);
    setTimeout(() => refreshStatus(true), 4000);
    setTimeout(refreshDoctor, 4000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

function appLabel(app) {
  if (app === "simhub") return "SimHub";
  if (app === "crewchief") return "CrewChief";
  if (app === "ffbhub") return "FFB-HUB";
  return app;
}

async function openApp(button, app) {
  busy(button, true);
  try {
    const result = await call("start_app", { app });
    toast(`${appLabel(app)} arrancando (pid ${result.pid})`, "ok");
    setTimeout(() => refreshStatus(true), 2500);
    setTimeout(() => refreshStatus(true), 9000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

async function setFfbHubEnabled(enabled) {
  try {
    const payload = await call("set_config", {
      key: "apps.ffbhub_enabled",
      value: enabled ? "true" : "false",
    });
    state.config = payload.config;
    await refreshStatus(true);
    toast(`FFB-HUB ${enabled ? "activado" : "desactivado"}`, "ok");
  } catch (error) {
    fail(error);
  }
}

function ffbHubInstallDialog() {
  openModal({
    title: t("Instalar FFB-HUB"),
    html: `
      <p>${esc(
        t(
          "FFB-HUB (antes LMUFFB) genera la fuerza de dirección a partir de la telemetría de Le Mans Ultimate y RaceRoom. Sustituye el FFB del juego por uno más informativo: subviraje, bloqueo de ruedas, derrapes y carga de dirección.",
        ),
      )}</p>
      <p>${esc(
        t(
          "ETOL descargará el último release oficial y lo instalará en su propia botella (C:\\FFBHUB), no en el prefijo del juego. Se actualiza desde esta misma ficha.",
        ),
      )}</p>
      <ul>
        <li>${esc(t("Descarga de unos 2 MB desde el repositorio de coasting-nc."))}</li>
        <li>${esc(t("Selecciona tu volante en FFB Device y el juego (LMU o RaceRoom)."))}</li>
        <li>${esc(t("En LMU, desactiva Use Constant Steering Force Effect y pon FFB Strength al 100 %."))}</li>
        <li>${esc(t("En RaceRoom, desactiva el FFB del juego."))}</li>
        <li>${esc(t("Usa el juego en modo Borderless o VR."))}</li>
      </ul>
      <p class="option-help">${esc(
        t(
          "El programa es propietario y se descarga bajo su propia licencia; ETOL no lo redistribuye. Puedes desactivarlo cuando quieras con el interruptor de la ficha.",
        ),
      )}</p>`,
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Instalar ahora"),
        primary: true,
        onClick: () => {
          $("#modal").close();
          installFfbHub(false);
        },
      },
    ],
  });
}

async function installFfbHub(update) {
  toast(update ? "Actualizando FFB-HUB…" : "Instalando FFB-HUB…");
  try {
    const result = await call("install_ffbhub", { update });
    // Instalar o actualizar implica querer usarlo: deja el interruptor activo.
    await call("set_config", {
      key: "apps.ffbhub_enabled",
      value: "true",
    });
    toast(
      `FFB-HUB ${result.version} ${result.updated ? "actualizado" : "instalado"}`,
      "ok",
    );
    await refreshStatus(true);
  } catch (error) {
    fail(error);
    await refreshStatus(true);
  }
}

async function toggleFfbHubLaunch(button) {
  busy(button, true);
  try {
    await refreshStatus(true);
    const apps = state.snapshot?.apps ?? {};
    if (!apps.ffbhub_installed) {
      ffbHubInstallDialog();
      return;
    }
    if (apps.ffbhub?.running) {
      const report = await call("stop_app", { app: "ffbhub" });
      toast(
        report.closed ? "FFB-HUB cerrado" : `FFB-HUB: ${report.detail}`,
        report.closed ? "ok" : "error",
      );
    } else {
      const result = await call("start_app", { app: "ffbhub" });
      toast(`FFB-HUB arrancando (pid ${result.pid})`, "ok");
    }
    setTimeout(() => refreshStatus(true), 1200);
    setTimeout(() => refreshStatus(true), 6000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

function appRunningGlobal(app) {
  const apps = state.snapshot?.apps ?? {};
  if (app === "ffbhub") return Boolean(apps.ffbhub?.running);
  return app === "simhub"
    ? Boolean(apps.simhub?.running)
    : Boolean(apps.crewchief?.running);
}

function gameBridgeRunning(gameId) {
  return Boolean(
    (state.snapshot?.games ?? []).find((game) => game.id === gameId)
      ?.bridge_running
  );
}

function activeGameName() {
  return (
    (state.snapshot?.games ?? []).find((game) => game.bridge_running)?.name ?? ""
  );
}

async function toggleApp(button, app) {
  const name = appLabel(app);
  const gameId = button.dataset.game;
  busy(button, true);
  try {
    // Lee el estado real antes de decidir: si la app acaba de arrancar o de
    // cerrarse, el snapshot de 4 s puede estar desfasado y daria "ya esta en
    // marcha" al intentar abrirla.
    await refreshStatus(true);
    const running = appRunningGlobal(app);
    const anyBridge = (state.snapshot?.games ?? []).some(
      (game) => game.bridge_running
    );
    const activeHere = running && (gameBridgeRunning(gameId) || !anyBridge);
    if (activeHere) {
      const report = await call("stop_app", { app });
      const hint = !anyBridge
        ? " · vuelve a pulsarlo para arrancarlo con el puente del juego"
        : "";
      toast(
        report.closed
          ? `${name}: cerrado${hint}`
          : `${name}: no se pudo cerrar · ${report.detail}`,
        report.closed ? "ok" : "error"
      );
    } else if (running) {
      const active = activeGameName();
      toast(
        `${name} ya está en marcha${active ? ` (${active})` : ""}; ciérralo desde su ficha roja o Aplicaciones`,
        ""
      );
      return;
    } else if (anyBridge && !gameBridgeRunning(gameId)) {
      const active = activeGameName();
      toast(
        `Hay un puente activo${active ? ` (${active})` : ""}; pulsa Parar en su ficha antes de abrir ${name} aquí`,
        "error"
      );
      return;
    } else {
      const result = await call("start_app_for_game", { game: gameId, app });
      toast(
        `${name} arrancando${
          result.bridge_started
            ? result.bridge_ok
              ? " y puente del juego"
              : " (el puente no arrancó)"
            : ""
        }`,
        result.bridge_ok ? "ok" : "error"
      );
    }
    setTimeout(() => refreshStatus(true), 1200);
    setTimeout(() => refreshStatus(true), 6000);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

async function detectAll(button) {
  busy(button, true);
  toast("Escaneando Steam, Bottles y el pad…");
  try {
    const payload = await call("detect");
    await applyBootstrap(payload);
    toast("Detección actualizada", "ok");
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
}

/* --------------------------------------------------------------- eventos */

document.addEventListener("click", (event) => {
  const tabButton = event.target.closest("[data-tab]");
  if (tabButton) {
    showTab(tabButton.dataset.tab);
    return;
  }

  const detectButton = event.target.closest("[data-detect]");
  if (detectButton) {
    detectAll(detectButton);
    return;
  }

  const configButton = event.target.closest("[data-config]");
  if (configButton) {
    configGameDialog(configButton.dataset.config);
    return;
  }

  const dcpedalsButton = event.target.closest("[data-dcpedals]");
  if (dcpedalsButton) {
    if (dcpedalsButton.dataset.dcpedals === "launch") {
      toggleDcPedalsLaunch(dcpedalsButton);
    } else if (dcpedalsButton.dataset.dcpedals === "update") {
      if (!state.snapshot?.apps?.dcpedals_installed) {
        dcPedalsInstallDialog();
      } else {
        installDcPedals(true);
      }
    }
    return;
  }

  const ffbhubButton = event.target.closest("[data-ffbhub]");
  if (ffbhubButton) {
    if (ffbhubButton.dataset.ffbhub === "launch") {
      toggleFfbHubLaunch(ffbhubButton);
    } else if (ffbhubButton.dataset.ffbhub === "update") {
      installFfbHub(Boolean(state.snapshot?.apps?.ffbhub_installed));
    }
    return;
  }

  const appButton = event.target.closest("[data-app]");
  if (appButton) {
    if (appButton.dataset.game) {
      toggleApp(appButton, appButton.dataset.app);
    } else {
      openApp(appButton, appButton.dataset.app);
    }
    return;
  }

  const gameButton = event.target.closest("[data-game]");
  if (gameButton) {
    launchGame(gameButton, gameButton.dataset.game, gameButton.dataset.mode);
    return;
  }

  const setupButton = event.target.closest("[data-setup]");
  if (setupButton) {
    setupDialog(setupButton.dataset.setup);
    return;
  }

  const retentionButton = event.target.closest("[data-retention]");
  if (retentionButton) {
    const days = retentionButton.dataset.retention;
    saveOption("logs.retention_days", days, `Retención: ${days} día(s)`);
    return;
  }

  const openButton = event.target.closest("[data-open]");
  if (openButton) {
    call("open_path", { which: openButton.dataset.open })
      .then((path) => toast(`Abriendo ${path}`, "ok"))
      .catch(fail);
  }
});

$("#btn-refresh").addEventListener("click", async (event) => {
  busy(event.currentTarget, true);
  await Promise.all([refreshStatus(true), refreshDoctor()]);
  busy(event.currentTarget, false);
});

const fanatecRefresh = $("#btn-fanatec-refresh");
if (fanatecRefresh) {
  fanatecRefresh.addEventListener("click", async (event) => {
    busy(event.currentTarget, true);
    await refreshStatus(true);
    busy(event.currentTarget, false);
  });
}

const fanatecAccess = $("#btn-fanatec-access");
if (fanatecAccess) {
  fanatecAccess.addEventListener("click", () => fanatecAccessDialog());
}

const fanatecHidraw = $("#btn-fanatec-hidraw");
if (fanatecHidraw) {
  fanatecHidraw.addEventListener("click", async (event) => {
    const button = event.currentTarget;
    busy(button, true);
    try {
      await call("fix_fanatec_hidraw");
      toast(t("Regla hidraw de Fanatec instalada"), "ok");
      await refreshStatus(true);
    } catch (error) {
      fail(error);
    } finally {
      busy(button, false);
    }
  });
}
bindFanatecControls();

$("#btn-detect").addEventListener("click", (event) => detectAll(event.currentTarget));

$("#btn-doctor").addEventListener("click", async (event) => {
  busy(event.currentTarget, true);
  await refreshDoctor();
  busy(event.currentTarget, false);
});

$("#btn-port").addEventListener("click", () => portCheckDialog());
$("#btn-open-port").addEventListener("click", () => firewallOpenDialog());

$("#btn-fix").addEventListener("click", async (event) => {
  busy(event.currentTarget, true);
  try {
    const removed = await call("fix_locks");
    toast(
      removed.length ? `Locks borrados: ${removed.length}` : "No había locks huérfanos",
      "ok"
    );
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    fail(error);
  } finally {
    busy(event.currentTarget, false);
  }
});

$("#btn-hf8").addEventListener("click", async (event) => {
  busy(event.currentTarget, true);
  try {
    const output = await call("configure_hf8");
    toast(output || "Pad HF8 configurado", "ok");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    fail(error);
  } finally {
    busy(event.currentTarget, false);
  }
});

$("#btn-usb-fix").addEventListener("click", async (event) => {
  const button = event.currentTarget;
  busy(button, true);
  openModal({
    title: t("Preparar acceso USB"),
    html: `<div class="setup-state" id="setup-state">${esc(t("Pidiendo autorización…"))}</div>
      <pre class="setup-log" id="setup-log" hidden></pre>`,
    actions: [{ label: t("Cerrar"), onClick: () => $("#modal").close() }],
  });
  const closeButton = $("#modal-actions").querySelector("button");
  if (closeButton) closeButton.disabled = true;
  try {
    const output = await call("fix_usb_access");
    const log = $("#setup-log");
    log.textContent = output || "(sin salida)";
    log.hidden = false;
    const stateBox = $("#setup-state");
    stateBox.className = "setup-state ok";
    stateBox.textContent = t("Acceso USB preparado.");
    if (closeButton) closeButton.disabled = false;
    toast(t("Acceso USB preparado"), "ok");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    const stateBox = $("#setup-state");
    if (stateBox) {
      stateBox.className = "setup-state bad";
      stateBox.textContent = String(error?.message ?? error);
    }
    if (closeButton) closeButton.disabled = false;
    fail(error);
  } finally {
    busy(button, false);
  }
});

$("#btn-dcpedals-fix").addEventListener("click", () => dcPedalsAccessDialog());

$("#opt-dcpedals-enabled").addEventListener("change", async (event) => {
  const enabled = event.currentTarget.checked;
  const apps = state.snapshot?.apps ?? {};
  await setDcPedalsEnabled(enabled);
  if (enabled && !apps.dcpedals_installed) {
    toast("DC Pedals activado. Instala la app en Aplicaciones.", "ok");
  }
});

$("#opt-fanatec-enabled").addEventListener("change", async (event) => {
  const enabled = event.currentTarget.checked;
  if (enabled) {
    event.currentTarget.checked = false;
    fanatecEnableDialog();
    return;
  }
  await setFanatecEnabled(false);
});

// Los interruptores viven en el <summary>: que no plieguen la ficha al pulsarlos.
document
  .querySelectorAll("details.card-details > summary .switch")
  .forEach((label) => {
    label.addEventListener("click", (event) => event.stopPropagation());
  });

$("#opt-hf8-enabled").addEventListener("change", async (event) => {
  const enabled = event.currentTarget.checked;
  try {
    const payload = await call("set_config", {
      key: "hf8.enabled",
      value: enabled ? "true" : "false",
    });
    state.config = payload.config;
    toast(enabled ? "HF8 activado" : "HF8 desactivado", "ok");
    await refreshStatus(true);
  } catch (error) {
    event.currentTarget.checked = !enabled;
    fail(error);
  }
});

async function saveOption(key, value, message) {
  try {
    const payload = await call("set_config", { key, value });
    state.config = payload.config;
    renderOptions(payload);
    toast(message, "ok");
    await refreshStatus(true);
    setTimeout(refreshDoctor, 600);
  } catch (error) {
    fail(error);
    renderOptions();
  }
}

$("#opt-logs-enabled").addEventListener("change", (event) => {
  const enabled = event.currentTarget.checked;
  saveOption("logs.enabled", enabled ? "true" : "false", enabled ? "Logs activados" : "Logs desactivados");
});

$("#opt-scan-usb").addEventListener("change", (event) => {
  const enabled = event.currentTarget.checked;
  saveOption(
    "devices.scan_usb",
    enabled ? "true" : "false",
    enabled ? "Búsqueda USB activada" : "Búsqueda USB desactivada"
  );
  setTimeout(() => refreshStatus(true), 300);
});

$("#opt-daemon-enabled").addEventListener("change", (event) => {
  const enabled = event.currentTarget.checked;
  saveOption(
    "daemon.enabled",
    enabled ? "true" : "false",
    enabled ? "Vigilancia automática activada" : "Vigilancia automática desactivada"
  );
});

$("#opt-kwin-overlay").addEventListener("change", (event) => {
  const enabled = event.currentTarget.checked;
  const desktop = state.config?.system?.desktop;
  if (desktop !== "hyprland" && desktop !== "kde") {
    event.currentTarget.checked = false;
    return;
  }
  const key = desktop === "hyprland" ? "overlays.hyprland" : "overlays.kwin";
  saveOption(
    key,
    enabled ? "true" : "false",
    enabled ? "Dashboards sobre el juego activados" : "Dashboards sobre el juego desactivados"
  );
});

$("#btn-system-redetect").addEventListener("click", async (event) => {
  const button = event.currentTarget;
  busy(button, true);
  try {
    const system = await call("detect_system");
    if (state.config) state.config.system = system;
    renderSystem(system);
    renderOptions();
    toast("Entorno detectado actualizado", "ok");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
});

$("#opt-autostart").addEventListener("change", async (event) => {
  const input = event.currentTarget;
  const enabled = input.checked;
  input.disabled = true;
  try {
    const status = await call("set_autostart", { enabled });
    state.autostart = status;
    renderAutostart(status);
    toast(
      enabled ? "ETOL arrancará con el sistema" : "ETOL ya no arrancará con el sistema",
      "ok"
    );
  } catch (error) {
    input.checked = !enabled;
    fail(error);
  } finally {
    input.disabled = false;
  }
});

$("#opt-language").addEventListener("click", async (event) => {
  const button = event.target.closest("[data-language]");
  if (!button) return;
  const language = button.dataset.language;
  try {
    const payload = await call("set_config", {
      key: "ui.language",
      value: language,
    });
    state.config = payload.config;
    setLanguage(payload.language || "es");
    toast(t("Idioma actualizado"), "ok");
    await Promise.all([refreshStatus(true), refreshDoctor()]);
  } catch (error) {
    fail(error);
  }
});

$("#ffbhub-card").addEventListener("change", async (event) => {
  const input = event.target.closest("#ffbhub-enabled");
  if (!input) return;
  const enabled = input.checked;
  const apps = state.snapshot?.apps ?? {};
  if (enabled && !apps.ffbhub_installed) {
    input.checked = false;
    ffbHubInstallDialog();
    return;
  }
  await setFfbHubEnabled(enabled);
});

$("#dcpedals-card").addEventListener("change", async (event) => {
  const input = event.target.closest("#dcpedals-enabled");
  if (!input) return;
  const enabled = input.checked;
  const apps = state.snapshot?.apps ?? {};
  if (enabled && !apps.dcpedals_installed) {
    input.checked = false;
    dcPedalsInstallDialog();
    return;
  }
  await setDcPedalsEnabled(enabled);
});

$("#daemon-games").addEventListener("change", async (event) => {
  const input = event.target.closest("input[data-daemon-game]");
  if (!input) return;
  const game = input.dataset.daemonGame;
  const app = input.dataset.daemonApp;
  const value = input.checked;
  try {
    const payload = await call("set_config", {
      key: `daemon.games.${game}.${app}`,
      value: value ? "true" : "false",
    });
    state.config = payload.config;
    renderDaemonGames();
    toast(
      `${appLabel(app)} ${value ? "activado" : "desactivado"} para ${game}`,
      "ok"
    );
  } catch (error) {
    input.checked = !value;
    fail(error);
  }
});

$("#btn-env").addEventListener("click", async () => {
  try {
    const text = await call("env_preview");
    openModal({ title: "generated/entorno.sh", text });
  } catch (error) {
    fail(error);
  }
});

$("#modal-close").addEventListener("click", () => $("#modal").close());

$("#modal").addEventListener("click", (event) => {
  if (event.target === $("#modal")) $("#modal").close();
});

/* ------------------------------------------------ configuración de pantallas */

const DISPLAY_RESOLUTIONS = {
  "1080p": { width: 1920, height: 1080 },
  "1440p": { width: 2560, height: 1440 },
  "4K": { width: 3840, height: 2160 },
};

const DISPLAY_REFRESH_RATES = ["60", "120", "144", "165", "240"];
/** Opciones activas de serie: conservan el comportamiento anterior. */
const DEFAULT_DISPLAY_EXTRAS = ["hdr", "vrr"];

const GAMESCOPE_EXTRAS = [
  { id: "wayland", env: "PROTON_ENABLE_WAYLAND=1 SDL_VIDEODRIVER=wayland" },
  { id: "hdr", flag: "--hdr-enabled", env: "DXVK_HDR=1" },
  { id: "vrr", flag: "--adaptive-sync" },
  { id: "grab", flag: "--force-grab-cursor" },
  { id: "mangoapp", flag: "--mangoapp", nativeEnv: "MANGOHUD=1" },
  { id: "forcefs", flag: "--force-windows-fullscreen" },
  { id: "rt", flag: "--rt" },
  { id: "itm", flag: "--hdr-itm-enabled" },
  { id: "fsr4", env: "PROTON_FSR4_UPGRADE=1" },
  { id: "antilag", env: "ENABLE_LAYER_MESA_ANTI_LAG=1" },
  { id: "mesathread", env: "mesa_glthread=true" },
  { id: "radvgpl", env: "RADV_PERFTEST=gpl" },
  { id: "fsr", flag: "-F fsr --sharpness 5" },
  { id: "radv", env: "AMD_VULKAN_ICD=RADV" },
  { id: "nvapi", env: "PROTON_ENABLE_NVAPI=1" },
  { id: "dlss", env: "PROTON_DLSS_UPGRADE=1" },
  { id: "glsync", env: "__GL_SYNC_TO_VBLANK=0" },
  { id: "prime", env: "__GLX_VENDOR_LIBRARY_NAME=nvidia" },
  { id: "shadercache", env: "__GL_SHADER_DISK_CACHE=1" },
  { id: "shadercachekeep", env: "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1" },
  { id: "nis", flag: "-F nis --sharpness 5" },
];
const GAMESCOPE_EXTRA_IDS = new Set(GAMESCOPE_EXTRAS.map((extra) => extra.id));

/** Wrappers de rendimiento que se pueden anteponer al juego. */
const GAMEMODE_WRAPPERS = {
  none: {
    command: "",
    note: "No se añade ningún wrapper de rendimiento.",
  },
  gamemoderun: {
    command: "gamemoderun",
    note: "GameMode de Feral: Fedora, Nobara, Arch/CachyOS, Debian/Ubuntu y openSUSE (paquete gamemode). Es el estándar.",
  },
  "game-performance": {
    command: "game-performance",
    note: "CachyOS: viene con cachyos-settings y cambia el perfil de energía a rendimiento mientras juegas.",
  },
  gamerun: {
    command: "gamerun",
    note: "Solo si tu distribución incluye el comando gamerun (algunas configuraciones de Nobara/SteamOS). Comprueba con: command -v gamerun",
  },
};
const GAMEMODE_IDS = new Set(Object.keys(GAMEMODE_WRAPPERS));

let displayMode = "gamescope";
let displayScreens = "1";
let displayResolution = "1440p";
let displayRefresh = "144";
let displayGamemode = "none";
let displayExtras = new Set();
try {
  const savedMode = localStorage.getItem("etol.display.mode");
  if (savedMode === "gamescope" || savedMode === "native") displayMode = savedMode;
  const savedScreens = localStorage.getItem("etol.display.screens");
  if (savedScreens === "1" || savedScreens === "3") displayScreens = savedScreens;
  const savedRes = localStorage.getItem("etol.display.resolution");
  if (DISPLAY_RESOLUTIONS[savedRes]) displayResolution = savedRes;
  const savedRefresh = localStorage.getItem("etol.display.refresh");
  if (DISPLAY_REFRESH_RATES.includes(savedRefresh)) displayRefresh = savedRefresh;
  const savedGamemode = localStorage.getItem("etol.display.gamemode");
  if (GAMEMODE_IDS.has(savedGamemode)) displayGamemode = savedGamemode;
  if (!savedScreens) {
    const oldPreset = localStorage.getItem("etol.gamescope");
    if (oldPreset === "7680x1440") displayScreens = "3";
  }
  const savedExtras = JSON.parse(
    localStorage.getItem("etol.display.extras") ||
      localStorage.getItem("etol.gamescope.extras") ||
      "[]"
  );
  if (Array.isArray(savedExtras)) {
    displayExtras = new Set(savedExtras.filter((id) => GAMESCOPE_EXTRA_IDS.has(id)));
  }
  // Migracion: HDR y VRR pasan de fijos a opcionales sin apagarlos de golpe.
  if (localStorage.getItem("etol.display.extrasVersion") !== "2") {
    DEFAULT_DISPLAY_EXTRAS.forEach((id) => displayExtras.add(id));
    localStorage.setItem("etol.display.extrasVersion", "2");
    localStorage.setItem("etol.display.extras", JSON.stringify([...displayExtras]));
  }
} catch (_) {
  // sin almacenamiento local: valores por defecto
}

function displayResolutionData() {
  return DISPLAY_RESOLUTIONS[displayResolution] ?? DISPLAY_RESOLUTIONS["1440p"];
}

function displayWidth() {
  const res = displayResolutionData();
  return displayScreens === "3" ? res.width * 3 : res.width;
}

function displayHeight() {
  return displayResolutionData().height;
}

function displayExtrasChosen() {
  return GAMESCOPE_EXTRAS.filter(
    (extra) =>
      displayExtras.has(extra.id) &&
      // El HDR inverso no tiene sentido sin la salida HDR.
      (extra.id !== "itm" || displayExtras.has("hdr"))
  );
}

function displayWrapper() {
  return GAMEMODE_WRAPPERS[displayGamemode]?.command ?? "";
}

function gamemodeNote() {
  return t(
    GAMEMODE_WRAPPERS[displayGamemode]?.note ?? GAMEMODE_WRAPPERS.none.note
  );
}

function displayCommand() {
  const envs = displayExtrasChosen().map((extra) => extra.env).filter(Boolean);
  // Extras que tienen equivalente fuera de gamescope (MangoHud: MANGOHUD=1).
  const nativeEnvs = displayExtrasChosen()
    .map((extra) => extra.nativeEnv)
    .filter(Boolean);
  const wrapper = displayWrapper();
  const tail = wrapper ? [wrapper, "%command%"] : ["%command%"];
  if (displayMode === "native") {
    return [...envs, ...nativeEnvs, ...tail].join(" ");
  }
  const flags = displayExtrasChosen().map((extra) => extra.flag).filter(Boolean);
  const width = displayWidth();
  const height = displayHeight();
  const base = [
    "gamescope",
    `-W ${width}`,
    `-H ${height}`,
    `-w ${width}`,
    `-h ${height}`,
    `-r ${displayRefresh}`,
    "-b",
  ];
  return [...envs, ...base, ...flags, "--", ...tail].join(" ");
}

function displayNote() {
  const width = displayWidth();
  const height = displayHeight();
  if (displayMode === "native") {
    const target =
      displayScreens === "3"
        ? tf("el triple screen a {0}×{1}", width, height)
        : tf("la resolución {0}×{1}", width, height);
    return tf(
      "Sin gamescope: configura en el juego {0}. ETOL mantiene los dashboards encima con la regla de KWin.",
      target
    );
  }
  return t(
    "Gamescope con -b (nunca -f). Ajusta la frecuencia, HDR y Adaptive Sync arriba. Para los dashboards, activa «Dashboards sobre el juego» en Opciones o usa esta línea como alternativa."
  );
}

function renderDisplayConfig() {
  document.querySelectorAll("#display-mode [data-mode]").forEach((button) => {
    button.classList.toggle("active", button.dataset.mode === displayMode);
  });
  document.querySelectorAll("#display-screens [data-screens]").forEach((button) => {
    button.classList.toggle("active", button.dataset.screens === displayScreens);
  });
  document.querySelectorAll("#display-resolution [data-resolution]").forEach((button) => {
    button.classList.toggle("active", button.dataset.resolution === displayResolution);
  });
  document.querySelectorAll("#display-refresh [data-refresh]").forEach((button) => {
    button.classList.toggle("active", button.dataset.refresh === displayRefresh);
  });
  document.querySelectorAll("#display-gamemode [data-gamemode]").forEach((button) => {
    button.classList.toggle("active", button.dataset.gamemode === displayGamemode);
  });
  const gamemodeNoteNode = $("#gamemode-note");
  if (gamemodeNoteNode) gamemodeNoteNode.textContent = gamemodeNote();
  document.querySelectorAll("#display-config input[data-extra]").forEach((input) => {
    const itmDisabled = input.dataset.extra === "itm" && !displayExtras.has("hdr");
    input.checked = displayExtras.has(input.dataset.extra) && !itmDisabled;
    input.disabled = itmDisabled;
  });
  const note = $("#display-note");
  if (note) note.textContent = displayNote();
  const command = $("#display-command");
  if (command) command.textContent = displayCommand();
  translateDom($("#display-config"));
}

function saveDisplayConfig() {
  try {
    localStorage.setItem("etol.display.mode", displayMode);
    localStorage.setItem("etol.display.screens", displayScreens);
    localStorage.setItem("etol.display.resolution", displayResolution);
    localStorage.setItem("etol.display.refresh", displayRefresh);
    localStorage.setItem("etol.display.gamemode", displayGamemode);
    localStorage.setItem("etol.display.extras", JSON.stringify([...displayExtras]));
  } catch (_) {
    // sin almacenamiento local: vale para esta sesión
  }
}

function fallbackCopy(text) {
  const area = document.createElement("textarea");
  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  const ok = document.execCommand("copy");
  area.remove();
  if (!ok) throw new Error("No se pudo copiar el comando");
}

function copyText(text) {
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard
      .writeText(text)
      .catch(() => Promise.resolve(fallbackCopy(text)));
  }
  return Promise.resolve(fallbackCopy(text));
}

renderDisplayConfig();

$("#display-mode").addEventListener("click", (event) => {
  const button = event.target.closest("[data-mode]");
  if (!button) return;
  displayMode = button.dataset.mode;
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#display-screens").addEventListener("click", (event) => {
  const button = event.target.closest("[data-screens]");
  if (!button) return;
  displayScreens = button.dataset.screens;
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#display-resolution").addEventListener("click", (event) => {
  const button = event.target.closest("[data-resolution]");
  if (!button) return;
  displayResolution = button.dataset.resolution;
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#display-refresh").addEventListener("click", (event) => {
  const button = event.target.closest("[data-refresh]");
  if (!button) return;
  displayRefresh = button.dataset.refresh;
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#display-gamemode").addEventListener("click", (event) => {
  const button = event.target.closest("[data-gamemode]");
  if (!button) return;
  displayGamemode = button.dataset.gamemode;
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#btn-display-config").addEventListener("click", () => {
  renderDisplayConfig();
  const dialog = $("#display-config");
  if (dialog && !dialog.open) dialog.showModal();
});

$("#btn-guide").addEventListener("click", async () => {
  try {
    await call("open_guide");
  } catch (error) {
    fail(error);
  }
});

$("#display-config-close").addEventListener("click", () => {
  const rules = $("#window-rule-dialog");
  if (rules?.open) rules.close();
  $("#display-config").close();
});

$("#display-config").addEventListener("click", (event) => {
  if (event.target === $("#display-config")) {
    const rules = $("#window-rule-dialog");
    if (rules?.open) rules.close();
    $("#display-config").close();
  }
});

$("#display-config").addEventListener("change", (event) => {
  const input = event.target.closest("input[data-extra]");
  if (!input) return;
  if (input.checked) displayExtras.add(input.dataset.extra);
  else displayExtras.delete(input.dataset.extra);
  // Sin HDR no se puede pedir el tonemapping inverso.
  if (input.dataset.extra === "hdr" && !input.checked) displayExtras.delete("itm");
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#display-reset").addEventListener("click", () => {
  displayMode = "gamescope";
  displayScreens = "1";
  displayResolution = "1440p";
  displayRefresh = "144";
  displayGamemode = "none";
  displayExtras = new Set(DEFAULT_DISPLAY_EXTRAS);
  saveDisplayConfig();
  renderDisplayConfig();
});

$("#btn-copy-display").addEventListener("click", async () => {
  try {
    await copyText(displayCommand());
    toast("Comando copiado", "ok");
  } catch (error) {
    fail(error);
  }
});

/* ------------------------------------------- reglas de ventana por juego */

let ruleSetup = null;
let ruleDesktop = "hyprland";
let ruleMonitors = [];
let ruleMonitorsError = null;
let ruleSelectedMonitors = new Set();

function ruleCurrentGame() {
  return $("#rule-game")?.value ?? "";
}

function ruleGameInfo(id = ruleCurrentGame()) {
  return (ruleSetup?.games ?? []).find((game) => game.id === id) ?? null;
}

function ruleSaved(desktop, game) {
  return (
    (ruleSetup?.rules ?? []).find(
      (rule) => rule.desktop === desktop && rule.game === game
    ) ?? null
  );
}

function defaultRuleMonitors(monitors) {
  if (!monitors?.length) return [];
  const groups = [];
  for (const monitor of monitors) {
    let group = groups.find(
      (item) => item.y === monitor.y && item.height === monitor.height
    );
    if (!group) {
      group = { y: monitor.y, height: monitor.height, items: [] };
      groups.push(group);
    }
    group.items.push(monitor);
  }
  let best = null;
  for (const group of groups) {
    const items = [...group.items].sort((a, b) => a.x - b.x);
    let right = items[0].x;
    let contiguous = true;
    let area = 0;
    for (let index = 0; index < items.length; index += 1) {
      if (index > 0 && items[index].x !== right) {
        contiguous = false;
        break;
      }
      right = items[index].x + items[index].width;
      area += items[index].width * items[index].height;
    }
    if (contiguous && items.length === 3 && (!best || area > best.area)) {
      best = { items, area };
    }
  }
  if (best) return best.items.map((monitor) => monitor.name);
  const focused =
    monitors.find((monitor) => monitor.focused) ??
    monitors.find((monitor) => monitor.primary) ??
    monitors[0];
  return focused ? [focused.name] : [];
}

function defaultRuleMonitorsFor(desktop, monitors) {
  if (desktop === "niri") {
    const focused =
      monitors.find((monitor) => monitor.focused) ??
      monitors.find((monitor) => monitor.primary) ??
      monitors[0];
    return focused ? [focused.name] : [];
  }
  return defaultRuleMonitors(monitors);
}

function selectedRuleMonitors() {
  return ruleMonitors.filter((monitor) => ruleSelectedMonitors.has(monitor.name));
}

function updateRuleResolution() {
  const width = Number($("#rule-width").value) || 0;
  const height = Number($("#rule-height").value) || 0;
  const node = $("#rule-resolution");
  if (!node) return;
  node.textContent =
    width > 0 && height > 0 ? tf("Resolución: {0}×{1}", width, height) : "";
}

function updateGeometryFromMonitors() {
  const selected = selectedRuleMonitors();
  if (!selected.length) return;
  $("#rule-x").value = Math.min(...selected.map((monitor) => monitor.x));
  $("#rule-y").value = Math.min(...selected.map((monitor) => monitor.y));
  $("#rule-width").value = Math.max(
    ...selected.map((monitor) => monitor.x + monitor.width)
  ) - Number($("#rule-x").value);
  $("#rule-height").value = Math.max(
    ...selected.map((monitor) => monitor.y + monitor.height)
  ) - Number($("#rule-y").value);
  updateRuleResolution();
}

function setRuleGeometry(rule) {
  $("#rule-x").value = rule.x ?? 0;
  $("#rule-y").value = rule.y ?? 0;
  $("#rule-width").value = rule.width ?? 0;
  $("#rule-height").value = rule.height ?? 0;
  updateRuleResolution();
}

function setRuleOptions(rule) {
  $("#rule-borderless").checked = rule?.borderless !== false;
  $("#rule-suppress").checked = rule?.suppress_fullscreen !== false;
  $("#rule-dms-bars").checked = rule?.hide_dms_bars === true;
  $("#rule-kwin-script").checked = rule?.kwin_script === true;
}

function renderRuleMonitors() {
  const box = $("#rule-monitors");
  if (!box) return;
  box.innerHTML = "";
  if (ruleMonitorsError) {
    const note = document.createElement("span");
    note.className = "rule-empty";
    note.textContent = tf(
      "No se pudieron detectar los monitores: {0}. Introduce la región manualmente.",
      ruleMonitorsError
    );
    box.appendChild(note);
    return;
  }
  if (!ruleMonitors.length) {
    const note = document.createElement("span");
    note.className = "rule-empty";
    note.textContent = t(
      "Sin monitores detectados; escribe la región manualmente."
    );
    box.appendChild(note);
    return;
  }
  for (const monitor of ruleMonitors) {
    const label = document.createElement("label");
    label.className = "rule-monitor";
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = ruleSelectedMonitors.has(monitor.name);
    input.addEventListener("change", () => {
      if (input.checked) ruleSelectedMonitors.add(monitor.name);
      else ruleSelectedMonitors.delete(monitor.name);
      updateGeometryFromMonitors();
      renderRuleNote();
    });
    const text = document.createElement("span");
    const name = document.createElement("strong");
    name.textContent = monitor.name;
    const detail = document.createElement("small");
    detail.textContent = `${monitor.x}, ${monitor.y} · ${monitor.width}×${monitor.height}`;
    text.append(name, detail);
    label.append(input, text);
    box.appendChild(label);
  }
}

function updateRuleVisibility() {
  document.querySelectorAll("#rule-desktop [data-rule-desktop]").forEach((button) => {
    button.classList.toggle(
      "active",
      button.dataset.ruleDesktop === ruleDesktop
    );
  });
  const dmsWrap = $("#rule-dms-wrap");
  if (dmsWrap) {
    dmsWrap.hidden = !(ruleDesktop === "hyprland" && ruleSetup?.dms_present);
  }
  const scriptWrap = $("#rule-script-wrap");
  if (scriptWrap) scriptWrap.hidden = ruleDesktop !== "kde";
  const monitorRow = $("#rule-monitor-row");
  if (monitorRow) monitorRow.hidden = false;
  const geometryRow = document.querySelector(".rule-geometry");
  if (geometryRow) geometryRow.hidden = ruleDesktop === "niri";
  const borderlessWrap = $("#rule-borderless-wrap");
  if (borderlessWrap) borderlessWrap.hidden = ruleDesktop === "niri";
  updateRuleResolution();
}

function renderRuleNote() {
  const note = $("#rule-note");
  if (!note || !ruleSetup) return;
  let text;
  if (ruleDesktop === "hyprland") {
    const path = ruleSetup.hyprland_games_path || "~/.config/hypr/etol-games.lua";
    text = tf(
      'Se guardará en {0} y se cargará con require("etol-games") desde hyprland.lua. No se modifica ~/.config/hypr/dms/user.lua. Si el perfil de monitores activo deja un monitor libre, SimHub y CrewChief se abrirán en él.',
      path
    );
  } else if (ruleDesktop === "niri") {
    const path = ruleSetup.niri_games_path || "~/.config/niri/etol-games.kdl";
    text = tf(
      "Se guardará en {0} y se cargará con include desde config.kdl. En niri la regla quita el borde y las esquinas redondeadas del simulador y evita que abra en pantalla completa; no puede abarcar varios monitores. Marca el monitor del juego: ETOL abrirá SimHub y CrewChief en otro monitor libre si lo hay. La barra superior se oculta desde la configuración de tu shell (por ejemplo, auto-ocultar en DMS).",
      path
    );
  } else {
    const path = ruleSetup.kwin_rules_path || "~/.config/kwinrulesrc";
    text = tf(
      "Se guardará en {0}. El script opcional se instala en ~/.local/share/kwin/scripts. Si el perfil de monitores activo deja un monitor libre, SimHub y CrewChief se abrirán en él.",
      path
    );
  }
  if (ruleSaved(ruleDesktop, ruleCurrentGame())) {
    text += ` ${t("Ya existe una regla para este simulador; al crear se actualizará.")}`;
  }
  note.textContent = text;
  const saved = ruleSaved(ruleDesktop, ruleCurrentGame());
  const button = $("#btn-create-window-rule");
  if (button) {
    button.textContent = saved ? t("Actualizar regla") : t("Crear regla");
  }
  const deleteButton = $("#btn-delete-window-rule");
  if (deleteButton) deleteButton.hidden = !saved;
}

async function loadRuleMonitors(resetSelection) {
  try {
    const result = await call("window_rule_monitors", { desktop: ruleDesktop });
    ruleMonitors = result.monitors ?? [];
    ruleMonitorsError = result.error ?? null;
  } catch (error) {
    ruleMonitors = [];
    ruleMonitorsError = error?.message ?? String(error);
  }
  const saved = ruleSaved(ruleDesktop, ruleCurrentGame());
  if (saved) {
    const available = new Set(ruleMonitors.map((monitor) => monitor.name));
    ruleSelectedMonitors = new Set(
      (saved.monitors ?? []).filter((name) => available.has(name))
    );
    renderRuleMonitors();
    setRuleGeometry(saved);
    setRuleOptions(saved);
  } else {
    if (resetSelection) {
      ruleSelectedMonitors = new Set(
        defaultRuleMonitorsFor(ruleDesktop, ruleMonitors)
      );
    } else {
      const available = new Set(ruleMonitors.map((monitor) => monitor.name));
      ruleSelectedMonitors = new Set(
        [...ruleSelectedMonitors].filter((name) => available.has(name))
      );
      if (!ruleSelectedMonitors.size) {
        ruleSelectedMonitors = new Set(
          defaultRuleMonitorsFor(ruleDesktop, ruleMonitors)
        );
      }
    }
    renderRuleMonitors();
    if (resetSelection) updateGeometryFromMonitors();
    const game = ruleGameInfo();
    setRuleOptions({
      borderless: true,
      suppress_fullscreen: true,
      hide_dms_bars: ruleSetup?.dms_present === true,
      kwin_script:
        ruleDesktop === "kde" && game?.kwin_script_default === true,
    });
  }
  updateRuleVisibility();
  renderRuleNote();
}

async function openWindowRuleDialog() {
  try {
    ruleSetup = await call("window_rule_setup");
  } catch (error) {
    fail(error);
    return;
  }
  const select = $("#rule-game");
  select.innerHTML = "";
  for (const game of ruleSetup.games ?? []) {
    const option = document.createElement("option");
    option.value = game.id;
    option.textContent = `${game.name}${game.installed ? ` · ${t("instalado")}` : ""}`;
    select.appendChild(option);
  }
  const preferred =
    (ruleSetup.games ?? []).find((game) => game.installed) ??
    (ruleSetup.games ?? [])[0];
  if (preferred) select.value = preferred.id;
  ruleDesktop =
    ruleSetup.desktop === "niri" && ruleSetup.niri_available
      ? "niri"
      : ruleSetup.desktop === "kde"
        ? "kde"
        : ruleSetup.desktop === "hyprland"
          ? "hyprland"
          : ruleSetup.hyprland_available
            ? "hyprland"
            : ruleSetup.kwin_available
              ? "kde"
              : ruleSetup.niri_available
                ? "niri"
                : "kde";
  $("#rule-status").hidden = true;
  $("#rule-status").classList.remove("error");
  await loadRuleMonitors(true);
  const dialog = $("#window-rule-dialog");
  translateDom(dialog);
  if (!dialog.open) dialog.showModal();
}

$("#btn-window-rule").addEventListener("click", () => {
  openWindowRuleDialog();
});

$("#rule-desktop").addEventListener("click", async (event) => {
  const button = event.target.closest("[data-rule-desktop]");
  if (!button || button.dataset.ruleDesktop === ruleDesktop) return;
  ruleDesktop = button.dataset.ruleDesktop;
  $("#rule-status").hidden = true;
  await loadRuleMonitors(true);
});

$("#rule-game").addEventListener("change", () => {
  const saved = ruleSaved(ruleDesktop, ruleCurrentGame());
  if (saved) {
    const available = new Set(ruleMonitors.map((monitor) => monitor.name));
    ruleSelectedMonitors = new Set(
      (saved.monitors ?? []).filter((name) => available.has(name))
    );
    renderRuleMonitors();
    setRuleGeometry(saved);
    setRuleOptions(saved);
  } else {
    if (!selectedRuleMonitors().length) {
      ruleSelectedMonitors = new Set(
        defaultRuleMonitorsFor(ruleDesktop, ruleMonitors)
      );
      renderRuleMonitors();
      updateGeometryFromMonitors();
    }
    const game = ruleGameInfo();
    setRuleOptions({
      borderless: $("#rule-borderless").checked,
      suppress_fullscreen: $("#rule-suppress").checked,
      hide_dms_bars: $("#rule-dms-bars").checked,
      kwin_script:
        ruleDesktop === "kde" && game?.kwin_script_default === true,
    });
  }
  renderRuleNote();
  updateRuleVisibility();
});

for (const selector of ["#rule-x", "#rule-y", "#rule-width", "#rule-height"]) {
  $(selector).addEventListener("input", updateRuleResolution);
}

$("#btn-create-window-rule").addEventListener("click", async (event) => {
  const button = event.currentTarget;
  const game = ruleCurrentGame();
  if (!game) {
    toast("Elige un simulador", "error");
    return;
  }
  const rule = {
    game,
    desktop: ruleDesktop,
    monitors: [...ruleSelectedMonitors],
    x: Number($("#rule-x").value) || 0,
    y: Number($("#rule-y").value) || 0,
    width: Number($("#rule-width").value) || 0,
    height: Number($("#rule-height").value) || 0,
    borderless: ruleDesktop === "niri" ? true : $("#rule-borderless").checked,
    suppress_fullscreen: $("#rule-suppress").checked,
    hide_dms_bars: ruleDesktop === "hyprland" && $("#rule-dms-bars").checked,
    kwin_script: ruleDesktop === "kde" && $("#rule-kwin-script").checked,
  };
  if (ruleDesktop !== "niri" && (rule.width <= 0 || rule.height <= 0)) {
    toast("Indica un ancho y alto válidos.", "error");
    return;
  }
  const existing = Boolean(ruleSaved(ruleDesktop, game));
  const status = $("#rule-status");
  button.disabled = true;
  busy(button, true);
  try {
    const result = await call("save_window_rule", { rule });
    ruleSetup.rules = (ruleSetup.rules ?? []).filter(
      (item) =>
        !(
          item.desktop === result.rule.desktop &&
          item.game === result.rule.game
        )
    );
    ruleSetup.rules.push(result.rule);
    const info = ruleGameInfo(game);
    const message = tf(
      existing ? "Regla de {0} actualizada" : "Regla de {0} creada",
      info?.name ?? game
    );
    const lines = [message, tf("Guardado en {0}", result.path)];
    if (result.script) lines.push(tf("Script de KWin: {0}", result.script));
    for (const warning of result.warnings ?? []) {
      lines.push(tf("Aviso: {0}", warning));
    }
    status.textContent = lines.join("\n");
    status.classList.remove("error");
    status.hidden = false;
    toast(message, "ok");
    renderRuleNote();
  } catch (error) {
    status.textContent =
      typeof error === "string" ? error : error?.message ?? String(error);
    status.classList.add("error");
    status.hidden = false;
    fail(error);
  } finally {
    button.disabled = false;
    busy(button, false);
  }
});

function ruleDesktopLabel(code) {
  if (code === "kde") return "KDE Plasma";
  if (code === "niri") return "niri";
  return "Hyprland";
}

function confirmDeleteWindowRule() {
  const game = ruleCurrentGame();
  const saved = ruleSaved(ruleDesktop, game);
  if (!saved) return;
  const info = ruleGameInfo(game);
  openModal({
    title: t("¿Borrar la regla?"),
    text: tf(
      "Se eliminará la regla de {0} para {1}.",
      info?.name ?? game,
      ruleDesktopLabel(ruleDesktop)
    ),
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Sí, borrar"),
        onClick: () => {
          $("#modal").close();
          deleteWindowRule(game);
        },
      },
    ],
  });
}

async function deleteWindowRule(game) {
  const status = $("#rule-status");
  const button = $("#btn-delete-window-rule");
  if (button) button.disabled = true;
  try {
    const result = await call("delete_window_rule", {
      desktop: ruleDesktop,
      game,
    });
    ruleSetup.rules = (ruleSetup.rules ?? []).filter(
      (item) =>
        !(item.desktop === result.desktop && item.game === result.game)
    );
    const info = ruleGameInfo(game);
    const message = tf("Regla de {0} eliminada", info?.name ?? game);
    const lines = [message, tf("Guardado en {0}", result.path)];
    for (const warning of result.warnings ?? []) {
      lines.push(tf("Aviso: {0}", warning));
    }
    status.textContent = lines.join("\n");
    status.classList.remove("error");
    status.hidden = false;
    toast(message, "ok");
    renderRuleNote();
  } catch (error) {
    status.textContent =
      typeof error === "string" ? error : error?.message ?? String(error);
    status.classList.add("error");
    status.hidden = false;
    fail(error);
  } finally {
    if (button) button.disabled = false;
  }
}

$("#btn-delete-window-rule").addEventListener("click", () => {
  confirmDeleteWindowRule();
});

$("#window-rule-close").addEventListener("click", () => {
  $("#window-rule-dialog").close();
});

$("#window-rule-cancel").addEventListener("click", () => {
  $("#window-rule-dialog").close();
});

$("#window-rule-dialog").addEventListener("click", (event) => {
  if (event.target === $("#window-rule-dialog")) {
    $("#window-rule-dialog").close();
  }
});

/* ------------------------------------------------------------- monitores */

function monitorScreenCount(n) {
  if (state.lang === "ca") {
    return n === 1 ? "1 pantalla" : `${n} pantalles`;
  }
  if (state.lang === "en") {
    return n === 1 ? "1 screen" : `${n} screens`;
  }
  return n === 1 ? "1 pantalla" : `${n} pantallas`;
}

function monitorMissingCountText(n) {
  if (state.lang === "ca") {
    return n === 1 ? "1 no connectada" : `${n} no connectades`;
  }
  if (state.lang === "en") {
    return n === 1 ? "1 not connected" : `${n} not connected`;
  }
  return n === 1 ? "1 no conectada" : `${n} no conectadas`;
}

function monitorKeepDisconnected(n) {
  if (state.lang === "ca") {
    return `${n} pantalla${n === 1 ? "" : "s"} no connectada${n === 1 ? "" : "s"} es conservarà${n === 1 ? "" : "n"}.`;
  }
  if (state.lang === "en") {
    return `${n} unconnected screen${n === 1 ? "" : "s"} will be kept.`;
  }
  return `${n} pantalla${n === 1 ? "" : "s"} no conectada${n === 1 ? "" : "s"} se conservará${n === 1 ? "" : "n"}.`;
}

function monitorStateLabel(enabled) {
  return enabled ? t("Encendida") : t("Apagada");
}

function paintMonitorMap(container, screens, options = {}) {
  if (!container) return;
  const selected = options.selected ?? null;
  const interactive = options.interactive === true;
  const visible = (screens ?? []).filter(
    (screen) => screen.width > 0 && screen.height > 0
  );
  container.innerHTML = "";
  if (!visible.length) {
    container.classList.add("screen-map-empty");
    container.innerHTML = `<div><span class="monitor-empty-icon">▣</span><span>${esc(
      t("No hay pantallas conectadas que mostrar.")
    )}</span></div>`;
    return;
  }
  container.classList.remove("screen-map-empty");

  const width = container.clientWidth || 760;
  const height = container.clientHeight || 270;
  const padding = 22;
  const minX = Math.min(...visible.map((screen) => screen.x));
  const minY = Math.min(...visible.map((screen) => screen.y));
  const maxX = Math.max(...visible.map((screen) => screen.x + screen.width));
  const maxY = Math.max(...visible.map((screen) => screen.y + screen.height));
  const totalWidth = Math.max(1, maxX - minX);
  const totalHeight = Math.max(1, maxY - minY);
  const availableWidth = Math.max(1, width - padding * 2);
  const availableHeight = Math.max(1, height - padding * 2);
  const scale = Math.min(availableWidth / totalWidth, availableHeight / totalHeight);
  const canvasWidth = totalWidth * scale;
  const canvasHeight = totalHeight * scale;

  const canvas = document.createElement("div");
  canvas.className = "screen-map-canvas";
  canvas.style.width = `${canvasWidth}px`;
  canvas.style.height = `${canvasHeight}px`;
  canvas.style.left = `${(width - canvasWidth) / 2}px`;
  canvas.style.top = `${(height - canvasHeight) / 2}px`;

  const ordered = [...visible].sort(
    (a, b) =>
      (a.number ?? Number.MAX_SAFE_INTEGER) -
        (b.number ?? Number.MAX_SAFE_INTEGER) || a.x - b.x
  );

  for (const screen of ordered) {
    const tileWidth = screen.width * scale;
    const tileHeight = screen.height * scale;
    const isSelected = selected ? selected.has(screen.uuid) : false;
    const compact = tileWidth < 128 || tileHeight < 76;
    const tile = document.createElement("button");
    tile.type = "button";
    tile.className = [
      "screen-tile",
      screen.enabled ? "is-on" : "is-off",
      isSelected ? "is-selected" : "",
      interactive ? "is-interactive" : "",
      compact ? "is-compact" : "",
    ]
      .filter(Boolean)
      .join(" ");
    tile.style.left = `${(screen.x - minX) * scale}px`;
    tile.style.top = `${(screen.y - minY) * scale}px`;
    tile.style.width = `${tileWidth}px`;
    tile.style.height = `${tileHeight}px`;
    tile.tabIndex = interactive ? 0 : -1;
    tile.title = `${screen.name} · ${screen.width}×${screen.height}`;
    if (interactive) {
      tile.setAttribute("aria-pressed", String(isSelected));
      tile.addEventListener("click", () => options.onToggle?.(screen.uuid));
    }
    tile.innerHTML = `
      <span class="screen-tile-head">
        <span class="screen-number">${screen.number ?? "?"}${
          screen.primary ? '<i class="screen-primary-dot"></i>' : ""
        }</span>
        ${
          interactive
            ? `<span class="screen-checkbox ${isSelected ? "is-on" : ""}">${
                isSelected ? "✓" : ""
              }</span>`
            : ""
        }
      </span>
      <span class="screen-tile-body">
        <strong>${esc(screen.name)}</strong>
        <span>${screen.width} × ${screen.height}</span>
      </span>
      <span class="screen-tile-foot">
        <i class="screen-state-dot"></i>${esc(monitorStateLabel(screen.enabled))}
      </span>`;
    canvas.appendChild(tile);
  }
  container.appendChild(canvas);
}

function renderMonitors() {
  const data = state.monitor;
  if (!data) return;
  const screens = data.screens ?? [];
  const profiles = data.profiles ?? [];
  const hiddenProfiles = data.hidden_profiles ?? [];
  const enabledCount = screens.filter((screen) => screen.enabled).length;
  const active = profiles.find((profile) => profile.id === data.active_profile_id) ?? null;

  const backendTag = $("#monitor-options-backend");
  if (backendTag) backendTag.textContent = data.backend_label || "—";
  updateMonitorOptionText(data.backend);
  const shareToggle = $("#opt-share-last-profile");
  if (shareToggle) shareToggle.checked = data.share_last_profile !== false;

  const hiddenButton = $("#btn-monitor-hidden");
  if (hiddenProfiles.length === 0) monitorUi.hiddenOpen = false;
  if (hiddenButton) {
    hiddenButton.hidden = hiddenProfiles.length === 0;
    hiddenButton.textContent = monitorUi.hiddenOpen
      ? tf("Ocultar ocultos ({0})", hiddenProfiles.length)
      : tf("Mostrar ocultos ({0})", hiddenProfiles.length);
    hiddenButton.setAttribute("aria-expanded", String(monitorUi.hiddenOpen));
  }

  const errorNode = $("#monitor-error");
  if (errorNode) {
    if (data.backend_error) {
      errorNode.textContent = tf(
        "No se pudieron detectar las pantallas: {0}",
        data.backend_error
      );
      errorNode.hidden = false;
    } else {
      errorNode.hidden = true;
      errorNode.textContent = "";
    }
  }

  const summary = $("#monitor-summary");
  if (summary) {
    summary.textContent = tf(
      "{0} conectadas · {1} encendidas",
      screens.length,
      enabledCount
    );
  }
  const activeName = $("#monitor-active-name");
  if (activeName) activeName.textContent = active ? active.name : t("Ninguno");

  const toggle = $("#btn-monitor-toggle");
  if (toggle) {
    toggle.textContent = monitorUi.mapOpen ? t("Ocultar mapa") : t("Mostrar mapa");
  }
  const mapWrap = $("#monitor-map-wrap");
  if (mapWrap) mapWrap.hidden = !monitorUi.mapOpen;
  if (monitorUi.mapOpen) {
    paintMonitorMap($("#monitor-map"), screens, {
      selected: active ? new Set(active.screens) : null,
      interactive: false,
    });
  }

  const empty = $("#monitor-empty");
  const container = $("#monitor-profiles");
  if (!container) return;
  if (empty) empty.hidden = profiles.length > 0;

  const screenByUuid = new Map(screens.map((screen) => [screen.uuid, screen]));
  const busy = monitorUi.busy;
  const compareProfiles = (a, b) =>
    a.name.localeCompare(b.name, state.lang, {
      sensitivity: "base",
      numeric: true,
    });
  const renderCard = (profile, hidden) => {
    const isActive = !hidden && profile.id === data.active_profile_id;
    const missing = profile.screens.filter((uuid) => !screenByUuid.has(uuid)).length;
    const chips = profile.screens
      .map((uuid) => {
        const screen = screenByUuid.get(uuid);
        return screen
          ? `<span class="screen-chip"><b>${screen.number ?? "?"}</b>${esc(
              screen.name
            )}</span>`
          : `<span class="screen-chip is-missing" title="${esc(
              t("No conectada")
            )}"><i></i>${esc(t("No conectada"))}</span>`;
      })
      .join("");
    const backendChips = (profile.backends ?? [])
      .map(
        (code) =>
          `<span class="backend-chip ${
            code === data.backend ? "is-current" : ""
          }">${esc(monitorBackendLabel(code))}</span>`
      )
      .join("");
    const applying = busy === `apply:${profile.id}`;
    const applyDisabled = isActive || Boolean(busy);
    const cardBusy = Boolean(busy);
    return `
      <article class="monitor-profile-card ${isActive ? "is-active" : ""} ${
        hidden ? "is-hidden" : ""
      }">
        <div class="monitor-profile-top">
          <span class="monitor-profile-icon">▣</span>
          <div class="monitor-profile-heading">
            <h4>${esc(profile.name)}</h4>
            <p>${esc(monitorScreenCount(profile.screens.length))}${
              missing > 0
                ? ` · ${esc(monitorMissingCountText(missing))}`
                : ""
            }</p>
          </div>
          ${
            isActive
              ? `<span class="monitor-active-badge"><i></i>${esc(t("Activo"))}</span>`
              : ""
          }
          ${
            hidden
              ? `<span class="monitor-hidden-badge">${esc(t("Oculto"))}</span>`
              : ""
          }
        </div>
        <div class="monitor-chips">${chips}</div>
        <div class="monitor-backends" title="${esc(t("Disponible en"))}">${backendChips}</div>
        <div class="monitor-profile-actions">
          <button class="btn" data-monitor-action="apply" data-monitor-id="${esc(
            profile.id
          )}"${applyDisabled ? " disabled" : ""}${
            hidden
              ? ` title="${esc(
                  t(
                    "No está habilitado para este escritorio. Al aplicarlo aquí también se habilitará para este entorno."
                  )
                )}"`
              : ""
          }>
            ${applying ? "…" : isActive ? esc(t("Aplicado")) : esc(t("Aplicar"))}
          </button>
          <button class="btn ghost" data-monitor-action="edit" data-monitor-id="${esc(
            profile.id
          )}"${cardBusy ? " disabled" : ""}>${esc(t("Editar"))}</button>
          <button class="btn ghost danger" data-monitor-action="delete" data-monitor-id="${esc(
            profile.id
          )}"${cardBusy ? " disabled" : ""}>${esc(t("Borrar"))}</button>
        </div>
      </article>`;
  };

  const sections = [];
  if (profiles.length) {
    const cards = [...profiles].sort(compareProfiles).map((profile) => renderCard(profile, false)).join("");
    sections.push(`
      <section class="monitor-profiles-section">
        <div class="monitor-profiles-head">
          <h3>${esc(t("Tus perfiles"))}</h3>
          <span class="monitor-count">${profiles.length}</span>
        </div>
        <div class="monitor-profile-grid">${cards}</div>
      </section>`);
  }
  if (monitorUi.hiddenOpen && hiddenProfiles.length) {
    const hiddenCards = [...hiddenProfiles]
      .sort(compareProfiles)
      .map((profile) => renderCard(profile, true))
      .join("");
    sections.push(`
      <section class="monitor-profiles-section hidden-profiles-section">
        <div class="monitor-profiles-head">
          <h3>${esc(t("Perfiles ocultos"))}</h3>
          <span class="monitor-count">${hiddenProfiles.length}</span>
        </div>
        <p class="monitor-section-hint">${esc(
          t(
            "No están habilitados para este escritorio. Al aplicarlos aquí también se habilitarán para este entorno."
          )
        )}</p>
        <div class="monitor-profile-grid">${hiddenCards}</div>
      </section>`);
  }
  container.innerHTML = sections.join("");
}

async function refreshMonitors() {
  if (!invoke) return;
  try {
    state.monitor = await call("monitor_state");
    renderMonitors();
  } catch (error) {
    fail(error);
  }
}

function toggleMonitorSelection(uuid) {
  const dialog = monitorUi.dialog;
  if (!dialog || dialog.saving) return;
  if (dialog.selected.has(uuid)) dialog.selected.delete(uuid);
  else dialog.selected.add(uuid);
  dialog.error = null;
  renderMonitorDialog();
}

function toggleMonitorBackend(code) {
  const dialog = monitorUi.dialog;
  if (!dialog || dialog.saving) return;
  if (dialog.backends.has(code)) dialog.backends.delete(code);
  else dialog.backends.add(code);
  dialog.error = null;
  renderMonitorDialog();
}

function openMonitorDialog(mode, profile = null) {
  if (!state.monitor) return;
  if (!(state.monitor.screens ?? []).length && mode === "create") {
    toast(t("No hay pantallas conectadas que mostrar."), "error");
    return;
  }
  const selected = new Set(
    mode === "edit" && profile
      ? profile.screens
      : (state.monitor.screens ?? []).map((screen) => screen.uuid)
  );
  const currentBackend = state.monitor.backend;
  const backends = new Set(
    mode === "edit" && profile
      ? profile.backends ?? []
      : MONITOR_BACKENDS.includes(currentBackend)
        ? [currentBackend]
        : MONITOR_BACKENDS
  );
  monitorUi.dialog = {
    mode,
    profile,
    name: profile?.name ?? "",
    selected,
    backends,
    error: null,
    saving: false,
  };
  const dialog = $("#monitor-dialog");
  translateDom(dialog);
  if (!dialog.open) dialog.showModal();
  renderMonitorDialog();
  window.setTimeout(() => {
    const input = $("#monitor-dialog-name");
    if (!input) return;
    input.focus();
    input.select();
  }, 80);
}

function closeMonitorDialog() {
  const dialog = $("#monitor-dialog");
  monitorUi.dialog = null;
  if (dialog?.open) dialog.close();
}

function renderMonitorDialog() {
  const dialogState = monitorUi.dialog;
  if (!dialogState || !state.monitor) return;
  const data = state.monitor;
  const screens = data.screens ?? [];
  const isEdit = dialogState.mode === "edit";
  const connected = new Set(screens.map((screen) => screen.uuid));
  const missing =
    isEdit && dialogState.profile
      ? dialogState.profile.screens.filter((uuid) => !connected.has(uuid)).length
      : 0;
  const selectedVisible = screens.filter((screen) =>
    dialogState.selected.has(screen.uuid)
  ).length;

  $("#monitor-dialog-title").textContent = isEdit
    ? t("Editar perfil")
    : t("Nuevo perfil");
  $("#monitor-dialog-subtitle").textContent = `${t(
    "Elige las pantallas que quieres encender"
  )}. ${t("Pulsa una pantalla del mapa para incluirla o quitarla.")}`;

  const rows = screens
    .map((screen) => {
      const isSelected = dialogState.selected.has(screen.uuid);
      return `
        <button type="button" class="screen-list-row ${
          isSelected ? "is-selected" : ""
        }" data-monitor-toggle="${esc(screen.uuid)}" aria-pressed="${isSelected}">
          <span class="screen-list-number">${screen.number ?? "?"}</span>
          <span class="screen-list-info">
            <strong>${esc(screen.name)}</strong>
            <span>${screen.width} × ${screen.height} · ${esc(
              monitorStateLabel(screen.enabled)
            )}</span>
          </span>
          <span class="screen-checkbox ${isSelected ? "is-on" : ""}">${
            isSelected ? "✓" : ""
          }</span>
        </button>`;
    })
    .join("");

  const backendOptions = MONITOR_BACKENDS.map((code) => {
    const checked = dialogState.backends.has(code);
    return `
      <button type="button" class="backend-option ${checked ? "is-on" : ""}"
        data-monitor-backend="${code}" aria-pressed="${checked}">
        <span class="screen-checkbox ${checked ? "is-on" : ""}">${
          checked ? "✓" : ""
        }</span>
        <span>${esc(monitorBackendLabel(code))}</span>
      </button>`;
  }).join("");

  const body = $("#monitor-dialog-body");
  body.innerHTML = `
    <label class="monitor-field">
      <span>${esc(t("Nombre del perfil"))}</span>
      <input id="monitor-dialog-name" type="text" maxlength="64" required
        value="${esc(dialogState.name)}"
        placeholder="${esc(t("p. ej. Trabajo, Cine, Solo la tele…"))}" />
    </label>
    <div class="monitor-backend-block">
      <span class="monitor-backend-label">${esc(t("Entornos compatibles"))}</span>
      <div class="backend-grid" role="group" aria-label="${esc(
        t("Entornos compatibles")
      )}">${backendOptions}</div>
      <p class="monitor-field-hint">${esc(
        t("Marca en qué escritorios quieres que aparezca este perfil.")
      )}</p>
    </div>
    <div class="monitor-map-heading">
      <div>
        <h4>${esc(t("Elige las pantallas que quieres encender"))}</h4>
        <p>${esc(t("Pulsa una pantalla del mapa para incluirla o quitarla."))}</p>
      </div>
      <span class="monitor-selection-pill">
        <strong>${selectedVisible}</strong>/${screens.length} ${esc(t("seleccionadas"))}
      </span>
    </div>
    <div class="screen-map" id="monitor-dialog-map"></div>
    ${
      missing > 0
        ? `<p class="monitor-inline-note">${esc(monitorKeepDisconnected(missing))}</p>`
        : ""
    }
    <div class="monitor-selection-list">${rows}</div>
    ${
      dialogState.error
        ? `<div class="monitor-form-error">${esc(dialogState.error)}</div>`
        : ""
    }`;

  paintMonitorMap($("#monitor-dialog-map"), screens, {
    selected: dialogState.selected,
    interactive: true,
    onToggle: toggleMonitorSelection,
  });

  const input = $("#monitor-dialog-name");
  if (input) {
    input.addEventListener("input", () => {
      dialogState.name = input.value;
      dialogState.error = null;
      updateMonitorDialogSubmit();
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        saveMonitorDialog();
      }
    });
  }
  body.querySelectorAll("[data-monitor-toggle]").forEach((row) => {
    row.addEventListener("click", () => toggleMonitorSelection(row.dataset.monitorToggle));
  });
  body.querySelectorAll("[data-monitor-backend]").forEach((button) => {
    button.addEventListener("click", () =>
      toggleMonitorBackend(button.dataset.monitorBackend)
    );
  });

  const actions = $("#monitor-dialog-actions");
  const invalid =
    !dialogState.name.trim() ||
    dialogState.selected.size === 0 ||
    dialogState.backends.size === 0;
  actions.innerHTML = `
    <button class="btn ghost" id="monitor-dialog-cancel"${
      dialogState.saving ? " disabled" : ""
    }>${esc(t("Cancelar"))}</button>
    <button class="btn" id="monitor-dialog-save"${
      invalid || dialogState.saving ? " disabled" : ""
    }>${
      dialogState.saving
        ? "…"
        : esc(isEdit ? t("Guardar perfil") : t("Crear perfil"))
    }</button>`;
  $("#monitor-dialog-cancel")?.addEventListener("click", closeMonitorDialog);
  $("#monitor-dialog-save")?.addEventListener("click", saveMonitorDialog);
}

function updateMonitorDialogSubmit() {
  const dialogState = monitorUi.dialog;
  const button = $("#monitor-dialog-save");
  if (!dialogState || !button) return;
  const invalid =
    !dialogState.name.trim() ||
    dialogState.selected.size === 0 ||
    dialogState.backends.size === 0;
  button.disabled = invalid || dialogState.saving;
}

async function saveMonitorDialog() {
  const dialogState = monitorUi.dialog;
  if (!dialogState || dialogState.saving) return;
  const name = dialogState.name.trim();
  const screens = [...dialogState.selected];
  const backends = MONITOR_BACKENDS.filter((code) =>
    dialogState.backends.has(code)
  );
  if (!name || !screens.length || !backends.length) return;
  dialogState.saving = true;
  dialogState.error = null;
  renderMonitorDialog();
  const isEdit = dialogState.mode === "edit";
  try {
    const result = await call("monitor_save_profile", {
      profile: {
        id: dialogState.profile?.id ?? null,
        name,
        screens,
        backends,
      },
    });
    state.monitor = result;
    closeMonitorDialog();
    renderMonitors();
    toast(
      tf(isEdit ? "Perfil actualizado: {0}" : "Perfil creado: {0}", name),
      "ok"
    );
  } catch (error) {
    dialogState.saving = false;
    dialogState.error =
      typeof error === "string" ? error : error?.message ?? String(error);
    renderMonitorDialog();
  }
}

async function applyMonitorProfile(profile) {
  if (monitorUi.busy) return;
  monitorUi.busy = `apply:${profile.id}`;
  renderMonitors();
  try {
    const result = await call("monitor_apply_profile", { id: profile.id });
    state.monitor = result;
    toast(tf("Perfil aplicado: {0}", profile.name), "ok");
  } catch (error) {
    fail(error);
  } finally {
    monitorUi.busy = null;
    renderMonitors();
  }
}

function confirmMonitorDelete(profile) {
  openModal({
    title: t("¿Borrar el perfil?"),
    text: tf("«{0}» se eliminará de forma permanente.", profile.name),
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Sí, borrar"),
        onClick: () => {
          $("#modal").close();
          deleteMonitorProfile(profile);
        },
      },
    ],
  });
}

async function deleteMonitorProfile(profile) {
  if (monitorUi.busy) return;
  monitorUi.busy = "delete";
  renderMonitors();
  try {
    const result = await call("monitor_delete_profile", { id: profile.id });
    state.monitor = result;
    toast(tf("Perfil borrado: {0}", profile.name), "ok");
  } catch (error) {
    fail(error);
  } finally {
    monitorUi.busy = null;
    renderMonitors();
  }
}

function confirmMonitorRenumber() {
  openModal({
    title: t("¿Reasignar la numeración?"),
    text: t(
      "Los números se asignarán de nuevo por posición. Tus perfiles no cambian, porque se guardan por monitor."
    ),
    actions: [
      { label: t("Cancelar"), onClick: () => $("#modal").close() },
      {
        label: t("Reasignar"),
        onClick: () => {
          $("#modal").close();
          renumberMonitors();
        },
      },
    ],
  });
}

async function renumberMonitors() {
  try {
    state.monitor = await call("monitor_renumber");
    renderMonitors();
    toast(t("Numeración recalculada"), "ok");
  } catch (error) {
    fail(error);
  }
}

$("#btn-monitor-hidden")?.addEventListener("click", () => {
  monitorUi.hiddenOpen = !monitorUi.hiddenOpen;
  renderMonitors();
});
$("#opt-share-last-profile")?.addEventListener("change", async (event) => {
  const enabled = event.currentTarget.checked;
  try {
    const payload = await call("set_config", {
      key: "monitors.share_last_profile",
      value: enabled ? "true" : "false",
    });
    state.config = payload.config;
    await refreshMonitors();
    toast(
      t(
        enabled
          ? "Último perfil compartido entre entornos"
          : "Último perfil separado por entorno"
      ),
      "ok"
    );
  } catch (error) {
    event.currentTarget.checked = !enabled;
    fail(error);
  }
});
$("#btn-monitor-refresh")?.addEventListener("click", () => refreshMonitors());
$("#btn-monitor-new")?.addEventListener("click", () => openMonitorDialog("create"));
$("#btn-monitor-first")?.addEventListener("click", () => openMonitorDialog("create"));
$("#btn-monitor-toggle")?.addEventListener("click", () => {
  monitorUi.mapOpen = !monitorUi.mapOpen;
  try {
    localStorage.setItem("etol.monitors.mapOpen", monitorUi.mapOpen ? "1" : "0");
  } catch (_) {
    // sin almacenamiento local: solo afecta a esta sesion
  }
  renderMonitors();
});
$("#monitor-profiles")?.addEventListener("click", (event) => {
  const button = event.target.closest("[data-monitor-action]");
  if (!button || button.disabled) return;
  const allProfiles = [
    ...(state.monitor?.profiles ?? []),
    ...(state.monitor?.hidden_profiles ?? []),
  ];
  const profile = allProfiles.find(
    (item) => item.id === button.dataset.monitorId
  );
  if (!profile) return;
  if (button.dataset.monitorAction === "apply") applyMonitorProfile(profile);
  else if (button.dataset.monitorAction === "edit") {
    openMonitorDialog("edit", profile);
  } else if (button.dataset.monitorAction === "delete") {
    confirmMonitorDelete(profile);
  }
});

$("#monitor-dialog-close")?.addEventListener("click", closeMonitorDialog);
$("#monitor-dialog")?.addEventListener("click", (event) => {
  if (event.target === $("#monitor-dialog")) closeMonitorDialog();
});
$("#monitor-dialog")?.addEventListener("close", () => {
  if (!monitorUi.dialog?.saving) monitorUi.dialog = null;
});

$("#btn-monitor-renumber")?.addEventListener("click", confirmMonitorRenumber);
$("#btn-monitor-reconfigure")?.addEventListener("click", async (event) => {
  const button = event.currentTarget;
  busy(button, true);
  try {
    state.monitor = await call("monitor_reconfigure");
    renderMonitors();
    toast(t("Pantallas reconfiguradas"), "ok");
  } catch (error) {
    fail(error);
  } finally {
    busy(button, false);
  }
});
$("#btn-monitor-settings")?.addEventListener("click", async () => {
  try {
    await call("open_monitor_settings");
  } catch (error) {
    fail(error);
  }
});

let monitorResizeTimer;
window.addEventListener("resize", () => {
  clearTimeout(monitorResizeTimer);
  monitorResizeTimer = setTimeout(() => {
    if (state.monitor) renderMonitors();
    if (monitorUi.dialog) renderMonitorDialog();
  }, 120);
});

const listenTauri = window.__TAURI__?.event?.listen;
if (listenTauri) {
  listenTauri("monitors-changed", () => refreshMonitors());
  listenTauri("open-monitors", () => showTab("monitores"));
}

/* ------------------------------------------- estado de las fichas de apps */

const APP_DETAILS = [
  { id: "fanatec-config-details", key: "etol.apps.fanatec.open" },
  { id: "ffbhub-details", key: "etol.apps.ffbhub.open" },
  { id: "dcpedals-details", key: "etol.apps.dcpedals.open" },
];

/**
 * Recuerda si las fichas de Aplicaciones estaban desplegadas.
 *
 * Sin estado guardado (primer arranque o almacenamiento no disponible), las
 * fichas empiezan plegadas. El evento `toggle` guarda cada cambio.
 */
function restoreAppDetails() {
  for (const { id, key } of APP_DETAILS) {
    const details = document.getElementById(id);
    if (!details) continue;
    let saved = null;
    try {
      saved = localStorage.getItem(key);
    } catch (_) {
      // sin almacenamiento local: plegada
    }
    details.open = saved === "1";
    details.addEventListener("toggle", () => {
      try {
        localStorage.setItem(key, details.open ? "1" : "0");
      } catch (_) {
        // sin almacenamiento local: solo afecta a esta sesion
      }
    });
  }
}

restoreAppDetails();

/* -------------------------------------------------------------- arranque */

try {
  showTab(localStorage.getItem("etol.tab") || "juegos");
} catch (_) {
  showTab("juegos");
}

(async () => {
  if (!invoke) {
    $("#games").innerHTML = `<div class="card">Abre esta ventana desde la aplicación (Tauri) para ver el estado.</div>`;
    return;
  }

  try {
    const payload = await call("bootstrap");
    await applyBootstrap(payload);
    if (payload.first_run) toast("Primera ejecución: configuración creada", "ok");
  } catch (error) {
    const text = typeof error === "string" ? error : error?.message ?? String(error);
    showPayloadBanner({ ok: false, detail: text, fix: null });
    fail(error);
  }
  // No sondear con la ventana oculta o minimizada en la bandeja.
  setInterval(() => {
    if (!document.hidden) refreshStatus();
  }, 4000);
  setInterval(() => {
    if (!document.hidden) refreshDoctor();
  }, 15000);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) return;
    refreshStatus(true);
    refreshDoctor();
  });
})();
