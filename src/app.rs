use crate::domains::audio::{self, AudioCommand, AudioEvent, AudioNodeInfo, AudioStateSnapshot};
use crate::domains::bluetooth::{
    self, AgentPrompt, AgentPromptKind, BtCommand, BtEvent, BtStateSnapshot,
};
use crate::domains::network::{self, NetCommand, NetEvent, NetItem, NetStateSnapshot};
use crate::domains::vpn::{self, VpnCommand, VpnEvent, VpnItem, VpnStateSnapshot};
use crate::ui;
use crossterm::event::{self, Event, KeyCode};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::io::{self, Stdout};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainTab {
    Bluetooth,
    Network,
    Vpn,
    Audio,
}

impl DomainTab {
    pub const ALL: [Self; 4] = [Self::Bluetooth, Self::Network, Self::Vpn, Self::Audio];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bluetooth => "󰂯 Bluetooth",
            Self::Network => "󰖩 Network",
            Self::Vpn => "󰌆 VPN",
            Self::Audio => "󰕾 Audio",
        }
    }
}

pub struct App {
    pub should_quit: bool,
    pub active_tab: DomainTab,
    pub bt_state: BtStateSnapshot,
    pub selected_index: usize,
    pub net_state: NetStateSnapshot,
    pub net_selected_index: usize,
    pub vpn_state: VpnStateSnapshot,
    pub vpn_selected_index: usize,
    pub audio_state: AudioStateSnapshot,
    pub audio_selected_index: usize,
    pub status_message: String,
    pub is_error: bool,
    pub active_prompt: Option<AgentPrompt>,
    pub wifi_password_prompt: Option<String>,
    pub prompt_input: String,
    bt_tx: mpsc::UnboundedSender<BtCommand>,
    bt_rx: mpsc::UnboundedReceiver<BtEvent>,
    net_tx: mpsc::UnboundedSender<NetCommand>,
    net_rx: mpsc::UnboundedReceiver<NetEvent>,
    vpn_tx: mpsc::UnboundedSender<VpnCommand>,
    vpn_rx: mpsc::UnboundedReceiver<VpnEvent>,
    audio_tx: mpsc::UnboundedSender<AudioCommand>,
    audio_rx: mpsc::UnboundedReceiver<AudioEvent>,
}

impl App {
    pub fn new() -> Self {
        let (bt_tx, bt_rx) = bluetooth::spawn_worker();
        let (net_tx, net_rx) = network::spawn_worker();
        let (vpn_tx, vpn_rx) = vpn::spawn_worker();
        let (audio_tx, audio_rx) = audio::spawn_worker();
        Self {
            should_quit: false,
            active_tab: DomainTab::Bluetooth,
            bt_state: BtStateSnapshot::default(),
            selected_index: 0,
            net_state: NetStateSnapshot::default(),
            net_selected_index: 0,
            vpn_state: VpnStateSnapshot::default(),
            vpn_selected_index: 0,
            audio_state: AudioStateSnapshot::default(),
            audio_selected_index: 0,
            status_message: "Initializing BlueZ...".to_string(),
            is_error: false,
            active_prompt: None,
            wifi_password_prompt: None,
            prompt_input: String::new(),
            bt_tx,
            bt_rx,
            net_tx,
            net_rx,
            vpn_tx,
            vpn_rx,
            audio_tx,
            audio_rx,
        }
    }

    pub fn next_tab(&mut self) {
        let idx = DomainTab::ALL
            .iter()
            .position(|&t| t == self.active_tab)
            .unwrap_or(0);
        self.active_tab = DomainTab::ALL[(idx + 1) % DomainTab::ALL.len()];
    }

    pub fn prev_tab(&mut self) {
        let idx = DomainTab::ALL
            .iter()
            .position(|&t| t == self.active_tab)
            .unwrap_or(0);
        let prev = (idx + DomainTab::ALL.len() - 1) % DomainTab::ALL.len();
        self.active_tab = DomainTab::ALL[prev];
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.bt_state.devices.len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let next = (self.selected_index as isize + delta).rem_euclid(len as isize);
        self.selected_index = next as usize;
    }

    fn selected_address(&self) -> Option<bluer::Address> {
        self.bt_state
            .devices
            .get(self.selected_index)
            .map(|d| d.address)
    }

