//! One executable for interactive and scripted use.
mod tui;

use anyhow::{Context, Result, ensure};
use chat_client::{Client, Setup, Transport};
use chat_protocol::{
    Id, MAX_TEXT,
    room::{Action, Room},
    unsafe_char,
};
use clap::{Args, Parser, Subcommand};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "chat",
    version,
    about = "Encrypted terminal messenger. Without a command, open the TUI.",
    after_help = "First use: chat --server https://chat.example.org activate USER\nEach device needs its own directory. This experimental protocol has not been audited."
)]
struct Options {
    /// Directory for this device (defaults to $XDG_DATA_HOME/chat).
    #[arg(long, global = true, env = "CHAT_DIR")]
    dir: Option<PathBuf>,
    /// Service origin for new profiles.
    #[arg(
        long,
        global = true,
        env = "CHAT_SERVER",
        default_value = "http://127.0.0.1:7878"
    )]
    server: String,
    /// Explicit PEM trust anchors for both HTTPS and WSS.
    #[arg(long, global = true, env = "CHAT_CA")]
    ca: Option<PathBuf>,
    /// Read the account password from a protected file instead of prompting.
    #[arg(
        long,
        global = true,
        env = "CHAT_PASSWORD_FILE",
        hide_env_values = true
    )]
    password_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Args)]
struct NewDevice {
    username: String,
    #[arg(long, default_value = "Terminal")]
    device_name: String,
}

#[derive(Subcommand)]
enum Command {
    /// Claim a username reserved by an administrator.
    Activate {
        #[command(flatten)]
        device: NewDevice,
        #[arg(long)]
        code_file: Option<PathBuf>,
        #[arg(long)]
        display_name: Option<String>,
    },
    /// Request authorization for a new device. Approve the printed code on an active one.
    Link(NewDevice),
    /// Replace every active device using your account password and restore history.
    Recover(NewDevice),
    /// Show or renew the pending device's pairing code.
    PairCode {
        #[arg(long)]
        renew: bool,
    },
    /// Approve a code obtained directly from your new device.
    Approve {
        #[arg(allow_hyphen_values = true)]
        code: String,
    },
    /// Revoke another device and rotate its archive access.
    Revoke { device: Id },
    /// List active account devices.
    Devices,
    /// Rewrap the master key after proving knowledge of the current password.
    Password {
        #[arg(long)]
        new_password_file: Option<PathBuf>,
    },
    /// Change the public display name.
    Profile { display_name: String },
    /// Show the active identity and fingerprint.
    Whoami,
    /// Look up an exact username and pin its fingerprint.
    Lookup { username: String },
    /// Compare a fingerprint obtained through an independent channel.
    Verify {
        username: String,
        #[arg(allow_hyphen_values = true)]
        fingerprint: String,
    },
    /// Retry any pending envelope and pull new messages.
    Sync,
    /// List rooms and requests.
    Rooms,
    /// Inspect a room roster.
    Members { room: Id },
    /// Open a private room and optionally send its first text.
    Dm {
        username: String,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
    },
    /// Create a group. Invite members separately.
    Group { name: String },
    /// Invite an account to a group you own.
    Invite { room: Id, username: String },
    /// Accept a private request or group invitation.
    Accept { room: Id },
    /// Block a private conversation.
    Block { room: Id },
    /// Decline a group invitation.
    Decline { room: Id },
    /// Leave a group.
    Leave { room: Id },
    /// Remove a group member or cancel an invitation.
    Remove { room: Id, username: String },
    /// Transfer ownership to a group member.
    Transfer { room: Id, username: String },
    /// Rename a group.
    Rename { room: Id, name: String },
    /// Close the group for everyone.
    Dissolve { room: Id },
    /// Send text. With no text argument, read up to 1 MiB from stdin.
    Send {
        room: Id,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
    },
    /// Print authenticated messages, newest page first, in delivery order.
    History {
        room: Id,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long)]
        offline: bool,
    },
    /// Launch the interactive client.
    Tui,
}

fn default_dir() -> Result<PathBuf> {
    if let Some(path) = env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(path).join("chat"));
    }
    Ok(
        PathBuf::from(env::var_os("HOME").context("set --dir for the device")?)
            .join(".local/share/chat"),
    )
}

