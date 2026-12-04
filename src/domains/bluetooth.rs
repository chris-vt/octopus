use crate::cli::{BtAction, PowerState};
use bluer::{
    Adapter, Address, Session,
    agent::{Agent, ReqError},
};
use futures_util::StreamExt;
use std::pin::Pin;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct BtDeviceInfo {
    pub address: Address,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub trusted: bool,
    pub rssi: Option<i16>,
    pub battery: Option<u8>,
    pub icon: Option<String>,
}

impl BtDeviceInfo {
    pub fn glyph(&self) -> &'static str {
        if self.connected {
            return "󰂱";
        }
        match self.icon.as_deref() {
            Some("audio-headset") | Some("audio-headphones") => "󰋋",
            Some("audio-card") | Some("audio-speakers") => "󰓃",
            Some("input-keyboard") => "󰌌",
            Some("input-mouse") => "󰍽",
            Some("input-gaming") => "󰊖",
            Some("phone") => "󰏲",
            _ if self.paired => "󰂯",
            _ => "󰂲",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BtStateSnapshot {
    pub adapter_name: String,
    pub powered: bool,
    pub discovering: bool,
    pub devices: Vec<BtDeviceInfo>,
}

#[derive(Debug)]
pub enum BtCommand {
    Refresh,
    TogglePower,
    ToggleScan,
    ToggleConnect(Address),
    ToggleTrust(Address),
    Remove(Address),
    Shutdown,
}

#[derive(Debug)]
pub enum AgentPromptKind {
    ConfirmPasskey {
        passkey: u32,
        respond: oneshot::Sender<bool>,
    },
    Authorize {
        respond: oneshot::Sender<bool>,
    },
    EnterPin {
        respond: oneshot::Sender<Option<String>>,
    },
    EnterPasskey {
        respond: oneshot::Sender<Option<u32>>,
    },
    DisplayCode {
        code: String,
    },
}

#[derive(Debug)]
pub struct AgentPrompt {
    pub device: Address,
    pub kind: AgentPromptKind,
}

#[derive(Debug)]
pub enum BtEvent {
    Snapshot(BtStateSnapshot),
    Status(String),
    Error(String),
    AgentPrompt(AgentPrompt),
    ClearAgentPrompt,
}

async fn get_adapter() -> Result<(Session, Adapter), String> {
    let session = Session::new()
        .await
        .map_err(|e| format!("Failed to connect to D-Bus BlueZ session: {e}"))?;
    let adapter = session
        .default_adapter()
        .await
        .map_err(|e| format!("No default Bluetooth adapter found: {e}"))?;
    Ok((session, adapter))
}

fn display_name(addr: Address, alias: Option<String>, raw_name: Option<String>) -> String {
    let mac_colon = addr.to_string();
    let mac_dash = mac_colon.replace(':', "-");
    let is_real_name = |s: &str| {
        !s.is_empty() && !s.eq_ignore_ascii_case(&mac_colon) && !s.eq_ignore_ascii_case(&mac_dash)
    };

    alias
        .filter(|s| is_real_name(s))
        .or_else(|| raw_name.filter(|s| is_real_name(s)))
        .unwrap_or_else(|| "Unnamed device".to_string())
}

async fn read_device_info(adapter: &Adapter, addr: Address) -> Option<BtDeviceInfo> {
    let dev = adapter.device(addr).ok()?;
    let alias = dev.alias().await.ok();
    let raw_name = dev.name().await.ok().flatten();
    let name = display_name(addr, alias, raw_name);
    let connected = dev.is_connected().await.unwrap_or(false);
    let paired = dev.is_paired().await.unwrap_or(false);
    let trusted = dev.is_trusted().await.unwrap_or(false);
    let rssi = dev.rssi().await.ok().flatten();
    let battery = dev.battery_percentage().await.ok().flatten();
    let icon = dev.icon().await.ok().flatten();

    Some(BtDeviceInfo {
        address: addr,
        name,
        connected,
        paired,
        trusted,
        rssi,
        battery,
        icon,
    })
}

pub async fn fetch_snapshot(
    adapter: &Adapter,
    discovering: bool,
) -> Result<BtStateSnapshot, String> {
    let powered = adapter
        .is_powered()
        .await
        .map_err(|e| format!("Failed to read adapter power state: {e}"))?;
    let addrs = adapter
        .device_addresses()
        .await
        .map_err(|e| format!("Failed to list Bluetooth devices: {e}"))?;

    let mut devices = Vec::with_capacity(addrs.len());
    for addr in addrs {
        if let Some(info) = read_device_info(adapter, addr).await {
            devices.push(info);
        }
    }

    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| b.rssi.unwrap_or(i16::MIN).cmp(&a.rssi.unwrap_or(i16::MIN)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(BtStateSnapshot {
        adapter_name: adapter.name().to_string(),
        powered,
        discovering,
        devices,
    })
}

async fn resolve_device_addr(adapter: &Adapter, query: &str) -> Result<Address, String> {
    if let Ok(addr) = query.parse::<Address>() {
        return Ok(addr);
    }

    let needle = query.to_lowercase();
    let addrs = adapter
        .device_addresses()
        .await
        .map_err(|e| format!("Failed to list devices: {e}"))?;

    for addr in addrs {
        if let Some(info) = read_device_info(adapter, addr).await
            && info.name.to_lowercase().contains(&needle)
        {
            return Ok(addr);
        }
    }

    Err(format!("No Bluetooth device matching '{query}'"))
}

fn build_agent(evt_tx: mpsc::UnboundedSender<BtEvent>) -> Agent {
    let tx_confirm = evt_tx.clone();
    let tx_auth = evt_tx.clone();
    let tx_pin = evt_tx.clone();
    let tx_passkey = evt_tx.clone();
    let tx_disp_pin = evt_tx.clone();
    let tx_disp_pass = evt_tx;

    Agent {
        request_default: false,
        request_confirmation: Some(Box::new(move |req| {
            let tx = tx_confirm.clone();
            Box::pin(async move {
                let (respond, rx) = oneshot::channel();
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::ConfirmPasskey {
                        passkey: req.passkey,
                        respond,
                    },
                }));
                match rx.await {
                    Ok(true) => Ok(()),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        request_authorization: Some(Box::new(move |req| {
            let tx = tx_auth.clone();
            Box::pin(async move {
                let (respond, rx) = oneshot::channel();
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::Authorize { respond },
                }));
                match rx.await {
                    Ok(true) => Ok(()),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        request_pin_code: Some(Box::new(move |req| {
            let tx = tx_pin.clone();
            Box::pin(async move {
                let (respond, rx) = oneshot::channel();
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::EnterPin { respond },
                }));
                match rx.await {
                    Ok(Some(pin)) => Ok(pin),
                    _ => Err(ReqError::Canceled),
                }
            })
        })),
        request_passkey: Some(Box::new(move |req| {
            let tx = tx_passkey.clone();
            Box::pin(async move {
                let (respond, rx) = oneshot::channel();
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::EnterPasskey { respond },
                }));
                match rx.await {
                    Ok(Some(passkey)) => Ok(passkey),
                    _ => Err(ReqError::Canceled),
                }
            })
        })),
        display_pin_code: Some(Box::new(move |req| {
            let tx = tx_disp_pin.clone();
            Box::pin(async move {
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::DisplayCode { code: req.pincode },
                }));
                tokio::spawn(async move {
                    let _ = req.cancel.await;
                    let _ = tx.send(BtEvent::ClearAgentPrompt);
                });
                Ok(())
            })
        })),
        display_passkey: Some(Box::new(move |req| {
            let tx = tx_disp_pass.clone();
            Box::pin(async move {
                let _ = tx.send(BtEvent::AgentPrompt(AgentPrompt {
                    device: req.device,
                    kind: AgentPromptKind::DisplayCode {
                        code: format!("{:06}", req.passkey),
                    },
                }));
                tokio::spawn(async move {
                    let _ = req.cancel.await;
                    let _ = tx.send(BtEvent::ClearAgentPrompt);
                });
                Ok(())
            })
        })),
        ..Default::default()
    }
}