    fn poll_bt_events(&mut self) {
        while let Ok(evt) = self.bt_rx.try_recv() {
            match evt {
                BtEvent::Snapshot(snap) => {
                    self.bt_state = snap;
                    if self.selected_index >= self.bt_state.devices.len() {
                        self.selected_index = self.bt_state.devices.len().saturating_sub(1);
                    }
                    if self.status_message == "Initializing BlueZ..." {
                        self.status_message = "Ready".to_string();
                        self.is_error = false;
                    }
                }
                BtEvent::Status(msg) => {
                    self.status_message = msg;
                    self.is_error = false;
                }
                BtEvent::Error(err) => {
                    self.status_message = err;
                    self.is_error = true;
                }
                BtEvent::AgentPrompt(prompt) => {
                    self.prompt_input.clear();
                    self.active_prompt = Some(prompt);
                }
                BtEvent::ClearAgentPrompt => {
                    self.active_prompt = None;
                    self.prompt_input.clear();
                }
            }
        }
    }

    fn poll_net_events(&mut self) {
        while let Ok(evt) = self.net_rx.try_recv() {
            match evt {
                NetEvent::Snapshot(snap) => {
                    let total = snap.devices.len() + snap.wifi_networks.len();
                    self.net_state = snap;
                    if self.net_selected_index >= total {
                        self.net_selected_index = total.saturating_sub(1);
                    }
                }
                NetEvent::Status(msg) => {
                    self.status_message = msg;
                    self.is_error = false;
                }
                NetEvent::Error(err) => {
                    self.status_message = err;
                    self.is_error = true;
                }
                NetEvent::PasswordPrompt { ssid } => {
                    self.prompt_input.clear();
                    self.wifi_password_prompt = Some(ssid);
                }
            }
        }
    }

    fn poll_vpn_events(&mut self) {
        while let Ok(evt) = self.vpn_rx.try_recv() {
            match evt {
                VpnEvent::Snapshot(snap) => {
                    let total = 1 + snap.peers.len();
                    self.vpn_state = snap;
                    if self.vpn_selected_index >= total {
                        self.vpn_selected_index = total.saturating_sub(1);
                    }
                }
                VpnEvent::Status(msg) => {
                    self.status_message = msg;
                    self.is_error = false;
                }
                VpnEvent::Error(err) => {
                    self.status_message = err;
                    self.is_error = true;
                }
            }
        }
    }

    fn move_vpn_selection(&mut self, delta: isize) {
        let len = 1 + self.vpn_state.peers.len();
        let next = (self.vpn_selected_index as isize + delta).rem_euclid(len as isize);
        self.vpn_selected_index = next as usize;
    }

    fn selected_vpn_item(&self) -> Option<VpnItem> {
        self.vpn_state
            .items()
            .into_iter()
            .nth(self.vpn_selected_index)
    }

    fn poll_audio_events(&mut self) {
        while let Ok(evt) = self.audio_rx.try_recv() {
            match evt {
                AudioEvent::Snapshot(snap) => {
                    let total = snap.sinks.len() + snap.sources.len();
                    self.audio_state = snap;
                    if self.audio_selected_index >= total {
                        self.audio_selected_index = total.saturating_sub(1);
                    }
                }
                AudioEvent::Status(msg) => {
                    self.status_message = msg;
                    self.is_error = false;
                }
                AudioEvent::Error(err) => {
                    self.status_message = err;
                    self.is_error = true;
                }
            }
        }
    }

    fn move_audio_selection(&mut self, delta: isize) {
        let len = self.audio_state.sinks.len() + self.audio_state.sources.len();
        if len == 0 {
            self.audio_selected_index = 0;
            return;
        }
        let next = (self.audio_selected_index as isize + delta).rem_euclid(len as isize);
        self.audio_selected_index = next as usize;
    }

    fn selected_audio_node(&self) -> Option<AudioNodeInfo> {
        self.audio_state
            .items()
            .into_iter()
            .nth(self.audio_selected_index)
    }

    fn move_net_selection(&mut self, delta: isize) {
        let len = self.net_state.devices.len() + self.net_state.wifi_networks.len();
        if len == 0 {
            self.net_selected_index = 0;
            return;
        }
        let next = (self.net_selected_index as isize + delta).rem_euclid(len as isize);
        self.net_selected_index = next as usize;
    }

    fn selected_net_item(&self) -> Option<NetItem> {
        self.net_state
            .items()
            .into_iter()
            .nth(self.net_selected_index)
    }

