use crate::cli::{NetAction, PowerState};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Ethernet,
    Wifi,
}

#[derive(Debug, Clone)]
pub struct NetDeviceInfo {
    pub device: String,
    pub kind: NetKind,
    pub state: String,
    pub connection: Option<String>,
    pub ip4_address: Option<String>,
    pub ip4_gateway: Option<String>,
}

impl NetDeviceInfo {
    pub fn is_connected(&self) -> bool {
        self.state.starts_with("connected")
    }

    pub fn glyph(&self) -> &'static str {
        match self.kind {
            NetKind::Ethernet => {
                if self.is_connected() {
                    "󰈀"
                } else {
                    "󰈂"
                }
            }
            NetKind::Wifi => {
                if self.is_connected() {
                    "󰖩"
                } else {
                    "󰖪"
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct WifiNetworkInfo {
    pub ssid: String,
    pub in_use: bool,
    pub signal: u8,
    pub security: String,
    pub saved: bool,
    pub favorite: bool,
}

impl WifiNetworkInfo {
    pub fn glyph(&self) -> &'static str {
        if self.in_use {
            "󰤨"
        } else if self.signal >= 75 {
            "󰤥"
        } else if self.signal >= 50 {
            "󰤢"
        } else if self.signal >= 25 {
            "󰤟"
        } else {
            "󰤯"
        }
    }

    pub fn requires_password(&self) -> bool {
        !self.saved
            && !self.security.is_empty()
            && !self.security.eq_ignore_ascii_case("--")
            && !self.security.eq_ignore_ascii_case("none")
    }
}

#[derive(Debug, Clone)]
pub enum NetItem {
    Device(NetDeviceInfo),
    Wifi(WifiNetworkInfo),
}

#[derive(Debug, Clone, Default)]
pub struct NetStateSnapshot {
    pub wifi_enabled: bool,
    pub scanning: bool,
    pub devices: Vec<NetDeviceInfo>,
    pub wifi_networks: Vec<WifiNetworkInfo>,
}

impl NetStateSnapshot {
    pub fn items(&self) -> Vec<NetItem> {
        let mut out = Vec::with_capacity(self.devices.len() + self.wifi_networks.len());
        for dev in &self.devices {
            out.push(NetItem::Device(dev.clone()));
        }
        for net in &self.wifi_networks {
            out.push(NetItem::Wifi(net.clone()));
        }
        out
    }
}

#[derive(Debug)]
pub enum NetCommand {
    Refresh,
    ToggleWifiRadio,
    ScanWifi,
    ToggleConnect(NetItem),
    ConnectWithPassword { ssid: String, password: String },
    ToggleFavorite(String),
    ForgetWifi(String),
    Shutdown,
}

#[derive(Debug)]
pub enum NetEvent {
    Snapshot(NetStateSnapshot),
    Status(String),
    Error(String),
    PasswordPrompt { ssid: String },
}

fn split_terse_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                current.push(next);
                chars.next();
            } else {
                current.push('\\');
            }
        } else if c == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    fields.push(current);
    fields
}

fn parse_devices(raw: &str) -> Vec<NetDeviceInfo> {
    let mut devices = Vec::new();
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let fields = split_terse_fields(line);
        if fields.len() < 4 {
            continue;
        }
        let kind = match fields[1].as_str() {
            "ethernet" => NetKind::Ethernet,
            "wifi" => NetKind::Wifi,
            _ => continue,
        };
        if fields[2] == "unmanaged" {
            continue;
        }
        let connection = if fields[3].is_empty() {
            None
        } else {
            Some(fields[3].clone())
        };
        devices.push(NetDeviceInfo {
            device: fields[0].clone(),
            kind,
            state: fields[2].clone(),
            connection,
            ip4_address: None,
            ip4_gateway: None,
        });
    }
    devices
}

