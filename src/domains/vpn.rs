use crate::cli::VpnAction;
use serde::Deserialize;
use std::collections::HashMap;
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct VpnPeerInfo {
    pub hostname: String,
    pub ip4: Option<String>,
    pub os: String,
    pub online: bool,
    pub exit_node_option: bool,
    pub active_exit_node: bool,
    pub connection_kind: Option<String>,
}

impl VpnPeerInfo {
    pub fn glyph(&self) -> &'static str {
        if self.active_exit_node {
            "󰖂"
        } else if self.online {
            "●"
        } else {
            "○"
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct VpnStateSnapshot {
    pub backend_state: String,
    pub running: bool,
    pub self_hostname: String,
    pub self_ip4: Option<String>,
    pub active_exit_node: Option<String>,
    pub peers: Vec<VpnPeerInfo>,
}

#[derive(Debug, Clone)]
pub enum VpnItem {
    SelfStatus,
    Peer(VpnPeerInfo),
}

impl VpnStateSnapshot {
    pub fn items(&self) -> Vec<VpnItem> {
        let mut out = Vec::with_capacity(1 + self.peers.len());
        out.push(VpnItem::SelfStatus);
        for peer in &self.peers {
            out.push(VpnItem::Peer(peer.clone()));
        }
        out
    }
}

#[derive(Debug)]
pub enum VpnCommand {
    Refresh,
    TogglePower,
    ToggleExitNode(VpnPeerInfo),
    PingPeer(String),
    Shutdown,
}

#[derive(Debug)]
pub enum VpnEvent {
    Snapshot(VpnStateSnapshot),
    Status(String),
    Error(String),
}

#[derive(Debug, Deserialize)]
struct RawTailscaleStatus {
    #[serde(rename = "BackendState", default)]
    backend_state: String,
    #[serde(rename = "Self")]
    self_node: Option<RawNode>,
    #[serde(rename = "Peer")]
    peers: Option<HashMap<String, RawNode>>,
    #[serde(rename = "ExitNodeStatus")]
    exit_node_status: Option<RawExitNodeStatus>,
}

#[derive(Debug, Deserialize)]
struct RawExitNodeStatus {
    #[serde(rename = "ID", default)]
    id: String,
}

#[derive(Debug, Deserialize)]
struct RawNode {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "HostName", default)]
    host_name: String,
    #[serde(rename = "OS", default)]
    os: String,
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Vec<String>,
    #[serde(rename = "Online", default)]
    online: bool,
    #[serde(rename = "ExitNodeOption", default)]
    exit_node_option: bool,
    #[serde(rename = "CurAddr", default)]
    cur_addr: String,
    #[serde(rename = "Relay", default)]
    relay: String,
    #[serde(rename = "Active", default)]
    active: bool,
}

fn first_ipv4(ips: &[String]) -> Option<String> {
    ips.iter().find(|ip| !ip.contains(':')).cloned()
}

fn parse_tailscale_status(raw: &str) -> Result<VpnStateSnapshot, String> {
    let parsed: RawTailscaleStatus =
        serde_json::from_str(raw).map_err(|e| format!("Failed to parse tailscale JSON: {e}"))?;

    let running = parsed.backend_state.eq_ignore_ascii_case("Running");
    let (self_hostname, self_ip4) = match &parsed.self_node {
        Some(s) => (s.host_name.clone(), first_ipv4(&s.tailscale_ips)),
        None => ("localhost".to_string(), None),
    };

    let active_exit_id = parsed.exit_node_status.map(|e| e.id);
    let mut active_exit_node = None;

    let mut peers: Vec<VpnPeerInfo> = parsed
        .peers
        .unwrap_or_default()
        .into_values()
        .map(|p| {
            let is_exit = active_exit_id.as_deref() == Some(p.id.as_str()) && !p.id.is_empty();
            if is_exit {
                active_exit_node = Some(p.host_name.clone());
            }
            let connection_kind = if p.active {
                if !p.cur_addr.is_empty() {
                    Some("direct".to_string())
                } else if !p.relay.is_empty() {
                    Some(format!("relay:{}", p.relay))
                } else {
                    None
                }
            } else {
                None
            };
            VpnPeerInfo {
                hostname: p.host_name,
                ip4: first_ipv4(&p.tailscale_ips),
                os: p.os,
                online: p.online,
                exit_node_option: p.exit_node_option,
                active_exit_node: is_exit,
                connection_kind,
            }
        })
        .collect();

    peers.sort_by(|a, b| {
        b.active_exit_node
            .cmp(&a.active_exit_node)
            .then_with(|| b.online.cmp(&a.online))
            .then_with(|| a.hostname.to_lowercase().cmp(&b.hostname.to_lowercase()))
    });

    Ok(VpnStateSnapshot {
        backend_state: if parsed.backend_state.is_empty() {
            "Unknown".to_string()
        } else {
            parsed.backend_state
        },
        running,
        self_hostname,
        self_ip4,
        active_exit_node,
        peers,
    })
}

