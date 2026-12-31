# wl-mirror-tray

A small StatusNotifierItem (SNI + `com.canonical.dbusmenu`) tray app for
[wl-mirror](https://github.com/Ferdi265/wl-mirror). It is meant for a Wayland
session using [Umbriel](https://github.com/noctalia-dev/umbriel) with
[Mandara](https://github.com/theHamdiz/mandara) as the shell (Mandara's `tray`
plugin provides the StatusNotifierWatcher and renders the icon).

Left click opens the menu (`ItemIsMenu`). The monitor that owns the tray icon
you clicked is the one under the pointer (Umbriel reports it as `focused` in
`umbriel outputs --json`). The menu lists the other monitors as sources:
selecting one mirrors it onto the monitor where you pressed the tray, and
"Detener espejo" stops it. If the tray is on DP-1, you see HDMI-A-1 and
HDMI-A-2; if it is on HDMI-A-2, you see DP-1 and HDMI-A-1.

The destination is therefore always the pointer monitor, which also makes the
old Umbriel behaviour of opening `wl-mirror` on the pointer output harmless.

wl-mirror is started as:

```
wl-mirror --fullscreen-output <destination> --scaling fit --no-show-cursor <source>
```

## Features

- Rust binary using `ksni` (SNI + dbusmenu) and tokio; ~3.5 MB RSS idle.
- Discovers outputs with `umbriel outputs --json`; refreshes every 5 seconds
  and when the menu opens.
- Lists the other monitors with a checkmark on the active source; "Detener
  espejo" item and tooltip showing the active mirror. The target is the
  monitor under the pointer when the menu opens.
- Remembers the running `wl-mirror` in
  `$XDG_RUNTIME_DIR/spacium-mirror-<uid>.json`; a stale pidfile or dead process
  is cleaned up automatically.
- Waits for the StatusNotifierWatcher to appear (`assume_sni_available`), so it
  can start before Mandara.
- Logs wl-mirror's stderr to `$XDG_STATE_HOME/spacium/mirror.log`.

## Requirements

- `wl-mirror` on `PATH`
- Umbriel with the `outputs --json` IPC command
- A StatusNotifierWatcher/host on the session bus (Mandara's `tray` plugin is
  on by default)
- Rust >= 1.89 to build

## Build and test

```
cargo build --release --locked
./target/release/spacium-mirror-tray
```

Copy it somewhere on `PATH`, e.g. `install -Dm755
target/release/spacium-mirror-tray ~/.local/bin/spacium-mirror-tray`, and run
it inside the graphical session. Without a watcher (e.g. in a plain terminal
session) it stays alive and registers once one appears; to exercise it in an
isolated bus:

```
dbus-run-session -- bash -c 'spacium-mirror-tray & sleep 1; gdbus call --session \
  --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
  --method org.freedesktop.DBus.ListNames'
```

## Autostart with Umbriel + Mandara

In `~/.config/umbriel/config.toml`:

```toml
[general]
autostart = [
  "/usr/bin/mandara",
  "/usr/bin/spacium-mirror-tray",
]
```

`[general] autostart` in the user's `config.toml` replaces Mandara's generated
autostart array, so keep the Mandara entry. If Mandara detects that the user
config starts Mandara, it stops writing its own autostart line in its drop-in.

## License

MIT