fn secret(path: Option<&Path>, prompt: &str, confirm: bool) -> Result<Zeroizing<String>> {
    let value = if let Some(path) = path {
        let mut raw = Zeroizing::new(fs::read_to_string(path)?);
        while raw.ends_with(['\r', '\n']) {
            raw.pop();
        }
        raw
    } else {
        let raw = Zeroizing::new(rpassword::prompt_password(prompt)?);
        if confirm {
            let repeat = Zeroizing::new(rpassword::prompt_password("Confirm password: ")?);
            ensure!(repeat == raw, "passwords do not match");
        }
        raw
    };
    ensure!(!value.is_empty(), "empty secret");
    Ok(value)
}

fn read_text(text: Option<String>) -> Result<String> {
    if let Some(value) = text {
        return Ok(value);
    }
    let mut input = String::new();
    io::stdin()
        .take((MAX_TEXT + 1) as u64)
        .read_to_string(&mut input)?;
    ensure!(input.len() <= MAX_TEXT, "text exceeds 1 MiB");
    Ok(input)
}

pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if unsafe_char(c) && c != '\n' {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

pub(crate) fn status(client: &Client, room: &Room) -> &'static str {
    if room.closed {
        "closed"
    } else if room.invitations.contains_key(&client.user()) {
        "request"
    } else if !room.members.contains_key(&client.user()) {
        "left"
    } else if room.kind == chat_protocol::room::RoomType::Direct && !room.invitations.is_empty() {
        "pending"
    } else {
        "active"
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let opts = Options::parse();
    let dir = match opts.dir {
        Some(dir) => dir,
        None => default_dir()?,
    };
    let command = opts.command.unwrap_or(Command::Tui);
    let creating = matches!(
        command,
        Command::Activate { .. } | Command::Link(_) | Command::Recover(_)
    );
    if !creating && !dir.join("device.vault").exists() {
        anyhow::bail!(
            "no profile at {}. Use chat activate USER, chat link USER or chat recover USER with --server and --dir. See chat --help",
            dir.display()
        );
    }
    let activate = matches!(command, Command::Activate { .. });
    let password = secret(
        opts.password_file.as_deref(),
        if activate {
            "New account password: "
        } else {
            "Account password: "
        },
        activate,
    )?;
    let setup = |device: NewDevice| -> Result<(String, Transport, String)> {
        Ok((
            device.username,
            Transport::new(&opts.server, opts.ca.as_deref())?,
            device.device_name,
        ))
    };
    let recovering = matches!(command, Command::Recover(_));
    let command = match command {
        Command::Activate {
            device,
            display_name,
            code_file,
        } => {
            let code = secret(code_file.as_deref(), "Activation code: ", false)?;
            let (name, transport, device_name) = setup(device)?;
            let mut client = Setup {
                directory: &dir,
                transport,
                username: &name,
                password: password.as_bytes(),
                device_name,
            }
            .activate(&code, display_name.as_deref().unwrap_or(&name))
            .await?;
            client.sync().await?;
            println!("Activated @{} on {}", client.username(), client.device());
            return Ok(());
        }
        Command::Link(device) | Command::Recover(device) => {
            let (name, transport, device_name) = setup(device)?;
            let mut client = Setup {
                directory: &dir,
                transport,
                username: &name,
                password: password.as_bytes(),
                device_name,
            }
            .enroll(recovering)
            .await?;
            if let Some(code) = client.pairing_code() {
                println!("{code}");
            } else {
                let count = client.sync().await?;
                println!(
                    "Recovered @{} on {} with {count} messages",
                    client.username(),
                    client.device()
                );
            }
            return Ok(());
        }
        other => other,
    };
    let mut c = if matches!(command, Command::History { offline: true, .. }) {
        Client::open_offline(&dir, password.as_bytes(), opts.ca.as_deref()).await?
    } else {
        Client::open(&dir, password.as_bytes(), opts.ca.as_deref()).await?
    };
    match command {
        Command::PairCode { renew } => {
            let code = if renew {
                c.renew_pairing(password.as_bytes()).await?
            } else {
                c.pairing_code().context("not waiting for approval")?
            };
            println!("{code}");
        }
        Command::Password { new_password_file } => {
            let new = secret(new_password_file.as_deref(), "New account password: ", true)?;
            c.change_password(password.as_bytes(), new.as_bytes())
                .await?;
            println!("Password changed");
        }
        command => {
            drop(password);
            run(c, command).await?;
        }
    }
    Ok(())
}

async fn run(mut c: Client, command: Command) -> Result<()> {
    match command {
        Command::Tui => tui::run(c).await?,
        Command::Approve { code } => println!("{}", c.approve(&code).await?),
        Command::Revoke { device } => {
            c.revoke(device).await?;
            println!("Revoked {device}");
        }
        Command::Devices => {
            c.sync().await?;
            for d in c.me()?.directory.verify()?.active.values() {
                println!(
                    "{}\t{}\t{}",
                    d.id,
                    d.name,
                    if c.device() == d.id {
                        "current"
                    } else {
                        "linked"
                    }
                );
            }
        }
        Command::Whoami => {
            let me = c.me()?;
            println!(
                "@{}\t{}\nAccount\t{}\nDevice\t{}\nServer\t{}\nFingerprint\t{}",
                c.username(),
                me.display(),
                c.user(),
                c.device(),
                c.server(),
                me.fingerprint()
            );
        }
        Command::Profile { display_name } => c.set_display(display_name).await?,
        Command::Lookup { username } => {
            let id = c.lookup(&username).await?;
            let contact = c.contact(id)?;
            println!(
                "{id}\t@{}\t{}\t{}\t{}",
                contact.name(),
                contact.display(),
                if contact.verified {
                    "verified"
                } else {
                    "unverified"
                },
                contact.fingerprint()
            );
        }
        Command::Verify {
            username,
            fingerprint,
        } => {
            c.verify(&username, &fingerprint).await?;
            println!("Verified @{username}");
        }
        Command::Sync => {
            let count = c.sync().await?;
            println!("{count} new messages");
        }
        Command::Rooms => {
            c.sync().await?;
            for (id, r) in c.rooms() {
                println!(
                    "{id}\t{}\t{}\t{}",
                    status(&c, &r.room),
                    c.unread(*id),
                    c.title(&r.room)
                );
            }
        }
        Command::Members { room } => {
            c.refresh_members(room).await?;
            let r = c.room(room)?;
            for id in r.members.keys().chain(r.invitations.keys()) {
                let role = if r.invitations.contains_key(id) {
                    "invited"
                } else if *id == r.owner && r.kind == chat_protocol::room::RoomType::Group {
                    "owner"
                } else {
                    "member"
                };
                println!("{}\t{}\t{role}", c.handle(*id), c.contact(*id)?.display());
            }
        }
        Command::Dm { username, text } => {
            let id = c.direct(&username).await?;
            if let Some(text) = text {
                c.send(id, &text).await?;
            }
            println!("{id}");
        }
        Command::Group { name } => println!("{}", c.action(None, Action::Group(name)).await?),
        Command::Send { room, text } => println!("{}", c.send(room, &read_text(text)?).await?),
        Command::History {
            room,
            offset,
            limit,
            offline,
        } => {
            if !offline {
                c.sync().await?;
            }
            for line in c.history(room, offset, limit)? {
                println!(
                    "{}\t{}\t{}",
                    line.position,
                    c.handle(line.user),
                    clean(line.content.display()?).replace('\n', "\n\t\t")
                );
            }
            if offset == 0 && limit > 0 {
                c.mark_read(room)?;
            }
        }
        Command::Invite { room, username } => c.invite(room, &username).await?,
        Command::Transfer { room, username } => {
            let id = c.lookup(&username).await?;
            c.action(Some(room), Action::Transfer(id)).await?;
        }
        Command::Remove { room, username } => {
            let id = c.lookup(&username).await?;
            c.action(Some(room), Action::Remove(id)).await?;
        }
        other => {
            let (room, action) = match other {
                Command::Accept { room } => (room, Action::Accept),
                Command::Block { room } => (room, Action::Block),
                Command::Decline { room } => (room, Action::Decline),
                Command::Leave { room } => (room, Action::Leave),
                Command::Rename { room, name } => (room, Action::Rename(name)),
                Command::Dissolve { room } => (room, Action::Dissolve),
                _ => anyhow::bail!("invalid command"),
            };
            c.action(Some(room), action).await?;
        }
    }
    Ok(())
}