async fn run_tailscale(args: &[&str]) -> Result<String, String> {
    let output = Command::new("tailscale")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("Failed to run tailscale: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        Err(if msg.is_empty() {
            format!("tailscale exited with {}", output.status)
        } else {
            msg
        })
    }
}

pub async fn fetch_snapshot() -> Result<VpnStateSnapshot, String> {
    let raw = run_tailscale(&["status", "--json"]).await?;
    parse_tailscale_status(&raw)
}

pub fn spawn_worker() -> (
    mpsc::UnboundedSender<VpnCommand>,
    mpsc::UnboundedReceiver<VpnEvent>,
) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<VpnCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<VpnEvent>();
    let refresh_tx = cmd_tx.clone();

    tokio::spawn(async move {
        match fetch_snapshot().await {
            Ok(snap) => {
                let _ = evt_tx.send(VpnEvent::Snapshot(snap));
            }
            Err(e) => {
                let _ = evt_tx.send(VpnEvent::Error(e));
            }
        }

        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if let Ok(snap) = fetch_snapshot().await {
                        let _ = evt_tx.send(VpnEvent::Snapshot(snap));
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        VpnCommand::Shutdown => break,
                        VpnCommand::Refresh => {
                            match fetch_snapshot().await {
                                Ok(snap) => { let _ = evt_tx.send(VpnEvent::Snapshot(snap)); }
                                Err(e) => { let _ = evt_tx.send(VpnEvent::Error(e)); }
                            }
                        }
                        VpnCommand::TogglePower => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let is_running = fetch_snapshot()
                                    .await
                                    .map(|s| s.running)
                                    .unwrap_or(false);
                                let args = if is_running { ["down"] } else { ["up"] };
                                let _ = evt_tx.send(VpnEvent::Status(format!(
                                    "Running tailscale {}...",
                                    args[0]
                                )));
                                match run_tailscale(&args).await {
                                    Ok(_) => {
                                        let state = if is_running { "down" } else { "up" };
                                        let _ = evt_tx.send(VpnEvent::Status(format!("Tailscale is {state}")));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(VpnEvent::Error(format!("Tailscale {} failed: {e}", args[0])));
                                    }
                                }
                                let _ = refresh_tx.send(VpnCommand::Refresh);
                            });
                        }
                        VpnCommand::ToggleExitNode(peer) => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                if !peer.exit_node_option {
                                    let _ = evt_tx.send(VpnEvent::Error(format!(
                                        "{} does not advertise an exit node",
                                        peer.hostname
                                    )));
                                    return;
                                }
                                let arg = if peer.active_exit_node {
                                    "--exit-node=".to_string()
                                } else {
                                    format!("--exit-node={}", peer.hostname)
                                };
                                match run_tailscale(&["set", &arg]).await {
                                    Ok(_) => {
                                        let msg = if peer.active_exit_node {
                                            "Cleared exit node".to_string()
                                        } else {
                                            format!("Exit node set to {}", peer.hostname)
                                        };
                                        let _ = evt_tx.send(VpnEvent::Status(msg));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(VpnEvent::Error(format!("Exit node failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(VpnCommand::Refresh);
                            });
                        }
                        VpnCommand::PingPeer(host) => {
                            let evt_tx = evt_tx.clone();
                            tokio::spawn(async move {
                                let _ = evt_tx.send(VpnEvent::Status(format!("Pinging {host}...")));
                                match run_tailscale(&["ping", "-c", "1", &host]).await {
                                    Ok(out) => {
                                        let line = out
                                            .lines()
                                            .find(|l| l.contains("pong"))
                                            .or_else(|| out.lines().next())
                                            .unwrap_or("pong")
                                            .trim()
                                            .to_string();
                                        let _ = evt_tx.send(VpnEvent::Status(line));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(VpnEvent::Error(format!("Ping failed: {e}")));
                                    }
                                }
                            });
                        }
                    }
                }
            }
        }
    });

    (cmd_tx, evt_rx)
}

