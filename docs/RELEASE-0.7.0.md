# ETOL 0.7.0

Monitor profiles and a new **Screens** tab for KDE Plasma, Hyprland, GNOME and
niri, including all the improvements from OnOffScreens 5.1.0 adapted to ETOL.

## Screens tab

- New **Screens** tab between Applications and Devices (**Monitores** in
  Spanish, **Pantalles** in Catalan).
- Shows every detected screen with its real layout and state (on/off), collapse
  control for the map and the active profile.
- Unlimited monitor profiles: create, edit, delete and apply profiles that turn
  the selected screens on and turn the rest off. Screens are re-packed without
  gaps while keeping their rows.
- Profiles are stored by the monitor's stable identifier (UUID/EDID), so they
  keep working when a cable is moved to another port. Hyprland uses the same
  EDID MD5 hash as libkscreen. Screen IDs are translated between desktops using
  the EDID and the screen map.
- Each profile can be enabled for several desktops (**KDE Plasma**,
  **Hyprland**, **GNOME** and **niri**). Profiles not enabled for the current
  desktop are listed under **Show hidden** with a **Hidden** badge; applying one
  there enables it for that desktop automatically (adding a desktop suffix and
  counter if the name collides).
- On first use ETOL creates its own default profiles (**All** and one per
  screen). Existing OnOffScreens data in `~/.config/onoffscreens` is neither
  imported nor modified.
- Works on **KDE Plasma** (`kscreen-doctor`), **Hyprland** (`hyprctl`,
  including Lua 0.55+ and legacy configs), **GNOME**
  (`org.gnome.Mutter.DisplayConfig`) and **niri** (`niri msg`). Hyprland and
  niri keep each
  monitor's mode/scale/transform/VRR/HDR settings when re-enabling it.
- Applying a profile that is already active does not reconfigure the
  compositor again (avoids unnecessary mode/HDR renegotiation). Profile cards
  are sorted naturally by name.
- Old profiles using the single `backend` field are migrated to `backends`
  (`plasma`→`kde`, `hypr`→`hyprland`, `mutter`/`gnome-shell`→`gnome`, inferred
  from the profile name/screen IDs when missing).

## Tray and startup

- New **Screens** submenu in the tray icon with the profiles enabled for the
  active desktop, ordered by usage and with a checkmark on the active one.
  Applying a profile from the tray sends a notification and updates the open
  window.
- When ETOL starts with the session (`--autostart`), the last applied monitor
  profile is restored at login on KDE Plasma, Hyprland, GNOME and niri. On
  Hyprland and niri it is also re-applied after their configuration is reloaded.
  This follows ETOL's existing autostart option (no extra toggle).
- **Keep the last profile across environments** (enabled by default) shares the
  last applied profile between desktops; turning it off keeps a separate last
  profile per environment.

## Options → Screens

- **Keep the last profile across environments**: share or separate the last
  restored profile per desktop.
- **Renumber screens**: recalculates monitor numbers by current position after
  confirmation.
- **Reconfigure screens**: forces the compositor to re-apply the currently
  enabled outputs without turning disabled screens back on.
- **Desktop display settings**: opens the panel or configuration appropriate
  for the active desktop (KDE Plasma display panel, Hyprland configuration via
  `nwg-displays` or the config file, GNOME display panel, or the active niri
  configuration file).

## Fanatec CSL DD

- New **Active SET (live)** card shows the real values of the wheel's active
  SET, refreshes when changed on the wheel itself, writes slider changes
  immediately to the wheel and remembers whether it was left open or closed.
- Per-game profile sliders now save the profile and apply the value live to the
  wheel. **Load into wheel** and **Copy from wheel** buttons are restored.
- Sliders respond to the mouse wheel in steps of 5 (10 for `SEN`, `brF` and
  `FEI`, which the driver rounds to multiples of 10).
- Applying a profile now waits 25 ms and verifies/retries each write, avoiding
  lost settings from the `hid-fanatecff` rapid-write report race when all values
  are applied at game startup.

## Window rules and KDE/KWin fixes

- SimHub/CrewChief free-monitor placement rules use KWin `Apply` instead of
  `Force`, so windows open on the free monitor and remain movable afterwards.
- Game window rules now use Force for fullscreen suppression and decoration
  policy (`fullscreenrule=2`, `decorationpolicyrule=2`). The KWin script waits
  for the asynchronous Wayland fullscreen exit before setting geometry. This
  fixes RaceRoom opening fullscreen on the centre monitor and needing the rule
  to be reapplied on every launch.
- Saved KDE rules and KWin scripts are rewritten and reloaded at ETOL startup.
- The simulator selector in the window-rule dialog is readable in the dark
  theme.

## Compatibility

- Existing 0.6.0 features are unchanged: games, bridges, FFB-HUB, SimHub,
  CrewChief, HF8, Fanatec profiles, udev rules, autostart, Hyprland rules,
  KDE/KWin overlay and window rules.
- Simulator window rules add **niri** support through
  `~/.config/niri/etol-games.kdl`: borderless/square corners and prevent
  fullscreen, without multi-monitor geometry. The top bar belongs to the shell
  and is not hidden by the window rule. **Niri dashboard and overlay support over
  the game is beta/experimental**: overlays may not appear and SimHub may have
  shutdown issues.
- On **niri**, **KDE Plasma** and **Hyprland**, when a monitor profile leaves
  an enabled monitor free outside the simulator's window-rule monitors, SimHub
  and CrewChief open on the first free monitor. If no monitor is free, their
  windows are left where they are. On Hyprland the real simulator window monitor
  is also considered; on KDE the placement rules are only active while a
  simulator is running. On niri, SimHub and CrewChief are opened on the free
  monitor with `open-on-output` window rules instead of moving them at runtime
  (no focus/XWayland primary-output changes), the simulator rule can pin its
  monitor with `open-on-output`, and simulator windows are returned to windowed
  mode if they request fullscreen after opening.
- Hyprland dashboard overlays (SimHub `... (WPF Renderer)`) now disable blur,
  shadow, border and rounding so the overlay window is transparent and
  borderless; existing dashboards are updated on configuration reload.
- Simulator window rules remain **beta**; dashboard overlay rules are stable on
  KDE/KWin and Hyprland. Atomic/Bazzite support remains stable.
- Monitor profiles are stored in `[monitors]` of `~/.config/etol/config.toml`;
  the screen map and per-desktop monitor state live in `~/.config/etol/state/`.

## Requirements

- Linux x86_64, glibc **2.39+** (portable) or **2.44+** (full).
- `python3` and `curl`.
- Portable: `libwebkit2gtk-4.1` + `libgtk-3`.
- Monitor profiles: **KDE Plasma** with `kscreen-doctor`, **Hyprland** with
  `hyprctl`, **GNOME** with Mutter's `DisplayConfig` D-Bus API, or **niri**
  with `niri msg`.
- Everything else keeps the same requirements as 0.6.0.

## Assets

| Asset | Size | SHA-256 |
|---|---|---|
| `ETOL-0.7.0-linux-x86_64-portable.AppImage` | 7.5 MB | bb0e1d177741d5fcce3c480b2eae4c331b911c4dcef8ab474c2487b2437469c6 |
| `ETOL-0.7.0-linux-x86_64-full.AppImage` | 115 MB | 767cc2ad1924bbd6e148cff49f92443ff7fbac9b5687f67c5f7ca11adab92c76 |

## Install

```sh
chmod +x ETOL-0.7.0-linux-x86_64-portable.AppImage
./ETOL-0.7.0-linux-x86_64-portable.AppImage
```