pub fn spawn_worker() -> (
    mpsc::UnboundedSender<BtCommand>,
    mpsc::UnboundedReceiver<BtEvent>,
) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<BtCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<BtEvent>();
    let refresh_tx = cmd_tx.clone();

    tokio::spawn(async move {
        let (session, adapter) = match get_adapter().await {
            Ok(pair) => pair,
            Err(e) => {
                let _ = evt_tx.send(BtEvent::Error(e));
                return;
            }
        };

        let _agent_handle = match session.register_agent(build_agent(evt_tx.clone())).await {
            Ok(handle) => Some(handle),
            Err(e) => {
                let _ = evt_tx.send(BtEvent::Error(format!("Agent registration failed: {e}")));
                None
            }
        };

        type DiscoveryStream =
            Pin<Box<dyn futures_util::Stream<Item = bluer::AdapterEvent> + Send>>;
        let mut discovery_stream: Option<DiscoveryStream> = None;

        if let Ok(snap) = fetch_snapshot(&adapter, false).await {
            let _ = evt_tx.send(BtEvent::Snapshot(snap));
        }

        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if let Ok(snap) = fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                        let _ = evt_tx.send(BtEvent::Snapshot(snap));
                    }
                }
                Some(event) = async {
                    match discovery_stream.as_mut() {
                        Some(stream) => stream.next().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if matches!(event, bluer::AdapterEvent::DeviceAdded(_) | bluer::AdapterEvent::DeviceRemoved(_))
                        && let Ok(snap) = fetch_snapshot(&adapter, true).await
                    {
                        let _ = evt_tx.send(BtEvent::Snapshot(snap));
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        BtCommand::Shutdown => {
                            drop(discovery_stream);
                            break;
                        }
                        BtCommand::Refresh => {
                            match fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                                Ok(snap) => { let _ = evt_tx.send(BtEvent::Snapshot(snap)); }
                                Err(e) => { let _ = evt_tx.send(BtEvent::Error(e)); }
                            }
                        }
                        BtCommand::TogglePower => {
                            let current = adapter.is_powered().await.unwrap_or(false);
                            if current {
                                discovery_stream = None;
                            }
                            match adapter.set_powered(!current).await {
                                Ok(()) => {
                                    let state = if !current { "on" } else { "off" };
                                    let _ = evt_tx.send(BtEvent::Status(format!("Bluetooth powered {state}")));
                                }
                                Err(e) => { let _ = evt_tx.send(BtEvent::Error(format!("Power toggle failed: {e}"))); }
                            }
                            if let Ok(snap) = fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                                let _ = evt_tx.send(BtEvent::Snapshot(snap));
                            }
                        }
                        BtCommand::ToggleScan => {
                            if discovery_stream.is_some() {
                                discovery_stream = None;
                                let _ = evt_tx.send(BtEvent::Status("Scan stopped".to_string()));
                            } else {
                                if !adapter.is_powered().await.unwrap_or(false) {
                                    let _ = adapter.set_powered(true).await;
                                }
                                match adapter.discover_devices().await {
                                    Ok(stream) => {
                                        discovery_stream = Some(Box::pin(stream));
                                        let _ = evt_tx.send(BtEvent::Status("Scanning for devices...".to_string()));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(BtEvent::Error(format!("Scan failed: {e}")));
                                    }
                                }
                            }
                            if let Ok(snap) = fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                                let _ = evt_tx.send(BtEvent::Snapshot(snap));
                            }
                        }
                        BtCommand::ToggleConnect(addr) => {
                            let adapter = adapter.clone();
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                match adapter.device(addr) {
                                    Ok(dev) => {
                                        let is_conn = dev.is_connected().await.unwrap_or(false);
                                        if is_conn {
                                            let _ = evt_tx.send(BtEvent::Status(format!(
                                                "Disconnecting {addr}..."
                                            )));
                                            match dev.disconnect().await {
                                                Ok(()) => {
                                                    let _ = evt_tx.send(BtEvent::Status(format!(
                                                        "Disconnected {addr}"
                                                    )));
                                                }
                                                Err(e) => {
                                                    let _ = evt_tx.send(BtEvent::Error(format!(
                                                        "Disconnect failed: {e}"
                                                    )));
                                                }
                                            }
                                        } else {
                                            const OP_TIMEOUT: std::time::Duration =
                                                std::time::Duration::from_secs(10);

                                            let _ = evt_tx.send(BtEvent::Status(format!(
                                                "Connecting to {addr}..."
                                            )));
                                            if !dev.is_paired().await.unwrap_or(false) {
                                                match tokio::time::timeout(OP_TIMEOUT, dev.pair())
                                                    .await
                                                {
                                                    Ok(Ok(())) => {}
                                                    Ok(Err(e)) => {
                                                        let _ = evt_tx.send(BtEvent::Error(
                                                            format!("Pair failed: {e}"),
                                                        ));
                                                        let _ = refresh_tx.send(BtCommand::Refresh);
                                                        return;
                                                    }
                                                    Err(_) => {
                                                        let _ = evt_tx.send(BtEvent::Error(
                                                            format!("Pair timed out for {addr}"),
                                                        ));
                                                        let _ = refresh_tx.send(BtCommand::Refresh);
                                                        return;
                                                    }
                                                }
                                            }
                                            if dev.is_connected().await.unwrap_or(false) {
                                                let _ = evt_tx.send(BtEvent::Status(format!(
                                                    "Connected to {addr}"
                                                )));
                                            } else {
                                                match tokio::time::timeout(
                                                    OP_TIMEOUT,
                                                    dev.connect(),
                                                )
                                                .await
                                                {
                                                    Ok(Ok(())) => {
                                                        let _ = evt_tx.send(BtEvent::Status(
                                                            format!("Connected to {addr}"),
                                                        ));
                                                    }
                                                    Ok(Err(e)) => {
                                                        let _ = evt_tx.send(BtEvent::Error(
                                                            format!("Connect failed: {e}"),
                                                        ));
                                                    }
                                                    Err(_) => {
                                                        let _ = evt_tx.send(BtEvent::Error(
                                                            format!("Connect timed out for {addr}"),
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(BtEvent::Error(format!(
                                            "Device lookup failed: {e}"
                                        )));
                                    }
                                }
                                let _ = refresh_tx.send(BtCommand::Refresh);
                            });
                        }
                        BtCommand::ToggleTrust(addr) => {
                            if let Ok(dev) = adapter.device(addr) {
                                let trusted = dev.is_trusted().await.unwrap_or(false);
                                match dev.set_trusted(!trusted).await {
                                    Ok(()) => {
                                        let msg = if !trusted { "Trusted" } else { "Untrusted" };
                                        let _ = evt_tx.send(BtEvent::Status(format!("{msg} {addr}")));
                                    }
                                    Err(e) => { let _ = evt_tx.send(BtEvent::Error(format!("Trust toggle failed: {e}"))); }
                                }
                            }
                            if let Ok(snap) = fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                                let _ = evt_tx.send(BtEvent::Snapshot(snap));
                            }
                        }
                        BtCommand::Remove(addr) => {
                            match adapter.remove_device(addr).await {
                                Ok(()) => { let _ = evt_tx.send(BtEvent::Status(format!("Removed {addr}"))); }
                                Err(e) => { let _ = evt_tx.send(BtEvent::Error(format!("Remove failed: {e}"))); }
                            }
                            if let Ok(snap) = fetch_snapshot(&adapter, discovery_stream.is_some()).await {
                                let _ = evt_tx.send(BtEvent::Snapshot(snap));
                            }
                        }
                    }
                }
            }
        }
    });

    (cmd_tx, evt_rx)
}

