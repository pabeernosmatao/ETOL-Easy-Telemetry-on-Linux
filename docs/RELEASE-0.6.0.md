# ETOL 0.6.0

Hyprland support, a window-rule wizard (beta) and stable Atomic/Bazzite support.

## Hyprland support

- ETOL detects the desktop and session type on startup and in
  **Options → Detected environment** (`KDE`, `Hyprland`, `GNOME`, `niri`,
  `Sway`...). The detected desktop is stored in `[system]` and selects the
  window-rule backend automatically: KWin on KDE Plasma or Hyprland rules on
  Hyprland.
- On **Hyprland** (0.55 or newer with Lua configuration) ETOL writes
  `~/.config/hypr/etol.lua` and loads it from `hyprland.lua` with
  `require("etol")`:
  - ETOL, SimHub and CrewChief open as normal floating windows. They stay in
    their workspace/monitor and can be brought to the front or moved between
    screens normally.
  - When the simulator receives focus it is raised above those floating
    windows; SimHub dashboards (`... (WPF Renderer)`) stay pinned above the
    game.
  - The window of LMU is placed across three contiguous monitors when they
    exist, or on the active monitor on a single screen.
  - Clicking the ETOL tray icon raises the floating apps again.
- Existing KDE/KWin overlay support is unchanged. `overlays.hyprland` controls
  the Hyprland rules independently from `overlays.kwin`.

## Simulator window rules (beta)

- New **Window rules** button next to **Display settings**, with a wizard to
  create a per-game window rule:
  - **Simulator**: LMU, AMS2, AC EVO, Assetto Corsa, ACC, rFactor 2, RaceRoom,
    DiRT Rally 2.0, ETS2 or BeamNG.drive.
  - **Desktop**: KDE Plasma or Hyprland.
  - **Monitors**: checkboxes for every detected monitor; with a fourth monitor
    it is left out of the rule unless its box is ticked. The region (X, Y,
    width, height) updates automatically and can be edited by hand.
  - **Options**: borderless, prevent fullscreen, hide the DMS bar/dock while
    playing (Hyprland) and install a KWin reinforcement script for games that
    request fullscreen again after opening.
- On **Hyprland** rules are saved to `~/.config/hypr/etol-games.lua` and loaded
  with `require("etol-games")` from `hyprland.lua`. This works on any Hyprland
  Lua configuration and does not modify `~/.config/hypr/dms/user.lua`.
- On **KDE Plasma** rules are written to `~/.config/kwinrulesrc`; the optional
  script is installed in
  `~/.local/share/kwin/scripts/etol-window-<game>/` and enabled in `kwinrc`.
- Rules created by the wizard are saved in `[window_rules]` of `config.toml`
  and can be updated from the same dialog.
- This beta applies only to the per-game simulator window-rule wizard; the
  SimHub dashboard overlay rules remain stable. The dialog and generated files
  may change in future versions.

## Atomic systems (Bazzite)

- **Atomic/Bazzite support is no longer beta.** ETOL detects `rpm-ostree`, uses
  `rpm-ostree install --apply-live` for missing packages, accepts Bottles as a
  system Flatpak, normalizes `/var/home` paths and adapts USB/DC Pedals fixes to
  Atomic layouts.
- **Options → Detected environment** now also shows the detected desktop and
  session, and the boxes fit on a single row.

## Other changes

- New screenshots for the Games, Applications, Devices and Options tabs.
- The window-rule UI is independent from Display settings and available from
  the Games tab header.
- Fixed the Hyprland floating-window behaviour: ETOL/SimHub/CrewChief are no
  longer moved to a hidden special workspace, so they can be focused and moved
  between monitors.
- Default LMU placement adapts to triple-monitor or single-monitor setups.

## Upgrading from 0.5.3

- Games, bridges, FFB-HUB, SimHub, CrewChief, HF8, Fanatec profiles, udev rules
  and autostart are preserved.
- Existing KWin rules and manual `~/.config/hypr/dms/user.lua` rules are not
  modified. The first time Hyprland rules are enabled, ETOL adds its
  `require("etol")` block to `hyprland.lua`.
- Per-game simulator window rules are new in 0.6.0 and remain in **beta**.
  Dashboard overlay rules are stable.

## Requirements

### Always required

- Linux x86_64, glibc **2.39+** (portable) or **2.44+** (full).
- `python3` and `curl`.
- Portable: `libwebkit2gtk-4.1` + `libgtk-3`.
- Steam with the games; Bottles with SimHub (ETOL can prepare both).

### Only if you use that hardware or feature

- **KDE Plasma** for dashboards over the game on KDE, or **Hyprland 0.55+ with
  Lua configuration** (`~/.config/hypr/hyprland.lua`) on Hyprland. Both also
  support the new window-rule wizard (beta).
- **Fanatec CSL DD**: `hid-fanatecff` (packaged as **fanatec-dkms**) loaded and
  `pkexec` for the write rule.
- **DC Pedals**: an archive extractor (`bsdtar`/`7z`/`unrar`) for the official
  RAR and `pkexec` for the udev rule. ETOL installs the extractor if missing.
- **HF8**: no extra packages; `pkexec` only for the optional USB access rule.
- **Port 8888 / wifi dashboards**: `ufw` or `firewalld` only for the **Open port
  8888** button.
- **GameMode wrappers**: `gamemode` for `gamemoderun`, `cachyos-settings` for
  `game-performance` on CachyOS, or your distribution's `gamerun` command.
  None of them is required to use ETOL.

## Assets

| Asset | Size | SHA-256 |
|---|---|---|
| `ETOL-0.6.0-linux-x86_64-portable.AppImage` | 7.5 MB | 0c21c7a97bfe2013ce7a6d7c05ebcf572345fbab5be397332876285021f0cbf3 |
| `ETOL-0.6.0-linux-x86_64-full.AppImage` | 113 MB | dc36542d4a9ce16c45aa94488aea93523f31be29559e2c1f490abc99d87e48c9 |

## Install

```sh
chmod +x ETOL-0.6.0-linux-x86_64-portable.AppImage
./ETOL-0.6.0-linux-x86_64-portable.AppImage
```
