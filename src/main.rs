mod app;
mod cli;
mod domains;
mod ui;

use clap::Parser;
use cli::{Cli, Command};
use crossterm::{
    ExecutableCommand,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::io::{self, stdout};

#[tokio::main]
async fn main() -> io::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Bt { action }) => {
            if let Err(e) = domains::bluetooth::handle_cli(action).await {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
            Ok(())
        }
        Some(Command::Net { action }) => {
            if let Err(e) = domains::network::handle_cli(action).await {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
            Ok(())
        }
        Some(Command::Vpn { action }) => {
            if let Err(e) = domains::vpn::handle_cli(action).await {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
            Ok(())
        }
        Some(Command::Audio { action }) => {
            if let Err(e) = domains::audio::handle_cli(action).await {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
            Ok(())
        }
        None => run_tui(),
    }
}

fn run_tui() -> io::Result<()> {
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    let mut app = app::App::new();
    let res = app.run(&mut terminal);

    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    res
}
