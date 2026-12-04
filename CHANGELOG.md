# Changelog

All notable changes to this project will be documented in this file.

## [1.0.0] - 2026-12-04

### Added
- **Bluetooth (`octopus bt`)**: Async BlueZ (`bluer` D-Bus) backend with live scanning, connect/disconnect (10s timeout), pairing agent modal (passkey confirmation, PIN/passkey input, passkey display), power On/Off, trust toggle, forget/remove, RSSI, and battery % display.
- **Network (`octopus net`)**: NetworkManager (`nmcli`) integration for physical Ethernet and Wi-Fi interfaces (showing assigned IPv4 and gateway), Wi-Fi scanning, radio toggle, masked password modal for unsaved networks, and persistent favorite SSIDs (`~/.config/octopus/owned_wifi.txt`).
- **VPN (`octopus vpn`)**: Tailscale integration (`tailscale status --json`) with local node up/down, peer status/IP/connection type, exit-node switching, and peer ping.
- **Audio (`octopus audio`)**: PipeWire / WirePlumber (`wpctl`) integration for switching default sinks/sources, adjusting volume, and toggling mute.
- **TUI & Packaging**: Keyboard-driven `ratatui` interface (`h`/`l` or `←`/`→` tabs, `j`/`k` or `↑`/`↓` navigation), 3-second background refresh across all modules, Nix flake (`rust-overlay`), and dual `MIT OR Apache-2.0` licensing.
