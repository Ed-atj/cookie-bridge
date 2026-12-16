//! CLI entry point for diting-cookie-sync.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use diting_cookie_sync::config::{Config, Overrides};
use diting_cookie_sync::diting::DitingClient;
use diting_cookie_sync::{mcp, paths, profile, sync};

#[derive(Debug, Parser)]
#[command(
    name = "diting-cookie-sync",
    version,
    about = "Copy selected Chromium cookies into Diting sessions",
    long_about = "Copy selected Chromium cookies into a fresh Diting session. Cookies are decrypted by a temporary headless Chromium and never printed. 1Password is always blocked."
)]
struct Cli {
    /// Path to config.toml (default: platform config directory)
    #[arg(
        long,
        global = true,
        env = "DITING_COOKIE_SYNC_CONFIG",
        value_name = "PATH"
    )]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Export cookies for one or more domains and create Diting sessions
    Sync(SyncArgs),
    /// Run the MCP stdio server
    Mcp(McpArgs),
    /// Show detected paths, Diting health, and the effective blocklist
    Doctor(DoctorArgs),
    /// List cookie domains in the Chromium profile without decrypting values
    List(ListArgs),
    /// Print or initialise config.toml
    Config(ConfigArgs),
}

#[derive(Debug, Args, Clone)]
struct RuntimeArgs {
    /// Chromium profile directory (usually .../Default)
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Chromium binary used for the temporary headless run
    #[arg(long)]
    chromium: Option<PathBuf>,
    /// Diting base URL
    #[arg(long)]
    diting_url: Option<String>,
}

impl RuntimeArgs {
    fn overrides(&self) -> Overrides {
        Overrides {
            profile: self.profile.clone(),
            chromium: self.chromium.clone(),
            diting_url: self.diting_url.clone(),
        }
    }
}

#[derive(Debug, Args)]
struct SyncArgs {
    /// Domains to sync, e.g. github.com or mail.google.com
    #[arg(required = true, value_name = "DOMAIN")]
    domains: Vec<String>,
    /// Landing URL for the Diting session (one domain only)
    #[arg(long)]
    url: Option<String>,
    /// Read cookies and print names/counts without creating a session
    #[arg(long)]
    dry_run: bool,
    /// Emit JSON instead of a human-readable summary
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    runtime: RuntimeArgs,
}

#[derive(Debug, Args)]
struct McpArgs {
    #[command(flatten)]
    runtime: RuntimeArgs,
}

#[derive(Debug, Args)]
struct DoctorArgs {
    #[command(flatten)]
    runtime: RuntimeArgs,
}

#[derive(Debug, Args)]
struct ListArgs {
    /// Include blocked domains in the output
    #[arg(long)]
    include_blocked: bool,
    /// Emit JSON
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    runtime: RuntimeArgs,
}

#[derive(Debug, Args)]
struct ConfigArgs {
    /// Write a sample config if one does not exist
    #[arg(long)]
    init: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    init_tracing();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Sync(args) => sync_command(args, cli.config.as_deref()).await,
        Command::Mcp(args) => mcp_command(args, cli.config.as_deref()).await,
        Command::Doctor(args) => doctor_command(args, cli.config.as_deref()).await,
        Command::List(args) => list_command(&args, cli.config.as_deref()),
        Command::Config(args) => config_command(&args, cli.config.as_deref()),
    }
}

fn load_settings(
    config_path: Option<&std::path::Path>,
    runtime: &RuntimeArgs,
) -> Result<(Config, diting_cookie_sync::config::Settings)> {
    let loaded = Config::load(config_path)?;
    let settings = loaded.config.resolve(&runtime.overrides())?;
    Ok((loaded.config, settings))
}

