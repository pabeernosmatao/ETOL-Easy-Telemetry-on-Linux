# ETOL 0.5.3

Display configuration: GameMode wrappers and a Wayland + lsfg-vk warning.

## Display configuration

- New **GameMode** row in **Display configuration**, next to the Gamescope,
  resolution and refresh options:
  - **None**: no wrapper is added (default).
  - **gamemoderun**: Feral GameMode. Fedora, Nobara, Arch/CachyOS,
    Debian/Ubuntu and openSUSE (the `gamemode` package). This is the standard.
  - **game-performance**: CachyOS. Ships with `cachyos-settings` and switches
    the power profile to performance while you play.
  - **gamerun**: only if your distribution provides that command (some
    Nobara/SteamOS setups). The UI notes how to check with
    `command -v gamerun`.
- The selected wrapper is inserted in front of the game in the generated
  command, both with and without Gamescope:
  - `gamescope … -- gamemoderun %command%`
  - `gamemoderun %command%`
- The choice is saved in the same local display configuration as the rest of
  the options and survives restarts.
- **Wayland + lsfg-vk**: the Wayland option now warns that, when combined with
  lsfg-vk, it should be used with Gamescope. Without Gamescope that combination
  does not work well.

## Dashboards on Bazzite / Fedora

- ETOL now finds the Qt6 D-Bus tools that Fedora/Bazzite install as
  `qdbus-qt6` / `/usr/lib64/qt6/bin/qdbus`, in addition to `qdbus6` and
  `qdbus`.
- The KWin rule matches both window classes: `steam_proton` (CachyOS/Wine) and
  `simhubwpf.exe` (Bazzite/Bottles). The title filter still selects only the
  `(WPF Renderer)` dashboards, not the main SimHub window.
- ETOL prefers the system `kwriteconfig6`/`kreadconfig6` binaries, so the
  `~/.local/bin` interceptor created as a workaround no longer changes the
  rule. The old `~/.local/bin/qdbus6` and `~/.local/bin/kwriteconfig6` files can
  be removed.
- `layer=9` and `layerrule=2` are unchanged, so the dashboard stays above
  borderless/fullscreen games.

## Game cards

- **Launch / CrewChief / SimHub buttons are anchored to the bottom of each
  card.** Cards in the same row already stretched to the same height, but a
  long Proton name or a two-line game title left the buttons at different
  heights. They now align across the row.
- **The port/prefix/plugin/startup box is the same size in every card.** Native
  games show `Port: not applicable`, so they keep the same three-column layout,
  and the Proton line reserves two lines so the box starts at the same height
  when a Proton name wraps.

## Fanatec profiles

- The **Fanatec CSL DD** card is now directly below **Applications**, before
  FFB-HUB and DC Pedals.
- Every installed game profile now has **Save profile** and **Load profile**
  buttons in its header, visible without expanding the sliders.
- **Save profile** opens the native save dialog and writes a human-readable
  `.ini` file (`.txt` is also accepted) with the game metadata and all current
  wheel settings under `[settings]`.
- **Load profile** opens the native open dialog, imports the `.ini` into that
  game's profile and applies it to the wheel when it is writable. If the wheel
  is read-only or Fanatec is disabled, the profile is still stored and ETOL
  explains that it could not be applied yet.
- Cancelling either dialog leaves the current configuration unchanged. The
  header buttons do not open or close the profile details.

## Fanatec on Bazzite / Fedora

- **Devices → Fanatec** now shows **Create hidraw rule** on Atomic/Bazzite when
  no valid `uaccess` rule for the Fanatec hidraw is present. The rule
  `70-etol-fanatec-hidraw.rules` grants access to `idVendor 0eb7`; without it
  Proton/LMU can close. A hand-made valid rule such as
  `70-fanatec-hidraw.rules` is detected and the button is hidden.
- The serial udev rule is now `70-etol-serial.rules` (previously `99-`):
  `uaccess` must run before `73-seat-late.rules`. Applying **Set up USB access**
  creates the 70 rule and removes the old 99 rule.

## Upgrading from 0.5.2

- Games, bridges, FFB-HUB, SimHub, CrewChief, HF8, Fanatec profiles, udev rules
  and autostart are preserved.
- Display configuration keeps its previous values. GameMode starts at **None**,
  so the generated command is unchanged until you pick a wrapper.
- Atomic/Bazzite support remains **beta**, as introduced in 0.5.2.

## Requirements

### Always required

- Linux x86_64, glibc **2.39+** (portable) or **2.44+** (full).
- `python3` and `curl`.
- Portable: `libwebkit2gtk-4.1` + `libgtk-3`.
- Steam with the games; Bottles with SimHub (ETOL can prepare both).

### Only if you use that hardware or feature

- **Fanatec CSL DD**: `hid-fanatecff` (packaged as **fanatec-dkms**) loaded and
  `pkexec` for the write rule.
- **DC Pedals**: an archive extractor (`bsdtar`/`7z`/`unrar`) for the official
  RAR and `pkexec` for the udev rule. ETOL installs the extractor if missing.
- **HF8**: no extra packages; `pkexec` only for the optional USB access rule.
- **Port 8888 / wifi dashboards**: `ufw` or `firewalld` only for the **Open port
  8888** button.
- **KDE Plasma** for dashboards over the game and a **StatusNotifier** host for
  the tray icon.
- **GameMode wrappers**: `gamemode` for `gamemoderun`, `cachyos-settings` for
  `game-performance` on CachyOS, or your distribution's `gamerun` command.
  None of them is required to use ETOL.

## Assets

| Asset | Size | SHA-256 |
|---|---|---|
| `ETOL-0.5.3-linux-x86_64-portable.AppImage` | 7.0 MB | `a16e909a82981160f178628510e2be63d5d5281011d0d07a825fcc0130d043c4` |
| `ETOL-0.5.3-linux-x86_64-full.AppImage` | 112 MB | `988936f81c7bd8fca63bbed07ecd24cb7376c7c832cd1099f8126586bfd843cb` |

## Install

```sh
chmod +x ETOL-0.5.3-linux-x86_64-portable.AppImage
./ETOL-0.5.3-linux-x86_64-portable.AppImage
```
