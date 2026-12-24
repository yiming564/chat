//! One executable for interactive and scripted use.
mod tui;

use anyhow::{Context, Result, ensure};
use chat_client::{Client, FileKind, Setup, Transport, profile_path, profiles, select_profile};
use chat_protocol::{
    Id, MAX_TEXT,
    room::{Action, Room},
    unsafe_char,
};
use clap::{Args, Parser, Subcommand};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "chat",
    version,
    about = "Encrypted terminal messenger. Without a command, open the TUI.",
    after_help = "First use: chat --server https://chat.example.org register\nEach device needs its own directory. This experimental protocol has not been audited."
)]
struct Options {
    /// Account storage root (defaults to $XDG_DATA_HOME/chat).
    #[arg(long, global = true, env = "CHAT_DIR")]
    dir: Option<PathBuf>,
    /// Server origin. New profiles default to http://127.0.0.1:7878.
    #[arg(long, global = true, env = "CHAT_SERVER")]
    server: Option<String>,
    /// Select a local account by exact username.
    #[arg(long, global = true, env = "CHAT_ACCOUNT")]
    account: Option<String>,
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
    /// Register after receiving a verification code by email.
    Register {
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        invite_file: Option<PathBuf>,
        /// For scripts. Read one line containing the OTP after the email is sent.
        #[arg(long)]
        otp_stdin: bool,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long, default_value = "Terminal")]
        device_name: String,
    },
    /// Sign in with username and password. Keep other devices active.
    Login(NewDevice),
    /// Replace every active device and restore history in a fresh profile.
    Recover(NewDevice),
    /// List locally enrolled accounts without unlocking them.
    Accounts,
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
    /// Upload a file. Images are detected from decoded bytes by default.
    SendFile {
        room: Id,
        path: PathBuf,
        /// Suppress inline previews, including for recognized images.
        #[arg(long)]
        as_file: bool,
    },
    /// Upload a verified image with an encrypted thumbnail.
    SendImage { room: Id, path: PathBuf },
    /// Save a file or image from a history position. Never overwrite an existing path.
    Download {
        room: Id,
        position: u64,
        destination: PathBuf,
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

const LOCAL_SERVER: &str = "http://127.0.0.1:7878";

fn prompt(label: &str) -> Result<String> {
    eprint!("{label}: ");
    io::stderr().flush()?;
    let mut value = String::new();
    ensure!(io::stdin().read_line(&mut value)? > 0, "input closed");
    Ok(value.trim().to_owned())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut opts = Options::parse();
    let root = opts.dir.take().map_or_else(default_dir, Ok)?;
    let command = opts.command.take().unwrap_or(Command::Tui);
    let server = opts.server.as_deref().unwrap_or(LOCAL_SERVER);
    let ca = opts.ca.as_deref();
    let pw_file = opts.password_file.as_deref();
    let reset = matches!(command, Command::Recover(_));
    match command {
        Command::Accounts => {
            for p in profiles(&root)? {
                println!("@{}\t{}", p.username, p.server);
            }
            return Ok(());
        }
        Command::Register {
            email,
            invite_file,
            otp_stdin,
            username,
            display_name,
            device_name,
        } => {
            let transport = Transport::new(server, ca)?;
            let settings = transport.settings().await?;
            ensure!(
                settings.mail_ready,
                "email registration is not configured on this server"
            );
            let address = email.map_or_else(|| prompt("Email"), Ok)?;
            let invitation = if let Some(path) = invite_file {
                secret(Some(&path), "", false)?
            } else if settings.open_registration {
                Zeroizing::new(String::new())
            } else {
                ensure!(!otp_stdin, "this server requires --invite-file");
                secret(None, "Invitation: ", false)?
            };
            let token = transport.request_otp(&address, &invitation).await?;
            let otp = if otp_stdin {
                Zeroizing::new(prompt("Verification code")?)
            } else {
                secret(None, "Verification code: ", false)?
            };
            let ticket = transport.verify_otp(token, &otp).await?;
            let name = username.map_or_else(|| prompt("Username"), Ok)?;
            let directory = profile_path(&root, server, &name)?;
            let display = match display_name {
                Some(name) => name,
                None if otp_stdin => name.clone(),
                None => prompt("Display name (blank for username)")?,
            };
            let password = secret(pw_file, "New account password: ", true)?;
            let mut c = Setup {
                directory: &directory,
                transport,
                username: &name,
                password: password.as_bytes(),
                device_name,
            }
            .register(&ticket, if display.is_empty() { &name } else { &display })
            .await?;
            drop(password);
            c.sync().await?;
            println!("Registered @{} on {}", c.username(), c.device());
            return Ok(());
        }
        Command::Login(device) | Command::Recover(device) => {
            let name = &device.username;
            let directory = profile_path(&root, server, name)?;
            let password = secret(pw_file, "Account password: ", false)?;
            let mut client = if !reset && directory.join("device.vault").is_file() {
                Client::open(&directory, password.as_bytes(), ca).await?
            } else {
                Setup {
                    directory: &directory,
                    transport: Transport::new(server, ca)?,
                    username: name,
                    password: password.as_bytes(),
                    device_name: device.device_name,
                }
                .enroll(reset)
                .await?
            };
            drop(password);
            let count = client.sync().await?;
            println!(
                "@{} on {} with {count} new messages",
                client.username(),
                client.device()
            );
            return Ok(());
        }
        _ => {}
    }
    let info = select_profile(&root, opts.server.as_deref(), opts.account.as_deref())?
        .context("no local account. Run chat register or chat login USER")?;
    let dir = info.directory;
    let password = secret(pw_file, "Account password: ", false)?;
    let mut c = if matches!(command, Command::History { offline: true, .. }) {
        Client::open_offline(&dir, password.as_bytes(), ca).await?
    } else {
        Client::open(&dir, password.as_bytes(), ca).await?
    };
    match command {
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
        Command::SendFile {
            room,
            path,
            as_file,
        } => {
            let kind = if as_file {
                FileKind::File
            } else {
                FileKind::Auto
            };
            println!("{}", c.send_file(room, &path, kind).await?);
        }
        Command::SendImage { room, path } => {
            println!("{}", c.send_file(room, &path, FileKind::Image).await?)
        }
        Command::Download {
            room,
            position,
            destination,
        } => {
            c.sync().await?;
            let n = c.download(room, position, &destination).await?;
            println!("Saved {n} bytes");
        }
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
                    clean(&line.content.display()?).replace('\n', "\n\t\t")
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