async fn sync_command(args: SyncArgs, config_path: Option<&std::path::Path>) -> Result<()> {
    let (_, settings) = load_settings(config_path, &args.runtime)?;
    let results = sync::run(
        &settings,
        sync::SyncRequest {
            domains: args.domains,
            url: args.url,
            dry_run: args.dry_run,
        },
    )
    .await?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&results)?);
        return Ok(());
    }

    for result in results {
        if result.cookie_count == 0 {
            match result.error {
                Some(error) => println!("{}: {error}", result.domain),
                None => println!("{}: no cookies found", result.domain),
            }
            continue;
        }
        let names = result.cookie_names.join(", ");
        if result.dry_run {
            println!(
                "{}: {} cookie{} ({names}) [dry run]",
                result.domain,
                result.cookie_count,
                plural(result.cookie_count)
            );
            continue;
        }
        if let Some(session) = result.session_id {
            let verification = if result.verified {
                "verified".to_string()
            } else if result.missing.is_empty() {
                "not verified".to_string()
            } else {
                format!("missing: {}", result.missing.join(", "))
            };
            println!(
                "{}: {} cookie{} ({names})",
                result.domain,
                result.cookie_count,
                plural(result.cookie_count)
            );
            println!(
                "  -> Diting session {session} for {} ({verification})",
                result.landing_url
            );
        } else if let Some(error) = result.error {
            println!("{}: {error}", result.domain);
        }
    }
    Ok(())
}

async fn mcp_command(args: McpArgs, config_path: Option<&std::path::Path>) -> Result<()> {
    let (_, settings) = load_settings(config_path, &args.runtime)?;
    mcp::serve(settings).await
}

async fn doctor_command(args: DoctorArgs, config_path: Option<&std::path::Path>) -> Result<()> {
    let loaded = Config::load(config_path)?;
    let settings = loaded.config.resolve(&args.runtime.overrides());

    println!("config: {}", loaded.path.display());
    println!(
        "config file: {}",
        if loaded.existed {
            "loaded"
        } else {
            "not present (using defaults)"
        }
    );
    match &settings {
        Ok(settings) => {
            println!("chromium: {}", settings.chromium.display());
            println!("profile: {}", settings.profile.display());
            if let Some(db) = paths::cookie_db(&settings.profile) {
                println!("cookie db: {}", db.display());
            }
            println!("diting url: {}", settings.diting_url);
            println!("blocked domains: {}", settings.blocked_domains.join(", "));
            let diting = DitingClient::new(&settings.diting_url)?;
            match diting.health().await {
                Ok(health) => {
                    println!(
                        "diting: {} ({})",
                        health.status,
                        health.version.as_deref().unwrap_or("unknown version")
                    );
                }
                Err(error) => println!("diting: unreachable ({error:#})"),
            }
        }
        Err(error) => {
            println!("settings: error ({error:#})");
            println!(
                "hint: pass --profile and --chromium, or edit {}",
                loaded.path.display()
            );
        }
    }
    Ok(())
}

fn list_command(args: &ListArgs, config_path: Option<&std::path::Path>) -> Result<()> {
    let (_, settings) = load_settings(config_path, &args.runtime)?;
    let domains = profile::list_domains(&settings.profile, &settings.blocked_domains)?;
    let domains: Vec<_> = domains
        .into_iter()
        .filter(|domain| args.include_blocked || !domain.blocked)
        .collect();
    if args.json {
        println!("{}", serde_json::to_string_pretty(&domains)?);
        return Ok(());
    }
    if domains.is_empty() {
        println!("no cookie domains found in {}", settings.profile.display());
        return Ok(());
    }
    println!("{:<40} {:>6}  STATUS", "DOMAIN", "COOKIES");
    for domain in domains {
        println!(
            "{:<40} {:>6}  {}",
            domain.domain,
            domain.count,
            if domain.blocked { "blocked" } else { "" }
        );
    }
    Ok(())
}

fn config_command(args: &ConfigArgs, config_path: Option<&std::path::Path>) -> Result<()> {
    let loaded = Config::load(config_path)?;
    if args.init {
        if loaded.path.exists() {
            println!("config already exists: {}", loaded.path.display());
            return Ok(());
        }
        if let Some(parent) = loaded.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&loaded.path, Config::sample_toml())
            .with_context(|| format!("writing {}", loaded.path.display()))?;
        println!("wrote {}", loaded.path.display());
        return Ok(());
    }
    println!("# {}", loaded.path.display());
    print!("{}", toml::to_string_pretty(&loaded.config)?);
    Ok(())
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
