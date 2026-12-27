# ETOL · User guide

**English** · [Español](GUIA.md) · Version 0.7.0

Everything ETOL does, how to set up SimHub and CrewChief from scratch and how
to get the most out of each simulator.

---

## Contents

1. [Getting started](#1-getting-started)
2. [The window](#2-the-window)
3. [The Games tab](#3-the-games-tab)
4. [Playing](#4-playing)
5. [Bottles, SimHub and CrewChief from scratch](#5-bottles-simhub-and-crewchief-from-scratch)
6. [Supported simulators](#6-supported-simulators)
7. [Desktop: what works on each one](#7-desktop-what-works-on-each-one)
8. [Fanatec CSL DD](#8-fanatec-csl-dd-optional)
9. [HF8 pad](#9-hf8-pad-optional)
10. [The tray](#10-the-tray)
11. [Logs and diagnostics](#11-logs-and-diagnostics)
12. [Common problems](#12-common-problems)
13. [Where everything lives](#13-where-everything-lives)

---

## 1. Getting started

ETOL is a single application: it detects your Steam simulators, prepares SimHub
(and CrewChief if you want it) inside a Bottles bottle and launches everything
with one click. It never modifies your games.

### What you need

- Linux x86_64 with **glibc 2.39 or newer**.
- `python3` (the telemetry bridges) and `curl` (downloads).
- **Steam** with the games installed.
- **Bottles** with a bottle that has SimHub. If you do not have one, ETOL
  creates and prepares it for you.
- **Optional**: the HF8 pad, the DC2/DC3 pedals, the Fanatec CSL DD wheelbase and
  KDE Plasma or Hyprland for the dashboards. None of this is needed to open
  ETOL.

### Only if you use optional hardware or features

- **Fanatec CSL DD**: the `hid-fanatecff` driver (packaged as `fanatec-dkms`)
  must be loaded, and `pkexec` is used for the write rule. Without the driver
  ETOL works the same and the Fanatec card is not available.
- **DC Pedals**: an archive extractor (`bsdtar`/`7z`/`unrar`) for the official
  RAR and `pkexec` for the udev rule. ETOL installs the extractor if missing.
- **HF8**: no extra packages; `pkexec` only for the USB access rule.
- **Port 8888**: `ufw` or `firewalld` only for the Open port button.

### Atomic systems (Bazzite)

ETOL detects whether the system is Atomic (`/run/ostree-booted`, `rpm-ostree`)
and adapts: it uses `rpm-ostree install --apply-live` for missing packages,
accepts Bottles as a system Flatpak, normalizes `/home` → `/var/home` and
applies udev/Flatpak permissions to the right scope. **Options → Detected
environment** shows the result (system, desktop and session) and lets you
re-detect it after an `rpm-ostree upgrade`.

### Opening the AppImage

```bash
chmod +x ETOL-0.7.0-linux-x86_64-portable.AppImage
./ETOL-0.7.0-linux-x86_64-portable.AppImage
```

The **portable** build uses the system WebKit and needs `libwebkit2gtk-4.1` and
`libgtk-3`. The **full** build bundles everything and needs glibc 2.44 or newer.

### The first launch

On first start ETOL checks what is missing and shows a banner at the top:

- **Bottles Flatpak is missing**: click the banner and accept. ETOL installs
  Bottles for your user (or uses the system copy on Atomic) and gives it the
  minimum permissions (home, host-etc, Steam libraries and HF8).
- **The SimHub bottle is missing**: ETOL downloads GE-Proton, creates the
  `simhub` bottle, installs the dependencies and opens the CrewChief and SimHub
  installers.

During installation a window opens with a **progress bar** and the current
step. The Windows installers are interactive: click “Next” and uncheck what
step 5 says.

---

## 2. The window

| Tab | What it is for |
|---|---|
| **Games** | One card per installed simulator: state, port, prefix, launch/app buttons and the configuration gear. |
| **Applications** | SimHub and CrewChief, FFB-HUB, DC Pedals and the Fanatec CSL DD card with one collapsible section per installed game, the selected bottle and the paths. |
| **Screens** | Detected displays with their real layout, monitor profiles to turn groups of screens on and off, and the active profile. |
| **Devices** | USB access, DC Pedals, Fanatec CSL DD (switch and udev rule) and the HF8 pad, with their state, COM port and the link inside the bottle. |
| **Diagnostics** | Checks with the exact fix next to them, including port 8888 and the button to open it to the local network only. |
| **Options** | Start with the system, language, automatic watchdog, per-game apps, dashboards, logs, USB and displays. |

The default language is **Automatic**: it uses Spanish or Catalan if the system
is in those languages and English for everything else.

---

## 3. The Games tab

Each installed simulator has its own card:

- **Port**: free, busy, or in use by the running bridge.
- **Prefix**: the game's Proton prefix, or the plugin on native Linux games.
- **Launch**: the lock ETOL uses to know the bridge is running.

### The gear

It configures that game: copies plugins, adjusts SimHub, CrewChief and the
bridges. It turns **red** when the game has never been configured or when ETOL
sees something wrong. Click it once per game.

### The buttons

- **Launch**: starts the bridge and the game's apps. If it is already running,
  it becomes **Stop**.
- **CrewChief** / **SimHub**: open or close only that application.
- **FFB-HUB** (in Applications): install or update it from its card and launch
  it manually. In automatic mode it only starts if the Applications switch and
  the game checkbox in Options are both enabled.
- **DC Pedals** (Applications + Devices): the Applications card installs the
  official DC Simracing utility in the bottle; the Devices card detects the
  `0444:20DC` HID and prepares the udev rule so Wine can open it.
- **Fanatec CSL DD** (Applications + Devices): the Applications card groups the
  settings per installed game; the Devices card enables the wheel and prepares
  the write rule. It does not touch firmware.

On games that only use SimHub (ETS2 and BeamNG.drive) the two buttons take
**half the width each**.

---

## 4. Playing

### Automatic watchdog (recommended)

With the watchdog on (Options → Automatic watchdog) you only have to open the
simulator. ETOL detects it, starts its bridge and opens the selected apps. When
you close the game it stops everything. If you switch games, it switches too.

### Manual launch

Disable the watchdog and use the card buttons or the tray menu.

ETOL must stay open to watch. You can leave it in the tray: closing the window
keeps it in the background.

When you exit ETOL it stops the bridges, closes the apps it opened and disables
the window rules used by the dashboards.

### Monitor profiles

The **Screens** tab (called **Monitores** in Spanish and **Pantalles** in
Catalan) shows your monitors with their real layout and lets you create profiles
to turn on only the ones you want at any time. Profiles are stored by the stable
monitor identifier (UUID/EDID), so they keep working if you move a cable to
another port.

Apply a profile from its card or from **tray → Screens**. Selected screens are
re-packed without gaps while keeping their rows, and the tray lists only the
profiles for the active desktop, ordered by usage. Each profile states which
desktops it is available on (KDE Plasma, Hyprland, GNOME or niri). Profiles not
enabled for the current desktop appear under **Show hidden**, marked as
**Hidden**; applying one there enables it for that environment (adding a suffix
if the name collides), and screen IDs are translated across desktops using the
monitor EDID.

**Options → Screens** contains **Keep the last profile across environments**,
**Renumber**, **Reconfigure screens** and **Desktop display settings**, adapted
to the current environment. With the shared last profile option enabled (the
default), login restores the last applied profile even if it was chosen on
another desktop; turn it off so each environment remembers its own.

It works on **KDE Plasma** (`kscreen-doctor`), **Hyprland** (`hyprctl`),
**GNOME** (Mutter) and **niri** (`niri msg`). If ETOL starts with the session
after you applied a profile, it is applied again at login; on Hyprland and niri
it is also re-applied after their configuration is reloaded.

### Steam parameters

The **Steam parameters** button generates the Steam launch line. Besides
Gamescope, resolution, refresh rate and extras, you can choose a **GameMode**
wrapper:

- **None**: no wrapper is added.
- **gamemoderun**: Feral GameMode; Fedora, Nobara, Arch/CachyOS, Debian/Ubuntu
  and openSUSE (the `gamemode` package). This is the standard.
- **game-performance**: CachyOS; ships with `cachyos-settings` and switches the
  power profile to performance while you play.
- **gamerun**: only if your distribution provides that command (some
  Nobara/SteamOS setups); check with `command -v gamerun`.

The wrapper goes in front of the game, including with Gamescope
(`gamescope … -- gamemoderun %command%`).

**Wayland + lsfg-vk**: if you enable Wayland and use lsfg-vk, use Gamescope.
Without Gamescope, that combination does not work well.

### Window rules for simulators (beta)

> **Beta:** the simulator window-rule wizard is a work in progress and may
> change in future versions. Dashboard rules are stable on KDE Plasma and
> Hyprland. On **niri**, dashboards and overlays over the game are
> **beta/experimental**: overlays may not appear and SimHub may have shutdown
> issues.

The **Window rules** button next to Steam parameters opens a wizard to choose
the **simulator**, the desktop (**Hyprland**, **KDE Plasma** or **niri**), the
monitors that form the play area and the geometry (X, Y, width and height); you
can also edit the region by hand. If there is a fourth monitor, it only joins
the rule when you tick its box. On niri the region (geometry) is not chosen: a
window cannot span several monitors; tick the game monitor.

The options let you open the window borderless, prevent the game from switching
to fullscreen, hide the DMS bar and dock while playing (Hyprland) and install a
KWin reinforcement script for games that request fullscreen again on startup.

On **Hyprland** the rule is saved to `~/.config/hypr/etol-games.lua` and loaded
with `require("etol-games")` from `hyprland.lua`. It works with any Hyprland Lua
configuration and **does not modify** `~/.config/hypr/dms/user.lua`. On **KDE
Plasma** it is written to `~/.config/kwinrulesrc`; if the script is enabled, it
is installed under `~/.local/share/kwin/scripts/`.
On **niri** the rule is saved to `~/.config/niri/etol-games.kdl` and loaded with
`include` from `config.kdl`: it removes the simulator's border/focus ring and
rounded corners, opens it maximized on the selected monitor (if one is ticked) and
prevents it from opening or staying fullscreen. Tick the game monitor in the
rule: if the active monitor profile leaves another enabled monitor free,
ETOL writes `open-on-output` rules so niri opens SimHub and CrewChief directly on
the first free one, without moving windows or changing focus. Dashboard and
overlay support over the game on niri is **beta/experimental**: overlays may
not appear and SimHub may have shutdown issues. If none is free they stay where
they were. Also, if the simulator
is configured in windowed mode, ETOL returns it to windowed when it requests
fullscreen after opening. The top bar is a
layer-shell surface of the shell and cannot be hidden by a niri window rule:
configure its auto-hide in your shell (for example, in DMS).

On **KDE Plasma** and **Hyprland** the monitor selected in the simulator rule is
also used (and on Hyprland, additionally, the real monitor of its window) to
open SimHub and CrewChief on the first free monitor of the active profile. On
KDE the KWin placement rules are only active while a simulator is running; they
are applied when the windows open (they remain movable afterwards) and saved
rules are resynchronised at ETOL startup, including fullscreen suppression on
Wayland for games such as RaceRoom.

---

## 5. Bottles, SimHub and CrewChief from scratch

1. **Installs Bottles** as a user Flatpak if it is missing. It does not use
   `sudo`.
2. **Creates the `simhub` bottle** with a 64-bit Windows 11 prefix and
   GE-Proton. If it already exists, it is reused.
3. **Prepares the prefix** with `dotnet48`, `vcrun2022`, `d3dcompiler_43`,
   `d3dx9` and `corefonts` through winetricks. It can take several minutes.
4. **Downloads and opens the installers**: CrewChief (MSI) and SimHub (ZIP).

> **In the installers:** in CrewChief, when it finishes **do not check** “Run
> CrewChiefV4”. In SimHub, uncheck *Install .NET Runtime*, *Install USB Display
> Drivers* and *Install Visual C++ Redistributables*, and do not run it at the
> end.

> **CrewChief** comes from the official mirror and may be an older version: open
> it once afterwards and accept the update before using it with the games.

---

## 6. Supported simulators

| Game | Telemetry | Apps | Notes |
|---|---|---|---|
| Le Mans Ultimate | shared memory | SimHub + CrewChief (+ FFB-HUB) | |
| Automobilista 2 | shared memory | SimHub + CrewChief | |
| Assetto Corsa EVO | shared memory | SimHub + CrewChief | |
| Assetto Corsa | shared memory | SimHub + CrewChief | |
| Assetto Corsa Competizione | shared memory | SimHub + CrewChief | |
| rFactor 2 | shared memory | SimHub + CrewChief | bundles the SMMP plugin |
| RaceRoom Racing Experience | shared memory (`$R3E`) | SimHub + CrewChief (+ FFB-HUB) | raw mirror over UDP 8777 |
| DiRT Rally 2.0 | UDP (relay 20777) | SimHub + CrewChief | `extradata=3` |
| Euro Truck Simulator 2 | native Linux, `/dev/shm` | SimHub | installs the SCS plugin |
| BeamNG.drive | native Linux, OutGauge UDP | SimHub | |

The bridges are read-only: they read the game telemetry and publish it for
SimHub. They never write into the game.

---

## 7. Desktop: what works on each one

| Feature | KDE Plasma | Hyprland | GNOME | niri / other Wayland |
|---|---|---|---|---|
| App, detection and telemetry | Yes | Yes | Yes | Yes |
| Monitor profiles | **Yes**, `kscreen-doctor` | **Yes**, `hyprctl` | **Yes**, Mutter | **Yes**, `niri msg` |
| Dashboards over the game | **Yes**, KWin rule | **Yes**, Hyprland rules | No | **Beta/experimental** (no overlay) |
| Is gamescope needed? | **No: works with or without gamescope** | **No** | Not applicable | Not applicable |
| Tray icon | Native | Bar with a tray module | AppIndicator extension | Bar with a tray module |
| Close to tray | Yes | With the bar | With the extension | With the bar |

On KDE Plasma the dashboards over the game are a **KWin rule** that places the
SimHub window above the simulator; it works **with or without gamescope**. On
Hyprland (0.55 or newer, Lua configuration `~/.config/hypr/hyprland.lua`) ETOL
manages `~/.config/hypr/etol.lua`: ETOL, SimHub and CrewChief open as normal
floating windows; clicking the simulator leaves them behind it, but they can
still be brought to the front or moved between screens normally (taskbar,
Alt+Tab or the ETOL tray); SimHub dashboards stay pinned above the game. The LMU window adapts to three
contiguous monitors or to the active monitor on a single screen. ETOL detects
the desktop and picks the
KWin or Hyprland rules automatically. Per-game simulator window rules are in
beta (dashboard rules are stable on KDE/KWin and Hyprland). On **niri** dashboard
and overlay support over the game is **beta/experimental**: overlays may not
appear and SimHub may have shutdown issues; the other niri rules only apply
styling and cannot span several monitors. GNOME does not implement those rules,
so there ETOL provides telemetry and apps but no overlay.

ETOL also installs a **group icon** for SimHub and CrewChief (CrewChief on
top, SimHub below) and its `.desktop` entry for the `steam_proton` window
class, so the panel shows a single icon with both halves instead of the
CrewChief icon. It is created on startup; nothing has to be run by hand.

---

## 8. Fanatec CSL DD (optional)

ETOL can read and adjust the tuning menu of Fanatec wheelbases supported by the
`hid-fanatecff` driver (packaged as `fanatec-dkms`). It does not use Wine or the
official app, and **does not update firmware**.

### Enabling it

In **Devices → Fanatec CSL DD** turn the switch on. ETOL explains what it will
prepare and asks for confirmation: it creates
`/etc/udev/rules.d/70-etol-fanatec.rules` with `pkexec` to give you write access
to the driver settings. Without it the card is read-only. If the driver is not
loaded the card says so; install `hid-fanatecff`/`fanatec-dkms` before using it.

On **Bazzite/Fedora**, if LMU closes while using the wheel, open
**Devices → Fanatec** and press **Create hidraw rule**. ETOL creates
`70-etol-fanatec-hidraw.rules` with `uaccess`; if a valid rule already exists
(for example `70-fanatec-hidraw.rules`), it detects it and does not duplicate it.

### Active SET (live)

The **Active SET (live)** card in **Applications → Fanatec CSL DD** shows the real
values of the wheel's active SET. It refreshes when you change a setting on the
wheel itself and its sliders write the change immediately to the wheel; it
remembers whether you left it open or closed. You can also move the sliders
with the **mouse wheel** in steps of 5 (or 10 for `SEN`, `brF` and `FEI`, which
the driver rounds to multiples of 10). Wheel writes are spaced and verified so
a full profile application does not lose settings.

### Per-game profiles

In **Applications → Fanatec CSL DD** every installed game has its own collapsible
section with the saved profile settings: `SEN`, `FF`, `FEI`, `FOR`, `SPR`, `DPR`,
`NDP`, `NFR`, `NIN`, `INT`, `FFS`, `FUL`, `SHO`, `BLI`, `brF`, `ACP`, `DRI` and
`advanced_mode`. Changes are saved per game in `[fanatec.profiles.<game>]` and
also applied live to the wheel.

- **Save profile**: opens a dialog to choose where to save a readable `.ini`
  with the current wheel values. It also updates the game's internal profile.
- **Load profile**: opens a dialog to choose a saved `.ini`, imports it into the
  game's profile and applies it to the wheel when writable. If it is read-only,
  the profile is stored and will be applied when the game starts.
- Both buttons are in each profile header, without expanding the sliders.
- Without a profile the sliders show the current values and the **No profile**
  tag; the first change creates a complete profile.
- **Load into wheel** applies the saved profile to the active SET; **Copy from
  wheel** copies the current values into the game's profile.
- When ETOL launches the game (or the watchdog starts the bridge), ETOL applies
  the profile before the game script, spacing and verifying each write. It
  applies to the **active SET**; ETOL does not change SET or touch firmware.

`SLOT` and `RESET` are not exposed by ETOL.

---

## 9. HF8 pad (optional)

The HF8 (ForceFeel) is a USB haptic pad. ETOL detects it, links its COM port
inside the Bottles bottle and writes the keys SimHub needs. Without it ETOL
works the same and the diagnostics only show a warning.

In **Devices** you can enable it, see the port and reconfigure it.

On Atomic/Fedora systems, ETOL's serial rule is `70-etol-serial.rules`
(previously `99-`): `uaccess` must run before `73-seat-late.rules`. The
**Set up USB access** button creates the 70 rule and removes the old 99 rule.

---

## 10. The tray

ETOL uses **StatusNotifierItem** (the Linux tray standard), so the icon is
drawn by your desktop: Plasma natively, the niri bar if it has a tray module, or
GNOME with the AppIndicator extension.

The menu has: Show window, one submenu per simulator (Launch / Stop everything),
**Screens** (only profiles for the active desktop, ordered by usage and with a
checkmark on the active one), Applications (open/close CrewChief and SimHub)
and Quit.

In **Options → Start with the system** ETOL creates an XDG entry in
`~/.config/autostart/etol.desktop`. At login it opens in the tray, without a
window, so the automatic watchdog is ready. The switch reflects whether that
entry exists: if you delete it by hand, it shows as disabled.

If there is no tray host, ETOL opens anyway and logs it; in that case closing
the window quits the application.

---

## 11. Logs and diagnostics

In **Diagnostics** you have the checks with the fix next to them. In **Options**
you can enable log capture and choose the retention.

The logs live in `~/.config/etol/logs/`:

- `etol-YYYY-MM-DD.log`: app events.
- `setup-*.log` and `config-*.log`: full output of installations and
  configurations.
- `run-YYYY-MM-DD/`: copy of the bridge and SimHub/CrewChief logs.

### Port 8888 and wifi dashboards

In **Diagnostics** you can check SimHub's port 8888. If the firewall blocks it,
the result shows the exact command restricted to your local network and an
**Open port 8888** button:

- It detects whether you use `ufw` or `firewalld` and your local network (for
  example `192.168.1.0/24`).
- It shows the command and applies it with `pkexec`.
- It only opens the port to the LAN; never to the Internet.
- If no firewall is active it tells you the port is already open.

After applying it, press **Check 8888** again to confirm.

If something fails, send the whole logs folder. `recoger-logs.sh` packs it into
a `.tar.gz`.

---

## 12. Common problems

**No simulator appears.** Check that Steam has them installed and click
**Detect again**. ETOL reads all Steam libraries, including those on other
disks.

**The gear stays red.** That game has not been configured or ETOL sees
something wrong. Click the gear and read the diagnostics.

**SimHub does not start.** Check **Applications** and the diagnostics; if the
bottle does not have SimHub, run the prefix preparation again.

**There is no tray icon.** Your desktop has no StatusNotifier host. On GNOME
install the AppIndicator extension; on niri add a tray module to the bar.

**ETOL does not start with the system.** Enable **Options → Start with the
system**. If you moved or renamed the AppImage, turn it off and on again so the
entry points to the new path. The file is
`~/.config/autostart/etol.desktop`.

**The AppImage does not start.** The portable build needs
`libwebkit2gtk-4.1` and `libgtk-3`. With glibc 2.44 or newer try the **full**
build. Without FUSE2: `./ETOL-*.AppImage --appimage-extract-and-run`.

**The dashboards do not appear above the game.** They need KDE Plasma (KWin
rule) or Hyprland 0.55+ with Lua configuration (`~/.config/hypr/hyprland.lua`).
On Plasma gamescope is not needed. On Hyprland check that
`~/.config/hypr/hyprland.lua` loads `require("etol")` and that **Dashboards over
the game** is enabled.

On **Bazzite/Fedora**, ETOL finds `qdbus-qt6` and the rule accepts both
`steam_proton` and `simhubwpf.exe`. If you created the
`~/.local/bin/kwriteconfig6` interceptor or the `~/.local/bin/qdbus6` link,
remove them, enable **Dashboards over the game** again and open the game.

**Fanatec is read-only and I cannot edit it.** Enable it in Devices and
authorise the udev rule with `pkexec`. If the `hid-fanatecff`/`fanatec-dkms`
driver is not loaded, the card cannot read the tuning menu.

**The Fanatec profile is not loaded when the game starts.** Check that the game
has a saved profile, that the Fanatec switch is on and that you launch the game
from ETOL (or with the watchdog). The profile applies to the wheel's active SET.

**My phone cannot reach port 8888.** Press **Open port 8888** in Diagnostics;
the rule is restricted to your local network. If no firewall is active the
message says so. Then check the port again.

**I want to start over.** Close ETOL and delete `~/.config/etol`. Bottles
bottles and games are not touched.

---

## 13. Where everything lives

| What | Where |
|---|---|
| Configuration | `~/.config/etol/config.toml` |
| Scripts and bridges | `~/.config/etol/payload/` |
| Logs | `~/.config/etol/logs/` |
| Generated environment | `~/.config/etol/generated/entorno.sh` |
| Bottles, runners and prefixes | `~/.var/app/com.usebottles.bottles/` |
| Installer downloads | `~/Descargas/ETOL/` |
| Fanatec profiles | `~/.config/etol/config.toml` (`[fanatec.profiles.<game>]`) |
| Monitor profiles | `~/.config/etol/config.toml` (`[monitors]`) and `~/.config/etol/state/monitors-map.json` |
| Hardware udev rules | `/etc/udev/rules.d/70-etol-dcpedals.rules` and `/etc/udev/rules.d/70-etol-fanatec.rules` |
| Autostart | `~/.config/autostart/etol.desktop` |

ETOL does not store anything inside the Steam folder or the games, except the
plugins the user asks to install (SCS in ETS2 and SMMP in rFactor 2 and Le Mans
Ultimate) and the configuration files each game expects.
