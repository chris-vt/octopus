use crate::cli::AudioAction;
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    Sink,
    Source,
}

#[derive(Debug, Clone)]
pub struct AudioNodeInfo {
    pub id: u32,
    pub name: String,
    pub kind: AudioKind,
    pub is_default: bool,
    pub volume: Option<u8>,
    pub muted: bool,
}

impl AudioNodeInfo {
    pub fn glyph(&self) -> &'static str {
        match self.kind {
            AudioKind::Sink => {
                if self.muted {
                    "󰖁"
                } else if self.is_default {
                    "󰕾"
                } else {
                    "󰖀"
                }
            }
            AudioKind::Source => {
                if self.muted {
                    "󰍭"
                } else {
                    "󰍬"
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AudioStateSnapshot {
    pub sinks: Vec<AudioNodeInfo>,
    pub sources: Vec<AudioNodeInfo>,
}

impl AudioStateSnapshot {
    pub fn items(&self) -> Vec<AudioNodeInfo> {
        let mut out = Vec::with_capacity(self.sinks.len() + self.sources.len());
        out.extend(self.sinks.iter().cloned());
        out.extend(self.sources.iter().cloned());
        out
    }

    pub fn default_sink(&self) -> Option<&AudioNodeInfo> {
        self.sinks.iter().find(|s| s.is_default)
    }
}

#[derive(Debug)]
pub enum AudioCommand {
    Refresh,
    SetDefault(u32),
    AdjustVolume { id: u32, delta_pct: i8 },
    ToggleMute(u32),
    Shutdown,
}

#[derive(Debug)]
pub enum AudioEvent {
    Snapshot(AudioStateSnapshot),
    Status(String),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    AudioSinks,
    AudioSources,
    AudioFilters,
}

fn parse_volume_and_mute(text: &str) -> (String, Option<u8>, bool) {
    let muted = text.contains("MUTED");
    let mut vol = None;

    if let Some(start) = text.rfind("[vol:") {
        let rest = &text[start + 5..];
        if let Some(end) = rest.find(']') {
            let inner = rest[..end].trim();
            let num_str = inner.split_whitespace().next().unwrap_or("");
            if let Ok(val) = num_str.parse::<f32>() {
                vol = Some((val * 100.0).round().clamp(0.0, 200.0) as u8);
            }
        }
    }

    let name_part = if let Some(idx) = text.rfind("[vol:") {
        &text[..idx]
    } else {
        text
    };

    (name_part.trim().to_string(), vol, muted)
}

fn parse_node_line(line: &str, kind: AudioKind) -> Option<AudioNodeInfo> {
    let trimmed = line
        .trim_start_matches(['│', '├', '└', '─', ' '])
        .trim_end();
    if trimmed.is_empty() {
        return None;
    }

    let (is_default, after_star) = if let Some(rest) = trimmed.strip_prefix('*') {
        (true, rest.trim_start())
    } else {
        (false, trimmed)
    };

    let dot_idx = after_star.find('.')?;
    let id = after_star[..dot_idx].trim().parse::<u32>().ok()?;
    let rest = after_star[dot_idx + 1..].trim();
    let (name, volume, muted) = parse_volume_and_mute(rest);

    Some(AudioNodeInfo {
        id,
        name,
        kind,
        is_default,
        volume,
        muted,
    })
}

fn parse_wpctl_status(raw: &str) -> AudioStateSnapshot {
    let mut in_audio = false;
    let mut section = Section::None;
    let mut sinks = Vec::new();
    let mut sources = Vec::new();

    for line in raw.lines() {
        let top = line.trim();
        if top == "Audio" {
            in_audio = true;
            section = Section::None;
            continue;
        }
        if matches!(top, "Video" | "Settings") {
            in_audio = false;
            section = Section::None;
            continue;
        }
        if !in_audio {
            continue;
        }

        let cleaned = line.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if cleaned == "Sinks:" {
            section = Section::AudioSinks;
            continue;
        }
        if cleaned == "Sources:" {
            section = Section::AudioSources;
            continue;
        }
        if cleaned == "Filters:" {
            section = Section::AudioFilters;
            continue;
        }
        if matches!(cleaned, "Devices:" | "Streams:") {
            section = Section::None;
            continue;
        }

        match section {
            Section::AudioSinks => {
                if let Some(node) = parse_node_line(line, AudioKind::Sink) {
                    sinks.push(node);
                }
            }
            Section::AudioSources => {
                if let Some(node) = parse_node_line(line, AudioKind::Source) {
                    sources.push(node);
                }
            }
            Section::AudioFilters => {
                if line.contains("[Audio/Source]")
                    && let Some(mut node) = parse_node_line(line, AudioKind::Source)
                {
                    if let Some(stripped) = node.name.strip_suffix("[Audio/Source]") {
                        node.name = stripped.trim().to_string();
                    }
                    sources.push(node);
                }
            }
            Section::None => {}
        }
    }

    AudioStateSnapshot { sinks, sources }
}

async fn run_wpctl(args: &[&str]) -> Result<String, String> {
    let output = Command::new("wpctl")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("Failed to run wpctl: {e}"))?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        Err(if msg.is_empty() {
            format!("wpctl exited with {}", output.status)
        } else {
            msg
        })
    }
}

async fn read_node_volume(id: u32) -> (Option<u8>, bool) {
    let id_str = id.to_string();
    let Ok(out) = run_wpctl(&["get-volume", &id_str]).await else {
        return (None, false);
    };
    let muted = out.contains("[MUTED]");
    let vol = out
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<f32>().ok())
        .map(|v| (v * 100.0).round().clamp(0.0, 200.0) as u8);
    (vol, muted)
}

pub async fn fetch_snapshot() -> Result<AudioStateSnapshot, String> {
    let raw = run_wpctl(&["status"]).await?;
    let mut snap = parse_wpctl_status(&raw);
    for src in &mut snap.sources {
        if src.volume.is_none() {
            let (vol, muted) = read_node_volume(src.id).await;
            src.volume = vol;
            src.muted = muted;
        }
    }
    Ok(snap)
}

pub fn spawn_worker() -> (
    mpsc::UnboundedSender<AudioCommand>,
    mpsc::UnboundedReceiver<AudioEvent>,
) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<AudioCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<AudioEvent>();
    let refresh_tx = cmd_tx.clone();

