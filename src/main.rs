//! Binary entry point: `lmu-larptimes [server|overlay|all]` (no argument
//! = `all`).
//!
//! `all` starts the axum web dashboard ([`lmu_larptimes::web::run_server`]
//! on a multi-thread tokio runtime, blocking until Ctrl+C for a clean exit
//! 0), spawns the egui overlay thread and opens the dashboard in the
//! default browser (Windows: `cmd /C start`). Configuration comes from
//! `config/default.toml` (built-in defaults when the file is missing, so a
//! first run never fails).
//!
//! ## Sibling API drift (Wave 3, task I — see the wave report)
//!
//! The web layer landed against the contract (`WebConfig` + async
//! `run_server`) and is wired here. The overlay layer is still the
//! committed stub at this point — [`spawn_overlay`] is the designated
//! restore site and currently surfaces a precise stderr notice instead of
//! referencing a phantom symbol, keeping `cargo check` green.

use std::process::ExitCode;

#[cfg(windows)]
use std::process::Command;

use lmu_larptimes::config::Config;
use lmu_larptimes::error::{AppError, AppResult};
use lmu_larptimes::web::{run_server, WebConfig};

/// Usage line shown on argument errors.
pub const USAGE: &str = "usage: lmu-larptimes [server|overlay|all]";

/// Requested startup mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subcommand {
    /// Web dashboard only.
    Server,
    /// egui overlay only.
    Overlay,
    /// Dashboard + overlay + browser (default).
    All,
}

impl Subcommand {
    /// Canonical name for logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Subcommand::Server => "server",
            Subcommand::Overlay => "overlay",
            Subcommand::All => "all",
        }
    }
}

/// Parsed command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cli {
    /// Requested startup mode (default [`Subcommand::All`]).
    pub subcommand: Subcommand,
}

impl Cli {
    /// Parses arguments without `argv[0]`. No argument means `all`.
    pub fn parse(args: &[String]) -> AppResult<Cli> {
        let subcommand = match args {
            [] => Subcommand::All,
            [one] => match one.as_str() {
                "server" => Subcommand::Server,
                "overlay" => Subcommand::Overlay,
                "all" => Subcommand::All,
                "-h" | "--help" => Subcommand::All,
                other => {
                    return Err(AppError::config(format!(
                        "unknown argument '{other}'; {USAGE}"
                    )))
                }
            },
            _ => {
                return Err(AppError::config(format!(
                    "expected at most one argument; {USAGE}"
                )))
            }
        };
        Ok(Cli { subcommand })
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("lmu-larptimes: {error}");
            return ExitCode::from(2);
        }
    };
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("config error: {error}; continuing with built-in defaults");
            Config::default()
        }
    };
    match run(&config, cli.subcommand) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(1)
        }
    }
}

/// Starts the requested components and returns the process exit code.
fn run(config: &Config, subcommand: Subcommand) -> AppResult<ExitCode> {
    println!(
        "lmu-larptimes {} — dashboard http://{}, store {}",
        subcommand.as_str(),
        config.server.bind_addr,
        config.server.db_path.display()
    );

    let mut overlay_thread = None;
    if matches!(subcommand, Subcommand::Overlay | Subcommand::All) {
        overlay_thread = Some(spawn_overlay(config)?);
    }
    if matches!(subcommand, Subcommand::Server | Subcommand::All) {
        start_server(config)?;
    }
    if subcommand == Subcommand::All {
        open_dashboard(&dashboard_url(config))?;
    }

    // Shutdown: `run_server` blocks until its graceful shutdown (Ctrl+C /
    // SIGTERM) resolves, so a dashboard run ends cleanly with exit code 0.
    // The overlay thread is joined below once it returns.
    if let Some(handle) = overlay_thread {
        let _ = handle.join();
    }
    Ok(ExitCode::SUCCESS)
}

/// Dashboard URL for the configured bind address.
fn dashboard_url(config: &Config) -> String {
    format!("http://{}", config.server.bind_addr)
}

/// Opens `url` in the default browser (Windows: `cmd /C start <url>`).
fn open_dashboard(url: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        let status = Command::new("cmd").args(["/C", "start", url]).status()?;
        if !status.success() {
            return Err(AppError::config(format!(
                "browser launch failed with {status}; dashboard stays at {url}"
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(AppError::config(format!(
            "browser auto-open is Windows-only in this build; dashboard at {url}"
        )))
    }
}

/// Starts the web dashboard: drives [`run_server`] on a multi-thread
/// tokio runtime until its graceful shutdown (Ctrl+C) resolves.
fn start_server(config: &Config) -> AppResult<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| AppError::config(format!("tokio runtime: {error}")))?;
    runtime.block_on(run_server(WebConfig {
        bind_addr: config.server.bind_addr,
        db_path: config.server.db_path.clone(),
    }))
}

/// Spawns the overlay thread.
///
/// CONTRACT (restore here when src/overlay lands): the thread body becomes
/// `crate::overlay::run_overlay(crate::overlay::OverlayConfig::synthetic_default())`,
/// mapped to `AppError` on failure. Until then the stub layer means there
/// is nothing to draw.
fn spawn_overlay(_config: &Config) -> AppResult<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("overlay".to_string())
        .spawn(|| {
            eprintln!(
                "overlay: src/overlay is a stub at this commit \
                 (run_overlay not present); overlay not started"
            );
        })
        .map_err(AppError::Io)
}

// ---------------------------------------------------------------------------
// Tests (argument parsing contract)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    /// No argument defaults to `all` (first-run contract).
    #[test]
    fn parse_default_is_all() {
        assert_eq!(Cli::parse(&[]).unwrap().subcommand, Subcommand::All);
    }

    /// `server` selects the dashboard-only mode.
    #[test]
    fn parse_server() {
        assert_eq!(
            Cli::parse(&args(&["server"])).unwrap().subcommand,
            Subcommand::Server
        );
    }

    /// `overlay` selects the overlay-only mode.
    #[test]
    fn parse_overlay() {
        assert_eq!(
            Cli::parse(&args(&["overlay"])).unwrap().subcommand,
            Subcommand::Overlay
        );
    }

    /// `all` is accepted explicitly.
    #[test]
    fn parse_all_explicit() {
        assert_eq!(
            Cli::parse(&args(&["all"])).unwrap().subcommand,
            Subcommand::All
        );
    }

    /// Unknown subcommands are rejected with the usage hint.
    #[test]
    fn parse_unknown_is_rejected() {
        let error = Cli::parse(&args(&["serve"])).unwrap_err();
        assert!(error.to_string().contains(USAGE));
    }

    /// More than one argument is rejected.
    #[test]
    fn parse_extra_arguments_rejected() {
        assert!(Cli::parse(&args(&["server", "overlay"])).is_err());
    }

    /// The dashboard URL reflects the configured bind address.
    #[test]
    fn dashboard_url_uses_config() {
        let config = Config::default();
        assert_eq!(dashboard_url(&config), "http://127.0.0.1:8787");
    }
}
