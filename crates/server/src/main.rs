use std::{io::IsTerminal, path::PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use juicebox_proto::JoinLink;
use juicebox_server::{Server, auth, config::Config, db, guess_host, open_data, owner_link, tls};

/// Self-hosted chat, voice and screen sharing for up to ten people.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Settings file. Defaults to juicebox.toml in the current directory, if there is one.
    #[arg(long, short, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (the default)
    Run,
    /// Print a link for joining: the owner's link on a new server, a normal invite afterwards
    Link,
    /// Set a new random password for someone who is locked out, including the owner
    ResetPassword { username: String },
    /// Tie someone's account to a Discord account, for example after they lost their old one
    LinkDiscord { username: String, discord_id: String },
    /// Write a backup of the database to a file. Safe while the server is running
    Backup { file: PathBuf },
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,str0m=error,is=error".into());
    let ansi = std::io::stdout().is_terminal();
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_ansi(ansi).init();

    let args = Args::parse();
    let config = Config::load(args.config.as_deref())?;
    match args.command.unwrap_or(Command::Run) {
        Command::Run => run(config).await,
        Command::Link => {
            let db = open_data(&config)?;
            let fingerprint = tls::load_or_create(&config.data_dir)?.fingerprint;
            let link = match owner_link(&db, &config, config.port, fingerprint).await? {
                Some(link) => link,
                None => {
                    let code = auth::random_code(12);
                    let week = 7 * 24 * 3600 * 1000;
                    let invite = db.call(move |tx| db::create_invite(tx, &code, None, false, week)).await?;
                    JoinLink {
                        host: guess_host(&config),
                        port: config.port,
                        invite: invite.code,
                        fingerprint,
                    }
                }
            };
            print_link(&link);
            Ok(())
        }
        Command::ResetPassword { username } => {
            let password = auth::random_code(12);
            let hash = auth::hash_password(password.clone()).await?;
            let name = username.trim().to_lowercase();
            let found = open_data(&config)?
                .call(move |tx| {
                    let Some((id, _)) = db::credentials(tx, &name)? else { return Ok(false) };
                    db::set_password(tx, id, &hash, None)?;
                    Ok(true)
                })
                .await?;
            anyhow::ensure!(found, "nobody is called {username:?}");
            println!("New password for {username}: {password}");
            Ok(())
        }
        Command::LinkDiscord { username, discord_id } => {
            anyhow::ensure!(
                juicebox_proto::discord::valid_id(&discord_id),
                "that isn't a Discord user ID. In Discord, turn on Developer Mode, then right-click the person"
            );
            let name = username.trim().to_lowercase();
            let id = discord_id.clone();
            let found = open_data(&config)?
                .call(move |tx| {
                    let Some((user, _)) = db::credentials(tx, &name)? else { return Ok(false) };
                    db::link_discord(tx, user, &id)?;
                    Ok(true)
                })
                .await?;
            anyhow::ensure!(found, "nobody is called {username:?}");
            println!("{username} now signs in with the Discord account {discord_id}");
            Ok(())
        }
        Command::Backup { file } => {
            anyhow::ensure!(!file.exists(), "{} already exists", file.display());
            open_data(&config)?.backup(file.clone()).await?;
            println!("Saved to {}", file.display());
            Ok(())
        }
    }
}

async fn run(config: Config) -> Result<()> {
    let mut server = Server::start(config).await?;
    tracing::info!(
        "juicebox-server {} is listening on port {} (TCP and UDP)",
        env!("CARGO_PKG_VERSION"),
        server.port
    );
    if let Some(link) = server.owner_link().await? {
        println!("\nNobody has joined yet. The first person to use this link becomes the owner:");
        print_link(&link);
    } else {
        tracing::info!("members sign in with {}", server.address_link());
    }
    tokio::select! {
        result = server.wait() => return result,
        result = stop_signal() => result.context("waiting for the stop signal")?,
    }
    tracing::info!("stopping");
    server.shutdown().await;
    Ok(())
}

fn print_link(link: &JoinLink) {
    println!("\n    {link}\n");
    let private = match link.host.parse() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Err(_) => false,
    };
    if private {
        println!(
            "{} is a private address, so this link only works on your own network. For a VPS, replace\n\
             it with the server's public IP, or set public_host in juicebox.toml.\n",
            link.host
        );
    }
}

#[cfg(unix)]
async fn stop_signal() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

#[cfg(not(unix))]
async fn stop_signal() -> std::io::Result<()> {
    tokio::signal::ctrl_c().await
}
