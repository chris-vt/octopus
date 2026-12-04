use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manage Bluetooth devices
    Bt {
        #[command(subcommand)]
        action: Option<BtAction>,
    },
    /// Manage Ethernet and Wi-Fi connections
    Net {
        #[command(subcommand)]
        action: Option<NetAction>,
    },
    /// Manage Tailscale VPN
    Vpn {
        #[command(subcommand)]
        action: Option<VpnAction>,
    },
    /// Manage PipeWire / WirePlumber audio devices
    Audio {
        #[command(subcommand)]
        action: Option<AudioAction>,
    },
}

#[derive(Subcommand, Debug)]
pub enum BtAction {
    /// Show Bluetooth adapter status
    Status,
    /// List known Bluetooth devices
    List,
    /// Turn the Bluetooth adapter on or off
    Power {
        #[arg(value_enum)]
        state: PowerState,
    },
    /// Connect to a Bluetooth device by MAC address or name
    Connect { target: String },
    /// Disconnect from a Bluetooth device by MAC address or name
    Disconnect { target: String },
}

#[derive(Subcommand, Debug)]
pub enum NetAction {
    /// Show network interfaces and Wi-Fi status
    Status,
    /// List physical network interfaces and Wi-Fi networks
    List,
    /// Turn the Wi-Fi radio on or off
    Wifi {
        #[arg(value_enum)]
        state: PowerState,
    },
    /// Connect to a Wi-Fi SSID or network interface
    Connect { target: String },
    /// Disconnect a network interface or active connection
    Disconnect { target: String },
}

#[derive(Subcommand, Debug)]
pub enum VpnAction {
    /// Show Tailscale status
    Status,
    /// List Tailscale peers
    List,
    /// Bring Tailscale up
    Up,
    /// Bring Tailscale down
    Down,
    /// Ping a Tailscale peer
    Ping { target: String },
}

#[derive(Subcommand, Debug)]
pub enum AudioAction {
    /// Show default audio sink and source status
    Status,
    /// List audio sinks and sources
    List,
    /// Set default sink or source by ID or name
    Default { target: String },
    /// Set volume for a sink or source (e.g. 50%, 5%+, 5%-)
    Volume { target: String, level: String },
    /// Toggle mute for a sink or source
    Mute { target: String },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum PowerState {
    On,
    Off,
}