fn parse_device_ip_details(raw: &str) -> HashMap<String, (Option<String>, Option<String>)> {
    let mut details = HashMap::new();
    let mut current_dev: Option<String> = None;
    let mut current_ip: Option<String> = None;
    let mut current_gw: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(dev) = current_dev.take() {
                details.insert(dev, (current_ip.take(), current_gw.take()));
            }
            continue;
        }
        let fields = split_terse_fields(trimmed);
        if fields.len() < 2 {
            continue;
        }
        let key = fields[0].as_str();
        let val = fields[1].trim();
        if key == "GENERAL.DEVICE" {
            if let Some(dev) = current_dev.take() {
                details.insert(dev, (current_ip.take(), current_gw.take()));
            }
            current_dev = Some(val.to_string());
        } else if key.starts_with("IP4.ADDRESS") && current_ip.is_none() && !val.is_empty() {
            current_ip = Some(val.to_string());
        } else if key == "IP4.GATEWAY" && !val.is_empty() && val != "--" {
            current_gw = Some(val.to_string());
        }
    }
    if let Some(dev) = current_dev.take() {
        details.insert(dev, (current_ip, current_gw));
    }
    details
}

fn favorites_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("octopus").join("owned_wifi.txt"))
}

fn load_favorites() -> HashSet<String> {
    let Some(path) = favorites_path() else {
        return HashSet::new();
    };
    let Ok(contents) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };
    contents
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn save_favorites(favs: &HashSet<String>) -> Result<(), String> {
    let Some(path) = favorites_path() else {
        return Err("Could not determine config directory".to_string());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
    }
    let mut sorted: Vec<&str> = favs.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let body = if sorted.is_empty() {
        String::new()
    } else {
        format!("{}\n", sorted.join("\n"))
    };
    std::fs::write(path, body).map_err(|e| format!("Failed to save favorites: {e}"))
}

fn parse_saved_wifi_ssids(raw: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let fields = split_terse_fields(line);
        if fields.len() >= 2 && fields[1] == "802-11-wireless" && !fields[0].is_empty() {
            set.insert(fields[0].clone());
        }
    }
    set
}

fn parse_wifi_list(
    raw: &str,
    saved_ssids: &HashSet<String>,
    favorites: &HashSet<String>,
) -> Vec<WifiNetworkInfo> {
    let mut best_by_ssid: HashMap<String, WifiNetworkInfo> = HashMap::new();
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let fields = split_terse_fields(line);
        if fields.len() < 4 {
            continue;
        }
        let ssid = fields[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let in_use = fields[0].trim() == "*";
        let signal = fields[2].trim().parse::<u8>().unwrap_or(0);
        let security = fields[3].trim().to_string();
        let saved = saved_ssids.contains(&ssid);
        let favorite = favorites.contains(&ssid);

        let candidate = WifiNetworkInfo {
            ssid: ssid.clone(),
            in_use,
            signal,
            security,
            saved,
            favorite,
        };

        best_by_ssid
            .entry(ssid)
            .and_modify(|existing| {
                if candidate.in_use || (!existing.in_use && candidate.signal > existing.signal) {
                    *existing = candidate.clone();
                }
            })
            .or_insert(candidate);
    }

    let mut list: Vec<WifiNetworkInfo> = best_by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.favorite.cmp(&a.favorite))
            .then_with(|| b.saved.cmp(&a.saved))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    list
}

async fn run_nmcli(args: &[&str]) -> Result<String, String> {
    let output = Command::new("nmcli")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("Failed to run nmcli: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        Err(if msg.is_empty() {
            format!("nmcli exited with {}", output.status)
        } else {
            msg
        })
    }
}

