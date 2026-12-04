use crate::app::{App, DomainTab};
use crate::domains::bluetooth::{AgentPrompt, AgentPromptKind};
use crate::domains::network::NetKind;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs},
};

pub fn draw(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(2),
        ])
        .split(f.area());

    let titles: Vec<Line> = DomainTab::ALL
        .iter()
        .map(|tab| Line::from(Span::raw(tab.label())))
        .collect();

    let selected_tab = DomainTab::ALL
        .iter()
        .position(|&t| t == app.active_tab)
        .unwrap_or(0);

    let title = match app.active_tab {
        DomainTab::Bluetooth => {
            let power_badge = if app.bt_state.powered { "ON" } else { "OFF" };
            let scan_badge = if app.bt_state.discovering {
                " | SCANNING"
            } else {
                ""
            };
            format!(" octopus [{power_badge}{scan_badge}] ")
        }
        DomainTab::Network => {
            let wifi_badge = if app.net_state.wifi_enabled {
                "Wi-Fi ON"
            } else {
                "Wi-Fi OFF"
            };
            let scan_badge = if app.net_state.scanning {
                " | SCANNING"
            } else {
                ""
            };
            format!(" octopus [{wifi_badge}{scan_badge}] ")
        }
        DomainTab::Vpn => {
            let ts_badge = if app.vpn_state.running {
                "Tailscale ON"
            } else {
                "Tailscale OFF"
            };
            let exit_badge = app
                .vpn_state
                .active_exit_node
                .as_deref()
                .map(|e| format!(" | Exit: {e}"))
                .unwrap_or_default();
            format!(" octopus [{ts_badge}{exit_badge}] ")
        }
        DomainTab::Audio => {
            if let Some(sink) = app.audio_state.default_sink() {
                let vol = sink.volume.map(|v| format!(" · {v}%")).unwrap_or_default();
                let mute = if sink.muted { " · MUTED" } else { "" };
                format!(" octopus [{}{}{}] ", sink.name, vol, mute)
            } else {
                " octopus [Audio] ".to_string()
            }
        }
    };

    let tabs = Tabs::new(titles)
        .block(Block::default().borders(Borders::ALL).title(title))
        .select(selected_tab)
        .style(Style::default().fg(Color::DarkGray))
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );

    f.render_widget(tabs, chunks[0]);

    match app.active_tab {
        DomainTab::Bluetooth => draw_bluetooth(f, app, chunks[1]),
        DomainTab::Network => draw_network(f, app, chunks[1]),
        DomainTab::Vpn => draw_vpn(f, app, chunks[1]),
        DomainTab::Audio => draw_audio(f, app, chunks[1]),
    }

    let status_style = if app.is_error {
        Style::default().fg(Color::Red)
    } else {
        Style::default().fg(Color::Green)
    };

    let help_line = match app.active_tab {
        DomainTab::Bluetooth => {
            " j/k: move  Enter: connect/disconnect  s: scan  p: power On/Off  t: trust  x: forget  h/l: tabs  q: quit"
        }
        DomainTab::Network => {
            " j/k: move  Enter: connect/disconnect  s: scan  w: Wi-Fi on/off  f: favorite  x: forget  h/l: tabs  q: quit"
        }
        DomainTab::Vpn => {
            " j/k: move  Enter: node up/down  e: exit node  p: ping  h/l: tabs  q: quit"
        }
        DomainTab::Audio => {
            " j/k: move  Enter: set default  +/-: volume  m: mute  h/l: tabs  q: quit"
        }
    };

    let footer = Paragraph::new(vec![
        Line::from(Span::styled(
            format!(" {}", app.status_message),
            status_style,
        )),
        Line::from(Span::styled(
            help_line,
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    f.render_widget(footer, chunks[2]);

    if let Some(prompt) = &app.active_prompt {
        draw_agent_modal(f, app, prompt);
    } else if let Some(ssid) = &app.wifi_password_prompt {
        draw_wifi_password_modal(f, app, ssid);
    }
}

fn draw_bluetooth(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let block = Block::default().borders(Borders::ALL);

    if app.bt_state.devices.is_empty() {
        let msg = if app.bt_state.powered {
            "No devices found. Press 's' to scan."
        } else {
            "Bluetooth is powered off. Press 'p' to turn on."
        };
        let empty = Paragraph::new(format!("\n  {msg}"))
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        f.render_widget(empty, area);
        return;
    }

    let items: Vec<ListItem> = app
        .bt_state
        .devices
        .iter()
        .map(|dev| {
            let mut meta = Vec::new();
            if dev.connected {
                meta.push("connected".to_string());
            } else if dev.paired {
                meta.push("paired".to_string());
            }
            if dev.trusted {
                meta.push("trusted".to_string());
            }
            if let Some(bat) = dev.battery {
                meta.push(format!("{bat}%"));
            }
            if let Some(rssi) = dev.rssi {
                meta.push(format!("{rssi}dBm"));
            }

            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!("  [{}]", meta.join(" · "))
            };

            let line = format!("{} {}  ({}){}", dev.glyph(), dev.name, dev.address, suffix);

            let style = if dev.connected {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else if dev.paired {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(Color::DarkGray)
            };

            ListItem::new(line).style(style)
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_index));

    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(50, 50, 55))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    f.render_stateful_widget(list, area, &mut state);
}

fn draw_network(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let block = Block::default().borders(Borders::ALL);
    let dev_count = app.net_state.devices.len();
    let wifi_count = app.net_state.wifi_networks.len();

    if dev_count == 0 && wifi_count == 0 {
        let empty = Paragraph::new("\n  No network interfaces found.")
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        f.render_widget(empty, area);
        return;
    }

    let header_style = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);

    let mut items: Vec<ListItem> = Vec::new();
    let mut selectable_rows: Vec<usize> = Vec::with_capacity(dev_count + wifi_count);

    if dev_count > 0 {
        items.push(ListItem::new("  ── Interfaces ──").style(header_style));
        for dev in &app.net_state.devices {
            selectable_rows.push(items.len());
            let kind = match dev.kind {
                NetKind::Ethernet => "ethernet",
                NetKind::Wifi => "wifi",
            };
            let mut meta = vec![kind.to_string(), dev.state.clone()];
            if let Some(conn) = &dev.connection {
                meta.push(conn.clone());
            }
            if let Some(ip) = &dev.ip4_address {
                meta.push(ip.clone());
            }
            if let Some(gw) = &dev.ip4_gateway {
                meta.push(format!("gw {gw}"));
            }
            let line = format!("{} {}  [{}]", dev.glyph(), dev.device, meta.join(" · "));
            let style = if dev.is_connected() {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            items.push(ListItem::new(line).style(style));
        }
    }

    if wifi_count > 0 {
        if dev_count > 0 {
            items.push(ListItem::new(""));
        }
        items.push(ListItem::new("  ── Wi-Fi Networks ──").style(header_style));
        for net in &app.net_state.wifi_networks {
            selectable_rows.push(items.len());
            let mut meta = vec![format!("{}%", net.signal)];
            if !net.security.is_empty() && net.security != "--" {
                meta.push(net.security.clone());
            }
            if net.in_use {
                meta.push("connected".to_string());
            } else if net.saved {
                meta.push("saved".to_string());
            }
            if net.favorite {
                meta.push("favorite".to_string());
            }
            let star = if net.favorite { "★ " } else { "" };
            let line = format!(
                "{} {}{}  [{}]",
                net.glyph(),
                star,
                net.ssid,
                meta.join(" · ")
            );
            let style = if net.in_use {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else if net.favorite {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else if net.saved {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            items.push(ListItem::new(line).style(style));
        }
    }

    let mut state = ListState::default();
    let visual_idx = selectable_rows.get(app.net_selected_index).copied();
    state.select(visual_idx);

    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(50, 50, 55))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    f.render_stateful_widget(list, area, &mut state);
}

fn draw_wifi_password_modal(f: &mut Frame, app: &App, ssid: &str) {
    let area = centered_rect(60, 8, f.area());
    f.render_widget(Clear, area);

    let masked: String = "•".repeat(app.prompt_input.chars().count());
    let content = vec![
        Line::from(format!("Network: {ssid}")),
        Line::from(""),
        Line::from(format!("Password: {masked}_")),
        Line::from(""),
        Line::from(Span::styled(
            "[Enter] Connect   [Esc] Cancel",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let modal = Paragraph::new(content).alignment(Alignment::Center).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" Wi-Fi Authentication "),
    );
    f.render_widget(modal, area);
}

fn draw_vpn(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let block = Block::default().borders(Borders::ALL);
    let header_style = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);

    let mut items: Vec<ListItem> = Vec::new();
    let mut selectable_rows: Vec<usize> = Vec::with_capacity(1 + app.vpn_state.peers.len());

    items.push(ListItem::new("  ── Tailscale ──").style(header_style));
    selectable_rows.push(items.len());
    let self_ip = app.vpn_state.self_ip4.as_deref().unwrap_or("-");
    let self_host = if app.vpn_state.self_hostname.is_empty() {
        "localhost"
    } else {
        &app.vpn_state.self_hostname
    };
    let mut self_meta = vec![app.vpn_state.backend_state.clone(), self_ip.to_string()];
    if let Some(exit) = &app.vpn_state.active_exit_node {
        self_meta.push(format!("exit {exit}"));
    }
    let self_glyph = if app.vpn_state.running {
        "󰌆"
    } else {
        "󰌊"
    };
    let self_line = format!("{self_glyph} {self_host}  [{}]", self_meta.join(" · "));
    let self_style = if app.vpn_state.running {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    items.push(ListItem::new(self_line).style(self_style));

    if !app.vpn_state.peers.is_empty() {
        items.push(ListItem::new(""));
        items.push(ListItem::new("  ── Tailnet Peers ──").style(header_style));
        for peer in &app.vpn_state.peers {
            selectable_rows.push(items.len());
            let mut meta = vec![peer.os.clone()];
            if let Some(ip) = &peer.ip4 {
                meta.push(ip.clone());
            }
            meta.push(if peer.online { "online" } else { "offline" }.to_string());
            if let Some(kind) = &peer.connection_kind {
                meta.push(kind.clone());
            }
            if peer.active_exit_node {
                meta.push("active exit".to_string());
            } else if peer.exit_node_option {
                meta.push("exit option".to_string());
            }
            let line = format!("{} {}  [{}]", peer.glyph(), peer.hostname, meta.join(" · "));
            let style = if peer.active_exit_node {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else if peer.online {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            items.push(ListItem::new(line).style(style));
        }
    }

    let mut state = ListState::default();
    let visual_idx = selectable_rows.get(app.vpn_selected_index).copied();
    state.select(visual_idx);

    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(50, 50, 55))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    f.render_stateful_widget(list, area, &mut state);
}

fn draw_audio(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let block = Block::default().borders(Borders::ALL);
    let sink_count = app.audio_state.sinks.len();
    let source_count = app.audio_state.sources.len();

    if sink_count == 0 && source_count == 0 {
        let empty = Paragraph::new("\n  No audio devices found.")
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        f.render_widget(empty, area);
        return;
    }

    let header_style = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);

    let mut items: Vec<ListItem> = Vec::new();
    let mut selectable_rows: Vec<usize> = Vec::with_capacity(sink_count + source_count);

    let push_section = |title: &str,
                        nodes: &[crate::domains::audio::AudioNodeInfo],
                        items: &mut Vec<ListItem>,
                        selectable_rows: &mut Vec<usize>| {
        items.push(ListItem::new(title.to_string()).style(header_style));
        for node in nodes {
            selectable_rows.push(items.len());
            let mut meta = Vec::new();
            if let Some(vol) = node.volume {
                meta.push(format!("{vol}%"));
            }
            if node.muted {
                meta.push("MUTED".to_string());
            }
            if node.is_default {
                meta.push("default".to_string());
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!("  [{}]", meta.join(" · "))
            };
            let line = format!("{} {}{}", node.glyph(), node.name, suffix);
            let style = if node.muted {
                Style::default().fg(Color::Red)
            } else if node.is_default {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            items.push(ListItem::new(line).style(style));
        }
    };

    if sink_count > 0 {
        push_section(
            "  ── Outputs (Sinks) ──",
            &app.audio_state.sinks,
            &mut items,
            &mut selectable_rows,
        );
    }

    if source_count > 0 {
        if sink_count > 0 {
            items.push(ListItem::new(""));
        }
        push_section(
            "  ── Inputs (Sources) ──",
            &app.audio_state.sources,
            &mut items,
            &mut selectable_rows,
        );
    }

    let mut state = ListState::default();
    let visual_idx = selectable_rows.get(app.audio_selected_index).copied();
    state.select(visual_idx);

    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(50, 50, 55))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    f.render_stateful_widget(list, area, &mut state);
}

fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(height),
            Constraint::Fill(1),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

fn draw_agent_modal(f: &mut Frame, app: &App, prompt: &AgentPrompt) {
    let area = centered_rect(60, 8, f.area());
    f.render_widget(Clear, area);

    let device_label = app
        .bt_state
        .devices
        .iter()
        .find(|d| d.address == prompt.device)
        .map(|d| format!("{} ({})", d.name, d.address))
        .unwrap_or_else(|| prompt.device.to_string());

    let (lines, hint) = match &prompt.kind {
        AgentPromptKind::ConfirmPasskey { passkey, .. } => (
            vec![
                Line::from(format!("Device: {device_label}")),
                Line::from(""),
                Line::from(Span::styled(
                    format!("Confirm passkey: {passkey:06}"),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
            ],
            "[y / Enter] Accept   [n / Esc] Reject",
        ),
        AgentPromptKind::Authorize { .. } => (
            vec![
                Line::from(format!("Device: {device_label}")),
                Line::from(""),
                Line::from("Authorize incoming pairing/connection?"),
            ],
            "[y / Enter] Accept   [n / Esc] Reject",
        ),
        AgentPromptKind::EnterPin { .. } => (
            vec![
                Line::from(format!("Device: {device_label}")),
                Line::from(""),
                Line::from(format!("Enter PIN: {}_", app.prompt_input)),
            ],
            "[Enter] Submit   [Esc] Cancel",
        ),
        AgentPromptKind::EnterPasskey { .. } => (
            vec![
                Line::from(format!("Device: {device_label}")),
                Line::from(""),
                Line::from(format!("Enter 6-digit passkey: {}_", app.prompt_input)),
            ],
            "[Enter] Submit   [Esc] Cancel",
        ),
        AgentPromptKind::DisplayCode { code } => (
            vec![
                Line::from(format!("Device: {device_label}")),
                Line::from(""),
                Line::from(Span::styled(
                    format!("Type on device: {code}"),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
            ],
            "[Enter / Esc] Dismiss",
        ),
    };

    let mut content = lines;
    content.push(Line::from(""));
    content.push(Line::from(Span::styled(
        hint,
        Style::default().fg(Color::DarkGray),
    )));

    let modal = Paragraph::new(content).alignment(Alignment::Center).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" Bluetooth Pairing "),
    );
    f.render_widget(modal, area);
}