pub async fn handle_cli(action: Option<VpnAction>) -> Result<(), String> {
    match action.unwrap_or(VpnAction::Status) {
        VpnAction::Status => {
            let snap = fetch_snapshot().await?;
            let ip = snap.self_ip4.as_deref().unwrap_or("-");
            let online = snap.peers.iter().filter(|p| p.online).count();
            let exit = snap.active_exit_node.as_deref().unwrap_or("none");
            println!(
                "Tailscale: {} | Self: {} ({}) | Peers: {}/{} online | Exit node: {}",
                snap.backend_state,
                snap.self_hostname,
                ip,
                online,
                snap.peers.len(),
                exit
            );
        }
        VpnAction::List => {
            let snap = fetch_snapshot().await?;
            for peer in &snap.peers {
                let ip = peer.ip4.as_deref().unwrap_or("-");
                let status = if peer.online { "online" } else { "offline" };
                let exit = if peer.active_exit_node {
                    " · active-exit"
                } else if peer.exit_node_option {
                    " · exit-option"
                } else {
                    ""
                };
                println!(
                    "{} {:<16} {:<16} [{} · {}{}]",
                    peer.glyph(),
                    peer.hostname,
                    ip,
                    peer.os,
                    status,
                    exit
                );
            }
        }
        VpnAction::Up => {
            run_tailscale(&["up"]).await?;
            println!("Tailscale is up");
        }
        VpnAction::Down => {
            run_tailscale(&["down"]).await?;
            println!("Tailscale is down");
        }
        VpnAction::Ping { target } => {
            let out = run_tailscale(&["ping", "-c", "1", &target]).await?;
            print!("{out}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tailscale_status_extracts_self_and_sorted_peers() {
        let raw = r#"{
            "BackendState": "Running",
            "Self": {
                "ID": "self1",
                "HostName": "dreambox",
                "OS": "linux",
                "TailscaleIPs": ["100.93.175.52", "fd7a::1"]
            },
            "ExitNodeStatus": { "ID": "p2" },
            "Peer": {
                "p1": {
                    "ID": "p1",
                    "HostName": "apollo",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.2"],
                    "Online": false,
                    "ExitNodeOption": false
                },
                "p2": {
                    "ID": "p2",
                    "HostName": "dmz",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.3"],
                    "Online": true,
                    "ExitNodeOption": true,
                    "Active": true,
                    "CurAddr": "1.2.3.4:41641"
                },
                "p3": {
                    "ID": "p3",
                    "HostName": "homelab",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.4"],
                    "Online": true,
                    "ExitNodeOption": false,
                    "Active": false
                }
            }
        }"#;

        let snap = parse_tailscale_status(raw).unwrap();
        assert!(snap.running);
        assert_eq!(snap.self_hostname, "dreambox");
        assert_eq!(snap.self_ip4.as_deref(), Some("100.93.175.52"));
        assert_eq!(snap.active_exit_node.as_deref(), Some("dmz"));
        assert_eq!(snap.peers.len(), 3);
        assert_eq!(snap.peers[0].hostname, "dmz");
        assert!(snap.peers[0].active_exit_node);
        assert_eq!(snap.peers[0].connection_kind.as_deref(), Some("direct"));
        assert_eq!(snap.peers[1].hostname, "homelab");
        assert_eq!(snap.peers[2].hostname, "apollo");
        assert!(!snap.peers[2].online);
    }
}