pub async fn fetch_snapshot(scanning: bool) -> Result<NetStateSnapshot, String> {
    let wifi_radio = run_nmcli(&["radio", "wifi"]).await?;
    let wifi_enabled = wifi_radio.trim().eq_ignore_ascii_case("enabled");

    let dev_raw = run_nmcli(&[
        "-t",
        "-f",
        "DEVICE,TYPE,STATE,CONNECTION",
        "device",
        "status",
    ])
    .await?;
    let mut devices = parse_devices(&dev_raw);
    if devices.iter().any(NetDeviceInfo::is_connected) {
        let ip_raw = run_nmcli(&[
            "-t",
            "-f",
            "GENERAL.DEVICE,IP4.ADDRESS,IP4.GATEWAY",
            "device",
            "show",
        ])
        .await
        .unwrap_or_default();
        let ip_details = parse_device_ip_details(&ip_raw);
        for dev in &mut devices {
            if let Some((ip, gw)) = ip_details.get(&dev.device) {
                dev.ip4_address = ip.clone();
                dev.ip4_gateway = gw.clone();
            }
        }
    }

    let wifi_networks = if wifi_enabled {
        let conn_raw = run_nmcli(&["-t", "-f", "NAME,TYPE", "connection", "show"])
            .await
            .unwrap_or_default();
        let saved_ssids = parse_saved_wifi_ssids(&conn_raw);
        let favorites = load_favorites();
        let wifi_raw = run_nmcli(&[
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
        ])
        .await
        .unwrap_or_default();
        parse_wifi_list(&wifi_raw, &saved_ssids, &favorites)
    } else {
        Vec::new()
    };

    Ok(NetStateSnapshot {
        wifi_enabled,
        scanning,
        devices,
        wifi_networks,
    })
}

pub fn spawn_worker() -> (
    mpsc::UnboundedSender<NetCommand>,
    mpsc::UnboundedReceiver<NetEvent>,
) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<NetCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<NetEvent>();
    let refresh_tx = cmd_tx.clone();

    tokio::spawn(async move {
        match fetch_snapshot(false).await {
            Ok(snap) => {
                let _ = evt_tx.send(NetEvent::Snapshot(snap));
            }
            Err(e) => {
                let _ = evt_tx.send(NetEvent::Error(e));
            }
        }

        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if let Ok(snap) = fetch_snapshot(false).await {
                        let _ = evt_tx.send(NetEvent::Snapshot(snap));
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        NetCommand::Shutdown => break,
                        NetCommand::Refresh => {
                            match fetch_snapshot(false).await {
                                Ok(snap) => { let _ = evt_tx.send(NetEvent::Snapshot(snap)); }
                                Err(e) => { let _ = evt_tx.send(NetEvent::Error(e)); }
                            }
                        }
                        NetCommand::ToggleWifiRadio => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let enabled = run_nmcli(&["radio", "wifi"])
                                    .await
                                    .map(|s| s.trim().eq_ignore_ascii_case("enabled"))
                                    .unwrap_or(false);
                                let target = if enabled { "off" } else { "on" };
                                match run_nmcli(&["radio", "wifi", target]).await {
                                    Ok(_) => {
                                        let _ = evt_tx.send(NetEvent::Status(format!("Wi-Fi turned {target}")));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(NetEvent::Error(format!("Wi-Fi toggle failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(NetCommand::Refresh);
                            });
                        }
                        NetCommand::ScanWifi => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            if let Ok(snap) = fetch_snapshot(true).await {
                                let _ = evt_tx.send(NetEvent::Snapshot(snap));
                            }
                            let _ = evt_tx.send(NetEvent::Status("Scanning Wi-Fi networks...".to_string()));
                            tokio::spawn(async move {
                                match run_nmcli(&["device", "wifi", "rescan"]).await {
                                    Ok(_) => {
                                        let _ = evt_tx.send(NetEvent::Status("Wi-Fi scan complete".to_string()));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(NetEvent::Error(format!("Wi-Fi scan failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(NetCommand::Refresh);
                            });
                        }
                        NetCommand::ToggleConnect(item) => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            match item {
                                NetItem::Device(dev) => {
                                    tokio::spawn(async move {
                                        if dev.is_connected() {
                                            let _ = evt_tx.send(NetEvent::Status(format!("Disconnecting {}...", dev.device)));
                                            match run_nmcli(&["device", "disconnect", &dev.device]).await {
                                                Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Disconnected {}", dev.device))); }
                                                Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Disconnect failed: {e}"))); }
                                            }
                                        } else {
                                            let _ = evt_tx.send(NetEvent::Status(format!("Connecting {}...", dev.device)));
                                            match run_nmcli(&["device", "connect", &dev.device]).await {
                                                Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Connected {}", dev.device))); }
                                                Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Connect failed: {e}"))); }
                                            }
                                        }
                                        let _ = refresh_tx.send(NetCommand::Refresh);
                                    });
                                }
                                NetItem::Wifi(net) => {
                                    if net.in_use {
                                        tokio::spawn(async move {
                                            let _ = evt_tx.send(NetEvent::Status(format!("Disconnecting {}...", net.ssid)));
                                            match run_nmcli(&["connection", "down", &net.ssid]).await {
                                                Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Disconnected {}", net.ssid))); }
                                                Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Disconnect failed: {e}"))); }
                                            }
                                            let _ = refresh_tx.send(NetCommand::Refresh);
                                        });
                                    } else if net.requires_password() {
                                        let _ = evt_tx.send(NetEvent::PasswordPrompt { ssid: net.ssid });
                                    } else {
                                        tokio::spawn(async move {
                                            let _ = evt_tx.send(NetEvent::Status(format!("Connecting to {}...", net.ssid)));
                                            let res = if net.saved {
                                                run_nmcli(&["connection", "up", &net.ssid]).await
                                            } else {
                                                run_nmcli(&["device", "wifi", "connect", &net.ssid]).await
                                            };
                                            match res {
                                                Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Connected to {}", net.ssid))); }
                                                Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Connect failed: {e}"))); }
                                            }
                                            let _ = refresh_tx.send(NetCommand::Refresh);
                                        });
                                    }
                                }
                            }
                        }
                        NetCommand::ConnectWithPassword { ssid, password } => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let _ = evt_tx.send(NetEvent::Status(format!("Connecting to {ssid}...")));
                                match run_nmcli(&["device", "wifi", "connect", &ssid, "password", &password]).await {
                                    Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Connected to {ssid}"))); }
                                    Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Connect failed: {e}"))); }
                                }
                                let _ = refresh_tx.send(NetCommand::Refresh);
                            });
                        }
                        NetCommand::ToggleFavorite(ssid) => {
                            let mut favs = load_favorites();
                            let added = if favs.contains(&ssid) {
                                favs.remove(&ssid);
                                false
                            } else {
                                favs.insert(ssid.clone());
                                true
                            };
                            match save_favorites(&favs) {
                                Ok(()) => {
                                    let msg = if added {
                                        format!("Favorited {ssid}")
                                    } else {
                                        format!("Unfavorited {ssid}")
                                    };
                                    let _ = evt_tx.send(NetEvent::Status(msg));
                                }
                                Err(e) => {
                                    let _ = evt_tx.send(NetEvent::Error(e));
                                }
                            }
                            let _ = refresh_tx.send(NetCommand::Refresh);
                        }
                        NetCommand::ForgetWifi(ssid) => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                match run_nmcli(&["connection", "delete", &ssid]).await {
                                    Ok(_) => { let _ = evt_tx.send(NetEvent::Status(format!("Forgot {ssid}"))); }
                                    Err(e) => { let _ = evt_tx.send(NetEvent::Error(format!("Forget failed: {e}"))); }
                                }
                                let _ = refresh_tx.send(NetCommand::Refresh);
                            });
                        }
                    }
                }
            }
        }
    });

    (cmd_tx, evt_rx)
}