    tokio::spawn(async move {
        match fetch_snapshot().await {
            Ok(snap) => {
                let _ = evt_tx.send(AudioEvent::Snapshot(snap));
            }
            Err(e) => {
                let _ = evt_tx.send(AudioEvent::Error(e));
            }
        }

        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if let Ok(snap) = fetch_snapshot().await {
                        let _ = evt_tx.send(AudioEvent::Snapshot(snap));
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        AudioCommand::Shutdown => break,
                        AudioCommand::Refresh => {
                            match fetch_snapshot().await {
                                Ok(snap) => { let _ = evt_tx.send(AudioEvent::Snapshot(snap)); }
                                Err(e) => { let _ = evt_tx.send(AudioEvent::Error(e)); }
                            }
                        }
                        AudioCommand::SetDefault(id) => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let id_str = id.to_string();
                                match run_wpctl(&["set-default", &id_str]).await {
                                    Ok(_) => {
                                        let _ = evt_tx.send(AudioEvent::Status(format!("Default audio set to #{id}")));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(AudioEvent::Error(format!("Set default failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(AudioCommand::Refresh);
                            });
                        }
                        AudioCommand::AdjustVolume { id, delta_pct } => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let id_str = id.to_string();
                                let arg = if delta_pct >= 0 {
                                    format!("{delta_pct}%+")
                                } else {
                                    format!("{}%-", delta_pct.unsigned_abs())
                                };
                                match run_wpctl(&["set-volume", "-l", "1.0", &id_str, &arg]).await {
                                    Ok(_) => {
                                        let (vol, _) = read_node_volume(id).await;
                                        let msg = vol
                                            .map(|v| format!("Volume #{id}: {v}%"))
                                            .unwrap_or_else(|| format!("Updated volume for #{id}"));
                                        let _ = evt_tx.send(AudioEvent::Status(msg));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(AudioEvent::Error(format!("Volume failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(AudioCommand::Refresh);
                            });
                        }
                        AudioCommand::ToggleMute(id) => {
                            let evt_tx = evt_tx.clone();
                            let refresh_tx = refresh_tx.clone();
                            tokio::spawn(async move {
                                let id_str = id.to_string();
                                match run_wpctl(&["set-mute", &id_str, "toggle"]).await {
                                    Ok(_) => {
                                        let (_, muted) = read_node_volume(id).await;
                                        let state = if muted { "Muted" } else { "Unmuted" };
                                        let _ = evt_tx.send(AudioEvent::Status(format!("{state} #{id}")));
                                    }
                                    Err(e) => {
                                        let _ = evt_tx.send(AudioEvent::Error(format!("Mute failed: {e}")));
                                    }
                                }
                                let _ = refresh_tx.send(AudioCommand::Refresh);
                            });
                        }
                    }
                }
            }
        }
    });

    (cmd_tx, evt_rx)
}

fn resolve_node_id(snap: &AudioStateSnapshot, target: &str) -> Result<u32, String> {
    if let Ok(id) = target.parse::<u32>() {
        return Ok(id);
    }
    let needle = target.to_lowercase();
    snap.items()
        .into_iter()
        .find(|n| n.name.to_lowercase().contains(&needle))
        .map(|n| n.id)
        .ok_or_else(|| format!("No audio device matching '{target}'"))
}

pub async fn handle_cli(action: Option<AudioAction>) -> Result<(), String> {
    let snap = fetch_snapshot().await?;

    match action.unwrap_or(AudioAction::Status) {
        AudioAction::Status => {
            let sink_str = snap
                .default_sink()
                .map(|s| {
                    let v = s.volume.map(|p| format!("{p}%")).unwrap_or_default();
                    let m = if s.muted { " [MUTED]" } else { "" };
                    format!("{} ({}{})", s.name, v, m)
                })
                .unwrap_or_else(|| "none".to_string());
            println!(
                "Default Sink: {} | Sinks: {} | Sources: {}",
                sink_str,
                snap.sinks.len(),
                snap.sources.len()
            );
        }
        AudioAction::List => {
            println!("Sinks:");
            for s in &snap.sinks {
                let mark = if s.is_default { "*" } else { " " };
                let vol = s
                    .volume
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "-".to_string());
                let mute = if s.muted { " [MUTED]" } else { "" };
                println!("{} {:>3}. {}  [{}]{}", mark, s.id, s.name, vol, mute);
            }
            println!("Sources:");
            for s in &snap.sources {
                let mark = if s.is_default { "*" } else { " " };
                let vol = s
                    .volume
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "-".to_string());
                let mute = if s.muted { " [MUTED]" } else { "" };
                println!("{} {:>3}. {}  [{}]{}", mark, s.id, s.name, vol, mute);
            }
        }
        AudioAction::Default { target } => {
            let id = resolve_node_id(&snap, &target)?;
            let id_str = id.to_string();
            run_wpctl(&["set-default", &id_str]).await?;
            println!("Default audio set to #{id}");
        }
        AudioAction::Volume { target, level } => {
            let id = resolve_node_id(&snap, &target)?;
            let id_str = id.to_string();
            run_wpctl(&["set-volume", "-l", "1.0", &id_str, &level]).await?;
            println!("Set volume for #{id} to {level}");
        }
        AudioAction::Mute { target } => {
            let id = resolve_node_id(&snap, &target)?;
            let id_str = id.to_string();
            run_wpctl(&["set-mute", &id_str, "toggle"]).await?;
            println!("Toggled mute for #{id}");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wpctl_status_extracts_sinks_and_sources() {
        let raw = "\
Audio
 ├─ Devices:
 │      45. USB Audio and HID                   [alsa]
 │
 ├─ Sinks:
 │      53. USB Audio and HID Analog Stereo     [vol: 0.70 MUTED]
 │  *   64. W-915                               [vol: 0.57]
 │
 ├─ Sources:
 │      54. USB Audio and HID Mono              [vol: 1.00]
 │
 ├─ Filters:
 │  *   79. bluez_input.08:B5:D0:B1:CB:9B                                [Audio/Source]
 │
 └─ Streams:

Video
 ├─ Sinks:
";
        let snap = parse_wpctl_status(raw);
        assert_eq!(snap.sinks.len(), 2);
        assert_eq!(snap.sinks[0].id, 53);
        assert_eq!(snap.sinks[0].volume, Some(70));
        assert!(snap.sinks[0].muted);
        assert!(!snap.sinks[0].is_default);
        assert_eq!(snap.sinks[1].id, 64);
        assert_eq!(snap.sinks[1].name, "W-915");
        assert_eq!(snap.sinks[1].volume, Some(57));
        assert!(snap.sinks[1].is_default);

        assert_eq!(snap.sources.len(), 2);
        assert_eq!(snap.sources[0].id, 54);
        assert_eq!(snap.sources[1].id, 79);
        assert!(snap.sources[1].is_default);
        assert_eq!(snap.sources[1].name, "bluez_input.08:B5:D0:B1:CB:9B");
    }
}
