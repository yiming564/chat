mod accounts;
mod attachments;
mod auth;
mod batches;
mod messaging;
mod registration;
mod rooms;
mod web;

use anyhow::{Context, Result, ensure};
use chat_protocol::{Id, api::Settings};
use clap::{Parser, Subcommand};
use redis::{ConnectionAddr, aio::ConnectionManager};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode},
};
use std::{
    collections::BTreeSet,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::sync::broadcast;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    version,
    about = "Single-domain encrypted chat relay and account administration"
)]
struct Options {
    #[arg(long, env = "CHAT_DATABASE_URL", hide_env_values = true)]
    database_url: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Apply the PostgreSQL schema to a dedicated database.
    Migrate,
    /// Issue a single-use registration invitation, valid for 24 hours.
    Invite,
    /// List usernames and their verified registration addresses.
    Users,
    /// Require a password again on all devices or one selected device.
    Kick {
        username: String,
        #[arg(long)]
        device: Option<Id>,
    },
    /// Check readiness over the loopback HTTP endpoint.
    Health {
        #[arg(long, env = "CHAT_LISTEN", default_value = "127.0.0.1:7878")]
        listen: SocketAddr,
    },
    /// Run the loopback HTTP and notification service.
    Serve {
        #[arg(long, env = "CHAT_LISTEN", default_value = "127.0.0.1:7878")]
        listen: SocketAddr,
        #[arg(
            long,
            env = "CHAT_VALKEY_URL",
            default_value = "redis://127.0.0.1:6379/0",
            hide_env_values = true
        )]
        valkey_url: String,
        /// Require an invitation or allow open registration. Both verify email.
        #[arg(long, env = "CHAT_REGISTRATION", value_enum, default_value = "invite")]
        registration: RegistrationMode,
        /// Maximum size of one attachment in MiB.
        #[arg(long, env = "CHAT_MAX_ATTACHMENT_MIB", default_value_t = 1024, value_parser = clap::value_parser!(u64).range(1..=65536))]
        max_attachment_mib: u64,
        /// Maximum days since password sign-in. Zero disables the deadline.
        #[arg(long, env = "CHAT_SESSION_DAYS", default_value_t = 0, value_parser = clap::value_parser!(i32).range(0..=36500))]
        session_days: i32,
    },
}

#[derive(Clone)]
struct App {
    db: PgPool,
    session_days: i32,
    settings: Settings,
    mail: Option<Arc<registration::Mailer>>,
    kv: ConnectionManager,
    notify: broadcast::Sender<Arc<BTreeSet<Id>>>,
}

impl App {
    fn wake(&self, users: impl IntoIterator<Item = Id>) {
        let _ = self.notify.send(Arc::new(users.into_iter().collect()));
    }
}

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

fn local(host: &str) -> bool {
    host.trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

async fn database(url: &str) -> Result<PgPool> {
    let options: PgConnectOptions = url.parse()?;
    ensure!(
        options.get_socket().is_some()
            || local(options.get_host())
            || matches!(options.get_ssl_mode(), PgSslMode::VerifyFull),
        "remote PostgreSQL requires sslmode=verify-full"
    );
    let db = PgPoolOptions::new()
        .max_connections(24)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await?;
    let version: i32 = sqlx::query_scalar("select current_setting('server_version_num')::integer")
        .fetch_one(&db)
        .await?;
    ensure!(version >= 180000, "PostgreSQL 18+ required");
    Ok(db)
}

async fn valkey(url: &str) -> Result<ConnectionManager> {
    let client = redis::Client::open(url)?;
    match client.get_connection_info().addr() {
        ConnectionAddr::Tcp(host, _) => {
            ensure!(local(host), "Valkey must use loopback or a local socket")
        }
        ConnectionAddr::Unix(_) => {}
        _ => anyhow::bail!("use Valkey on loopback or a local socket"),
    }
    Ok(client.get_connection_manager().await?)
}

async fn migrate(db: &PgPool) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::raw_sql(include_str!("../schema.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum RegistrationMode {
    #[value(alias = "invite-only")]
    Invite,
    Open,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "chatd=info".into()))
        .init();
    let args = Options::parse();
    // Use the same hybrid-only TLS policy for outbound SMTP as for chat.
    use rustls::crypto::aws_lc_rs;
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![aws_lc_rs::kx_group::X25519MLKEM768];
    provider.cipher_suites = vec![aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384];
    provider
        .install_default()
        .map_err(|_| anyhow::anyhow!("TLS provider was already initialized"))?;
    if let Command::Serve { listen, .. } | Command::Health { listen } = &args.command {
        ensure!(
            listen.ip().is_loopback(),
            "chatd listens only on loopback. Terminate TLS at a local reverse proxy."
        );
    }
    if let Command::Health { listen } = args.command {
        tokio::time::timeout(Duration::from_secs(4), web::check(listen)).await??;
        return Ok(());
    }
    let db = database(
        args.database_url
            .as_deref()
            .context("set CHAT_DATABASE_URL or --database-url")?,
    )
    .await?;
    match args.command {
        Command::Health { .. } => unreachable!(),
        Command::Migrate => migrate(&db).await?,
        Command::Invite => registration::invite(&db).await?,
        Command::Kick { username, device } => auth::admin_kick(&db, &username, device).await?,
        Command::Users => {
            let users: Vec<(String, Option<String>)> = sqlx::query_as(
                "SELECT username,email FROM accounts WHERE vault IS NOT NULL ORDER BY username",
            )
            .fetch_all(&db)
            .await?;
            for (name, email) in users {
                println!("{name}\t{}", email.as_deref().unwrap_or("-"));
            }
        }
        Command::Serve {
            listen,
            valkey_url,
            registration,
            max_attachment_mib,
            session_days,
        } => {
            let mail = registration::Mailer::from_env()?.map(Arc::new);
            if mail.is_none() {
                tracing::warn!("email registration unavailable until CHAT_SMTP_HOST is configured");
            }
            let settings = Settings {
                open_registration: matches!(registration, RegistrationMode::Open),
                mail_ready: mail.is_some(),
                max_attachment_bytes: max_attachment_mib * 1024 * 1024,
            };
            migrate(&db).await?;
            // A stricter policy applies to existing sessions too. Restarting
            // the service must never revive an expired grant or renew a login.
            if session_days > 0 {
                sqlx::query("UPDATE device_sessions SET expires_at=signed_in_at+$1::int*interval '24 hours'
                    WHERE expires_at IS NULL OR expires_at > signed_in_at+$1::int*interval '24 hours'")
                    .bind(session_days).execute(&db).await?;
            }
            sqlx::query("DELETE FROM device_sessions WHERE expires_at <= now()")
                .execute(&db)
                .await?;
            let kv = valkey(&valkey_url).await?;
            let (notify, _) = broadcast::channel(256);
            let app = App {
                db,
                session_days,
                kv,
                notify,
                settings,
                mail,
            };
            tokio::spawn(auth::watch_kicks(app.clone()));
            web::serve(app, listen).await?;
        }
    }
    Ok(())
}