    fn handle_wifi_password_key(&mut self, code: KeyCode) {
        let Some(ssid) = self.wifi_password_prompt.take() else {
            return;
        };
        match code {
            KeyCode::Enter => {
                let password = std::mem::take(&mut self.prompt_input);
                let _ = self
                    .net_tx
                    .send(NetCommand::ConnectWithPassword { ssid, password });
            }
            KeyCode::Esc => {
                self.prompt_input.clear();
            }
            KeyCode::Backspace => {
                self.prompt_input.pop();
                self.wifi_password_prompt = Some(ssid);
            }
            KeyCode::Char(c) if self.prompt_input.len() < 128 => {
                self.prompt_input.push(c);
                self.wifi_password_prompt = Some(ssid);
            }
            _ => {
                self.wifi_password_prompt = Some(ssid);
            }
        }
    }

    fn clear_status(&mut self) {
        if self.is_error || self.status_message != "Ready" {
            self.is_error = false;
            self.status_message = "Ready".to_string();
        }
    }

    fn handle_prompt_key(&mut self, code: KeyCode) {
        let Some(mut prompt) = self.active_prompt.take() else {
            return;
        };

        match &mut prompt.kind {
            AgentPromptKind::ConfirmPasskey { .. } | AgentPromptKind::Authorize { .. } => {
                match code {
                    KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => match prompt.kind {
                        AgentPromptKind::ConfirmPasskey { respond, .. }
                        | AgentPromptKind::Authorize { respond } => {
                            let _ = respond.send(true);
                        }
                        _ => {}
                    },
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => match prompt.kind {
                        AgentPromptKind::ConfirmPasskey { respond, .. }
                        | AgentPromptKind::Authorize { respond } => {
                            let _ = respond.send(false);
                        }
                        _ => {}
                    },
                    _ => {
                        self.active_prompt = Some(prompt);
                    }
                }
            }
            AgentPromptKind::EnterPin { .. } => match code {
                KeyCode::Enter => {
                    if let AgentPromptKind::EnterPin { respond } = prompt.kind {
                        let pin = std::mem::take(&mut self.prompt_input);
                        let _ = respond.send(Some(pin));
                    }
                }
                KeyCode::Esc => {
                    self.prompt_input.clear();
                    if let AgentPromptKind::EnterPin { respond } = prompt.kind {
                        let _ = respond.send(None);
                    }
                }
                KeyCode::Backspace => {
                    self.prompt_input.pop();
                    self.active_prompt = Some(prompt);
                }
                KeyCode::Char(c) if self.prompt_input.len() < 16 => {
                    self.prompt_input.push(c);
                    self.active_prompt = Some(prompt);
                }
                _ => {
                    self.active_prompt = Some(prompt);
                }
            },
            AgentPromptKind::EnterPasskey { .. } => match code {
                KeyCode::Enter => {
                    if let Ok(passkey) = self.prompt_input.trim().parse::<u32>() {
                        self.prompt_input.clear();
                        if let AgentPromptKind::EnterPasskey { respond } = prompt.kind {
                            let _ = respond.send(Some(passkey));
                        }
                    } else {
                        self.active_prompt = Some(prompt);
                    }
                }
                KeyCode::Esc => {
                    self.prompt_input.clear();
                    if let AgentPromptKind::EnterPasskey { respond } = prompt.kind {
                        let _ = respond.send(None);
                    }
                }
                KeyCode::Backspace => {
                    self.prompt_input.pop();
                    self.active_prompt = Some(prompt);
                }
                KeyCode::Char(c) if c.is_ascii_digit() && self.prompt_input.len() < 6 => {
                    self.prompt_input.push(c);
                    self.active_prompt = Some(prompt);
                }
                _ => {
                    self.active_prompt = Some(prompt);
                }
            },
            AgentPromptKind::DisplayCode { .. } => {
                if !matches!(code, KeyCode::Enter | KeyCode::Esc) {
                    self.active_prompt = Some(prompt);
                }
            }
        }
    }