pub async fn handle_cli(action: Option<NetAction>) -> Result<(), String> {
    match action.unwrap_or(NetAction::Status) {
        NetAction::Status => {
            let snap = fetch_snapshot(false).await?;
            let connected = snap.devices.iter().filter(|d| d.is_connected()).count();
            println!(
                "Wi-Fi: {} | Interfaces: {} ({} connected) | Visible Wi-Fi: {}",
                if snap.wifi_enabled { "on" } else { "off" },
                snap.devices.len(),
                connected,
                snap.wifi_networks.len()
            );
        }
        NetAction::List => {
            let snap = fetch_snapshot(false).await?;
            for dev in &snap.devices {
                let kind = match dev.kind {
                    NetKind::Ethernet => "ethernet",
                    NetKind::Wifi => "wifi",
                };
                let conn = dev.connection.as_deref().unwrap_or("-");
                println!("{}  [{}]  {}  ({})", dev.device, kind, dev.state, conn);
            }
            for net in &snap.wifi_networks {
                let mark = if net.in_use { "*" } else { " " };
                let saved = if net.saved { "saved" } else { "unsaved" };
                let sec = if net.security.is_empty() {
                    "open"
                } else {
                    &net.security
                };
                println!(
                    "{} {}  {}%  [{} · {}]",
                    mark, net.ssid, net.signal, sec, saved
                );
            }
        }
        NetAction::Wifi { state } => {
            let val = if state == PowerState::On { "on" } else { "off" };
            run_nmcli(&["radio", "wifi", val]).await?;
            println!("Wi-Fi turned {val}");
        }
        NetAction::Connect { target } => {
            let snap = fetch_snapshot(false).await?;
            if snap.devices.iter().any(|d| d.device == target) {
                run_nmcli(&["device", "connect", &target]).await?;
                println!("Connected {target}");
            } else if snap
                .wifi_networks
                .iter()
                .any(|w| w.ssid == target && w.saved)
            {
                run_nmcli(&["connection", "up", &target]).await?;
                println!("Connected to {target}");
            } else {
                run_nmcli(&["device", "wifi", "connect", &target]).await?;
                println!("Connected to {target}");
            }
        }
        NetAction::Disconnect { target } => {
            let snap = fetch_snapshot(false).await?;
            if snap.devices.iter().any(|d| d.device == target) {
                run_nmcli(&["device", "disconnect", &target]).await?;
                println!("Disconnected {target}");
            } else {
                run_nmcli(&["connection", "down", &target]).await?;
                println!("Disconnected {target}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_terse_handles_escaped_colons() {
        let fields = split_terse_fields(r"My\:WiFi:802-11-wireless:wlp2s0");
        assert_eq!(fields, vec!["My:WiFi", "802-11-wireless", "wlp2s0"]);
    }

    #[test]
    fn parse_devices_filters_virtual_and_unmanaged() {
        let raw = "\
enp1s0:ethernet:connected:Wired connection 1
tailscale0:tun:connected (externally):tailscale0
docker0:bridge:connected (externally):docker0
wlp2s0:wifi:disconnected:
veth123:ethernet:unmanaged:
";
        let devs = parse_devices(raw);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].device, "enp1s0");
        assert_eq!(devs[0].kind, NetKind::Ethernet);
        assert_eq!(devs[0].connection.as_deref(), Some("Wired connection 1"));
        assert_eq!(devs[1].device, "wlp2s0");
        assert_eq!(devs[1].kind, NetKind::Wifi);
        assert_eq!(devs[1].connection, None);
    }

    #[test]
    fn parse_wifi_deduplicates_and_sorts() {
        let mut saved = HashSet::new();
        saved.insert("bonobo_ap".to_string());
        let mut favs = HashSet::new();
        favs.insert("OtherRouter".to_string());
        let raw = "\
 :bonobo_ap:55:WPA2
*:HomeNet:70:WPA2
 :bonobo_ap:80:WPA2
 :OtherRouter:45:WPA2
 :--:40:WPA2
";
        let nets = parse_wifi_list(raw, &saved, &favs);
        assert_eq!(nets.len(), 4);
        assert_eq!(nets[0].ssid, "HomeNet");
        assert!(nets[0].in_use);
        assert_eq!(nets[1].ssid, "OtherRouter");
        assert!(nets[1].favorite);
        assert_eq!(nets[2].ssid, "bonobo_ap");
        assert_eq!(nets[2].signal, 80);
        assert!(nets[2].saved);
    }

    #[test]
    fn parse_device_ip_details_extracts_ip_and_gw() {
        let raw = "\
GENERAL.DEVICE:enp1s0
IP4.ADDRESS[1]:192.168.10.87/24
IP4.GATEWAY:192.168.10.1

GENERAL.DEVICE:wlp2s0
IP4.GATEWAY:--
";
        let details = parse_device_ip_details(raw);
        assert_eq!(
            details.get("enp1s0"),
            Some(&(
                Some("192.168.10.87/24".to_string()),
                Some("192.168.10.1".to_string())
            ))
        );
        assert_eq!(details.get("wlp2s0"), Some(&(None, None)));
    }
}
