# octopus

A fast, minimal, keyboard-driven Rust TUI & CLI for managing Linux hardware subsystems—**Bluetooth**, **Ethernet / Wi-Fi**, **Tailscale VPN**, and **PipeWire / WirePlumber Audio**—built for NixOS and window manager scratchpads.

## Features

- **Bluetooth (`bluer` D-Bus)**: Live device discovery, connect/disconnect, interactive pairing agent modal (PIN / passkey confirmation), adapter power On/Off, trust toggle, forget device, RSSI & battery %.
- **Network (`nmcli`)**: Physical Ethernet & Wi-Fi interfaces (with IPv4 & gateway), Wi-Fi scanning, radio toggle, password modal for secured networks, and persistent favorite SSIDs (`~/.config/octopus/owned_wifi.txt`).
- **VPN (`tailscale`)**: Local Tailscale node up/down, Tailnet peer list (IPv4, OS, online/offline, direct/relay), exit-node switching, and peer ping.
- **Audio (`wpctl`)**: Output sinks & input sources, default device switching, volume control (`+/-`), and mute toggle.

## TUI Keybindings

Run `octopus` with no arguments to launch the interactive TUI:

- **Global**: `h`/`l` or `←`/`→` switch tabs, `j`/`k` or `↑`/`↓` move selection, `q`/`Esc` quit
- **Bluetooth**: `Enter`/`Space` connect/disconnect, `s` scan, `p` power On/Off, `t` trust, `x` forget
- **Network**: `Enter`/`Space` connect/disconnect, `s` scan Wi-Fi, `w` Wi-Fi on/off, `f` favorite, `x` forget
- **VPN**: `Enter`/`Space` node up/down, `e` exit node, `p` ping peer
- **Audio**: `Enter`/`Space` set default, `+`/`-` volume (±5%), `m` mute

## CLI Subcommands

```bash
octopus bt status|list|power <on|off>|connect <target>|disconnect <target>
octopus net status|list|wifi <on|off>|connect <target>|disconnect <target>
octopus vpn status|list|up|down|ping <target>
octopus audio status|list|default <target>|volume <target> <level>|mute <target>
```

## Installation (NixOS / Flakes)

Run directly:

```bash
nix run github:chris-vt/octopus
```

Or add to your NixOS `flake.nix`:

```nix
inputs.octopus = {
  url = "github:chris-vt/octopus"; # or ?ref=v1.0.0
  inputs.nixpkgs.follows = "nixpkgs";
};
```

Then include `inputs.octopus.packages.${pkgs.system}.default` in `environment.systemPackages` (or `home.packages`).

## System Dependencies

- BlueZ (`bluetoothd` / `dbus`)
- NetworkManager (`nmcli`)
- Tailscale (`tailscale`)
- PipeWire / WirePlumber (`wpctl`)

## Development

```bash
nix develop
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
nix flake check
nix build
```

## License

Dual-licensed under MIT OR Apache-2.0. See [LICENSE-MIT](LICENSE-MIT).
