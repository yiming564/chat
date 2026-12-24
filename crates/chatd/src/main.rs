mod accounts;
mod auth;
mod batches;
mod messaging;
mod rooms;
mod web;

use anyhow::{Context, Result, ensure};
use chat_protocol::{
    Id,
    api::Token,
    crypto::{hash, random},
    format_bytes, username,
};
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
    /// Reserve a username and print a single-use activation code.
    Register { username: String },
    /// Invalidate an unclaimed activation code and issue another.
    Reissue { username: String },
    /// Show reserved and activated usernames.
    Users,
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
    },
}

#[derive(Clone)]
struct App {
    db: PgPool,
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

async fn issue(db: &PgPool, name: &str, replace: bool) -> Result<()> {
    username(name)?;
    let code: Token = random().into();
    let digest = hash("activation", code);
    let query = if replace {
        "UPDATE accounts SET activation_hash=$2, activation_expires=now()+interval '24 hours'
        WHERE username=$1 AND vault IS NULL RETURNING id"
    } else {
        "INSERT INTO accounts(username,activation_hash,activation_expires)
         VALUES ($1,$2,now()+interval '24 hours') ON CONFLICT DO NOTHING RETURNING id"
    };
    let id: Option<uuid::Uuid> = sqlx::query_scalar(query)
        .bind(name)
        .bind(&digest[..])
        .fetch_optional(db)
        .await?;
    let id = id.ok_or_else(|| anyhow::anyhow!("username is unavailable for this operation"))?;
    println!("{id}.{}", format_bytes(&code[..]));
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "chatd=info".into()))
        .init();
    let args = Options::parse();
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
        Command::Register { username } => issue(&db, &username, false).await?,
        Command::Reissue { username } => issue(&db, &username, true).await?,
        Command::Users => {
            let users: Vec<(String, bool)> =
                sqlx::query_as("SELECT username,vault IS NOT NULL FROM accounts ORDER BY username")
                    .fetch_all(&db)
                    .await?;
            for (name, active) in users {
                println!("{name}\t{}", if active { "active" } else { "reserved" });
            }
        }
        Command::Serve { listen, valkey_url } => {
            migrate(&db).await?;
            let kv = valkey(&valkey_url).await?;
            let (notify, _) = broadcast::channel(256);
            web::serve(App { db, kv, notify }, listen).await?;
        }
    }
    Ok(())
}