    fn handle_key(&mut self, code: KeyCode) {
        if self.active_prompt.is_some() {
            self.handle_prompt_key(code);
            return;
        }
        if self.wifi_password_prompt.is_some() {
            self.handle_wifi_password_key(code);
            return;
        }

        match code {
            KeyCode::Char('q') | KeyCode::Esc => {
                let _ = self.bt_tx.send(BtCommand::Shutdown);
                let _ = self.net_tx.send(NetCommand::Shutdown);
                let _ = self.vpn_tx.send(VpnCommand::Shutdown);
                let _ = self.audio_tx.send(AudioCommand::Shutdown);
                self.should_quit = true;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.clear_status();
                self.next_tab();
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.clear_status();
                self.prev_tab();
            }
            _ if self.active_tab == DomainTab::Bluetooth => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.clear_status();
                    self.move_selection(1);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.clear_status();
                    self.move_selection(-1);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some(addr) = self.selected_address() {
                        let _ = self.bt_tx.send(BtCommand::ToggleConnect(addr));
                    }
                }
                KeyCode::Char('s') => {
                    let _ = self.bt_tx.send(BtCommand::ToggleScan);
                }
                KeyCode::Char('p') => {
                    let _ = self.bt_tx.send(BtCommand::TogglePower);
                }
                KeyCode::Char('t') => {
                    if let Some(addr) = self.selected_address() {
                        let _ = self.bt_tx.send(BtCommand::ToggleTrust(addr));
                    }
                }
                KeyCode::Char('x') => {
                    if let Some(addr) = self.selected_address() {
                        let _ = self.bt_tx.send(BtCommand::Remove(addr));
                    }
                }
                _ => {}
            },
            _ if self.active_tab == DomainTab::Network => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.clear_status();
                    self.move_net_selection(1);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.clear_status();
                    self.move_net_selection(-1);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some(item) = self.selected_net_item() {
                        let _ = self.net_tx.send(NetCommand::ToggleConnect(item));
                    }
                }
                KeyCode::Char('s') => {
                    let _ = self.net_tx.send(NetCommand::ScanWifi);
                }
                KeyCode::Char('w') => {
                    let _ = self.net_tx.send(NetCommand::ToggleWifiRadio);
                }
                KeyCode::Char('f') => {
                    if let Some(NetItem::Wifi(net)) = self.selected_net_item() {
                        let _ = self.net_tx.send(NetCommand::ToggleFavorite(net.ssid));
                    }
                }
                KeyCode::Char('x') => {
                    if let Some(NetItem::Wifi(net)) = self.selected_net_item()
                        && net.saved
                    {
                        let _ = self.net_tx.send(NetCommand::ForgetWifi(net.ssid));
                    }
                }
                _ => {}
            },
            _ if self.active_tab == DomainTab::Vpn => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.clear_status();
                    self.move_vpn_selection(1);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.clear_status();
                    self.move_vpn_selection(-1);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let _ = self.vpn_tx.send(VpnCommand::TogglePower);
                }
                KeyCode::Char('e') => {
                    if let Some(VpnItem::Peer(peer)) = self.selected_vpn_item() {
                        let _ = self.vpn_tx.send(VpnCommand::ToggleExitNode(peer));
                    }
                }
                KeyCode::Char('p') => {
                    if let Some(VpnItem::Peer(peer)) = self.selected_vpn_item() {
                        let _ = self.vpn_tx.send(VpnCommand::PingPeer(peer.hostname));
                    }
                }
                _ => {}
            },
            _ if self.active_tab == DomainTab::Audio => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.clear_status();
                    self.move_audio_selection(1);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.clear_status();
                    self.move_audio_selection(-1);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some(node) = self.selected_audio_node() {
                        let _ = self.audio_tx.send(AudioCommand::SetDefault(node.id));
                    }
                }
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    if let Some(node) = self.selected_audio_node() {
                        let _ = self.audio_tx.send(AudioCommand::AdjustVolume {
                            id: node.id,
                            delta_pct: 5,
                        });
                    }
                }
                KeyCode::Char('-') | KeyCode::Char('_') => {
                    if let Some(node) = self.selected_audio_node() {
                        let _ = self.audio_tx.send(AudioCommand::AdjustVolume {
                            id: node.id,
                            delta_pct: -5,
                        });
                    }
                }
                KeyCode::Char('m') => {
                    if let Some(node) = self.selected_audio_node() {
                        let _ = self.audio_tx.send(AudioCommand::ToggleMute(node.id));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> io::Result<()> {
        while !self.should_quit {
            self.poll_bt_events();
            self.poll_net_events();
            self.poll_vpn_events();
            self.poll_audio_events();
            terminal.draw(|f| ui::draw(f, self))?;

            if event::poll(Duration::from_millis(80))?
                && let Event::Key(key) = event::read()?
            {
                self.handle_key(key.code);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tab_navigation_wraps() {
        let mut app = App::new();
        assert_eq!(app.active_tab, DomainTab::Bluetooth);
        app.prev_tab();
        assert_eq!(app.active_tab, DomainTab::Audio);
        app.next_tab();
        assert_eq!(app.active_tab, DomainTab::Bluetooth);
    }
}