pub async fn handle_cli(action: Option<BtAction>) -> Result<(), String> {
    let (_session, adapter) = get_adapter().await?;

    match action.unwrap_or(BtAction::Status) {
        BtAction::Status => {
            let snap =
                fetch_snapshot(&adapter, adapter.is_discovering().await.unwrap_or(false)).await?;
            let connected_count = snap.devices.iter().filter(|d| d.connected).count();
            println!(
                "Adapter: {} | Powered: {} | Discovering: {} | Devices: {} ({} connected)",
                snap.adapter_name,
                if snap.powered { "on" } else { "off" },
                if snap.discovering { "yes" } else { "no" },
                snap.devices.len(),
                connected_count
            );
        }
        BtAction::List => {
            let snap = fetch_snapshot(&adapter, false).await?;
            if snap.devices.is_empty() {
                println!("No Bluetooth devices found.");
                return Ok(());
            }
            for dev in snap.devices {
                let conn = if dev.connected {
                    "connected"
                } else {
                    "disconnected"
                };
                let paired = if dev.paired { "paired" } else { "unpaired" };
                let bat = dev.battery.map(|b| format!(" ({b}%)")).unwrap_or_default();
                println!(
                    "{}  {}  [{}, {}]{}",
                    dev.address, dev.name, conn, paired, bat
                );
            }
        }
        BtAction::Power { state } => {
            let on = state == PowerState::On;
            adapter
                .set_powered(on)
                .await
                .map_err(|e| format!("Failed to set Bluetooth power: {e}"))?;
            println!("Bluetooth powered {}", if on { "on" } else { "off" });
        }
        BtAction::Connect { target } => {
            let addr = resolve_device_addr(&adapter, &target).await?;
            let dev = adapter
                .device(addr)
                .map_err(|e| format!("Device lookup failed: {e}"))?;
            if !dev.is_paired().await.unwrap_or(false) {
                dev.pair()
                    .await
                    .map_err(|e| format!("Failed to pair {addr}: {e}"))?;
            }
            dev.connect()
                .await
                .map_err(|e| format!("Failed to connect to {addr}: {e}"))?;
            println!("Connected to {addr}");
        }
        BtAction::Disconnect { target } => {
            let addr = resolve_device_addr(&adapter, &target).await?;
            let dev = adapter
                .device(addr)
                .map_err(|e| format!("Device lookup failed: {e}"))?;
            dev.disconnect()
                .await
                .map_err(|e| format!("Failed to disconnect {addr}: {e}"))?;
            println!("Disconnected from {addr}");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_avoids_duplicate_mac() {
        let addr: Address = "5C:9A:B0:E1:0C:6E".parse().unwrap();
        assert_eq!(
            display_name(addr, Some("5C-9A-B0-E1-0C-6E".to_string()), None),
            "Unnamed device"
        );
        assert_eq!(
            display_name(addr, Some("5c:9a:b0:e1:0c:6e".to_string()), None),
            "Unnamed device"
        );
        assert_eq!(
            display_name(
                addr,
                Some("5C-9A-B0-E1-0C-6E".to_string()),
                Some("W-915".to_string())
            ),
            "W-915"
        );
        assert_eq!(
            display_name(addr, Some("My Headphones".to_string()), None),
            "My Headphones"
        );
    }
}
