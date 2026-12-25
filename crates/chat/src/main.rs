//! One executable for interactive and scripted use.
mod i18n;
use chat_terminal::{clean, palette};
use palette::default_dir;
mod tui;
mod update;

use i18n::{tr, trf};

use anyhow::{Context, Result, ensure};
use chat_client::{Client, FileKind, Setup, Transport, profile_path, profiles, select_profile};
use chat_protocol::{
    Id, MAX_TEXT,
    room::{Action, Room},
};
use clap::{Args, Parser, Subcommand};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "chat",
    version,
    about = tr("Encrypted terminal messenger. Without a command, open the TUI.", "端到端加密终端聊天客户端。省略子命令即可打开交互界面。"),
    after_help = tr("Get started with chat --server https://chat.example.org\nSet CHAT_LANG to en or zh-CN to override the terminal locale.\nThis experimental protocol has not been audited.", "运行 chat --server https://chat.example.org 开始使用。\n默认跟随终端语言，可设置 CHAT_LANG 为 en 或 zh-CN。\n实验性协议，尚未经过安全审计。")
)]
struct Options {
    #[arg(help = tr("Storage root for local account profiles.", "本地账号存储根目录。"))]
    #[arg(long, global = true, env = "CHAT_DIR")]
    dir: Option<PathBuf>,
    #[arg(help = tr("Server origin. New profiles default to http://127.0.0.1:7878.", "服务器地址，新账号默认使用 http://127.0.0.1:7878。"))]
    #[arg(long, global = true, env = "CHAT_SERVER")]
    server: Option<String>,
    #[arg(help = tr("Select a local account by exact username.", "按区分大小写的用户名选择本地账号。"))]
    #[arg(long, global = true, env = "CHAT_ACCOUNT")]
    account: Option<String>,
    #[arg(help = tr("Explicit PEM trust anchors for both HTTPS and WSS.", "用于 HTTPS 和 WSS 的 PEM 信任证书。"))]
    #[arg(long, global = true, env = "CHAT_CA")]
    ca: Option<PathBuf>,
    #[arg(help = tr("Read the account password from a protected file instead of prompting.", "从受保护的文件读取账号密码。"))]
    #[arg(
        long,
        global = true,
        env = "CHAT_PASSWORD_FILE",
        hide_env_values = true
    )]
    password_file: Option<PathBuf>,
    #[arg(long, global = true, env = "CHAT_AUTO_UPDATE", action = clap::ArgAction::Set,
        default_value_t = cfg!(feature = "official-release"),
        value_parser = clap::builder::BoolishValueParser::new(),
        help = tr("Download verified updates in the TUI and ask before installing.", "在 TUI 中自动下载并校验更新，安装前需确认。"))]
    auto_update: bool,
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
    #[command(about = tr("Check for a stable GitHub client release and confirm installation.", "检查 GitHub 客户端稳定版本，确认后安装。"))]
    Update {
        #[arg(long, conflicts_with = "yes", help = tr("Check only. Do not download the archive.", "仅检查，不下载更新包。"))]
        check: bool,
        #[arg(long, help = tr("Install without prompting after SHA-256 verification.", "SHA-256 校验通过后直接安装。"))]
        yes: bool,
    },
    #[command(about = tr("Register after receiving a verification code by email.", "通过邮箱验证码完成注册。"))]
    Register {
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        invite_file: Option<PathBuf>,
        #[arg(help = tr("For scripts. Read one line containing the OTP after the email is sent.", "供脚本使用，邮件发送后从标准输入读取一行验证码。"))]
        #[arg(long)]
        otp_stdin: bool,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long, default_value = "Terminal")]
        device_name: String,
    },
    #[command(about = tr("Sign in with username and password. Keep other devices active.", "使用用户名和密码登录，其他设备保持登录。"))]
    Login(NewDevice),
    #[command(about = tr("Replace every active device and restore history in a fresh profile.", "在新目录中替换全部设备并恢复历史消息。"))]
    Recover(NewDevice),
    #[command(about = tr("List locally enrolled accounts without unlocking them.", "列出本地账号，无需解锁。"))]
    Accounts,
    #[command(about = tr("Forget the local sign-in key and keep encrypted data.", "清除本机免密登录密钥，保留加密数据。"))]
    Lock,
    #[command(about = tr("Show local encrypted attachment cache usage.", "查看本机加密附件缓存用量。"))]
    Cache {
        #[arg(long, help = tr("Clear cached attachments and keep pending uploads.", "清空附件缓存，保留待上传的文件。"))]
        clear: bool,
    },
    #[command(about = tr("Require the account password again on another device.", "让另一台设备重新输入账号密码。"))]
    Kick { device: Id },
    #[command(about = tr("Remove this local account, including cached history and pending sends.", "移除本机账号、缓存历史和待发消息。"))]
    Logout {
        #[arg(long, help = tr("Skip typing the selected @username to confirm.", "无需输入选中的 @username 确认。"))]
        yes: bool,
    },
    #[command(about = tr("Revoke another device and rotate its archive access.", "撤销其他设备并轮换归档密钥。"))]
    Revoke { device: Id },
    #[command(about = tr("List active account devices.", "列出当前账号的活跃设备。"))]
    Devices,
    #[command(about = tr("Rewrap the master key after proving knowledge of the current password.", "验证旧密码后，用新密码重新包装主密钥。"))]
    Password {
        #[arg(long)]
        new_password_file: Option<PathBuf>,
    },
    #[command(about = tr("Change the public display name.", "更改公开的显示名称。"))]
    Profile { display_name: String },
    #[command(about = tr("Set a public square avatar from a local image, or remove it.", "使用本地图片设置公开方形头像，或移除头像。"))]
    Avatar {
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        path: Option<PathBuf>,
        #[arg(long, help = tr("Restore your display initial.", "恢复显示首字母。"))]
        clear: bool,
    },
    #[command(about = tr("Show the active identity and fingerprint.", "显示当前身份和指纹。"))]
    Whoami,
    #[command(about = tr("Look up an exact username and pin its fingerprint.", "精确查找用户名并固定指纹。"))]
    Lookup { username: String },
    #[command(about = tr("Compare a fingerprint obtained through an independent channel.", "比对通过独立渠道获取的指纹。"))]
    Verify {
        username: String,
        #[arg(allow_hyphen_values = true)]
        fingerprint: String,
    },
    #[command(about = tr("Retry any pending envelope and pull new messages.", "重试待发消息并拉取新消息。"))]
    Sync,
    #[command(about = tr("List rooms and requests.", "列出房间、私聊请求和群邀请。"))]
    Rooms,
    #[command(about = tr("Inspect a room roster.", "查看房间成员。"))]
    Members { room: Id },
    #[command(about = tr("Open a private room and optionally send its first text.", "发起私聊，可同时发送第一条文本消息。"))]
    Dm {
        username: String,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
    },
    #[command(about = tr("Create a group. Invite members separately.", "创建群组，成员需另行邀请。"))]
    Group { name: String },
    #[command(about = tr("Invite an account to a group you own.", "邀请用户加入自己管理的群组。"))]
    Invite { room: Id, username: String },
    #[command(about = tr("Accept a private request or group invitation.", "接受私聊请求或群邀请。"))]
    Accept { room: Id },
    #[command(about = tr("Block a private conversation.", "屏蔽私聊。"))]
    Block { room: Id },
    #[command(about = tr("Decline a group invitation.", "拒绝群邀请。"))]
    Decline { room: Id },
    #[command(about = tr("Leave a group.", "退出群组。"))]
    Leave { room: Id },
    #[command(about = tr("Remove a group member or cancel an invitation.", "移除群成员或撤回邀请。"))]
    Remove { room: Id, username: String },
    #[command(about = tr("Transfer ownership to a group member.", "将群主身份转让给另一位成员。"))]
    Transfer { room: Id, username: String },
    #[command(about = tr("Rename a group.", "修改群名。"))]
    Rename { room: Id, name: String },
    #[command(about = tr("Close the group for everyone.", "解散群组。"))]
    Dissolve { room: Id },
    #[command(about = tr("Recall one of your own messages in a room.", "撤回自己在房间内发送的消息。"))]
    Recall { room: Id, position: u64 },
    #[command(about = tr("Send text. With no text argument, read up to 1 MiB from stdin.", "发送文本。若省略文本参数，则从标准输入读取最多 1 MiB。"))]
    Send {
        room: Id,
        #[arg(long, help = tr("Reply to this local message number.", "回复本机指定编号的消息。"))]
        reply_to: Option<u64>,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
    },
    #[command(about = tr("Upload a file. Images are detected from decoded bytes by default.", "上传文件，默认根据内容解码识别图片。"))]
    SendFile {
        room: Id,
        path: PathBuf,
        #[arg(help = tr("Suppress inline previews, including for recognized images.", "按普通文件发送，关闭图片预览。"))]
        #[arg(long)]
        as_file: bool,
        #[arg(long, help = tr("Reply to this local message number.", "回复本机指定编号的消息。"))]
        reply_to: Option<u64>,
    },
    #[command(about = tr("Upload a verified image with an encrypted thumbnail.", "上传可解码的图片及其加密缩略图。"))]
    SendImage {
        room: Id,
        path: PathBuf,
        #[arg(long, help = tr("Reply to this local message number.", "回复本机指定编号的消息。"))]
        reply_to: Option<u64>,
    },
    #[command(about = tr("Save a file or image from a history position. Never overwrite an existing path.", "按历史消息编号保存文件或图片，禁止覆盖已有文件。"))]
    Download {
        room: Id,
        position: u64,
        destination: PathBuf,
    },
    #[command(about = tr("Print authenticated messages, newest page first, in delivery order.", "按投递顺序显示通过验证的消息，从最新一页开始。"))]
    History {
        room: Id,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long)]
        offline: bool,
    },
    #[command(about = tr("Launch the interactive client.", "打开交互式终端客户端。"))]
    Tui,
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
            let repeat = Zeroizing::new(rpassword::prompt_password(tr(
                "Confirm password: ",
                "确认密码：",
            ))?);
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
async fn main() -> std::process::ExitCode {
    let opts = match Options::try_parse() {
        Ok(opts) => opts,
        Err(err) if i18n::zh() => {
            let message = i18n::clap_message(&err.to_string());
            if err.use_stderr() {
                eprint!("{message}");
            } else {
                print!("{message}");
            }
            return std::process::ExitCode::from(err.exit_code() as u8);
        }
        Err(err) => err.exit(),
    };
    match start(opts).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            if i18n::zh() {
                eprintln!("错误：{}", clean(&i18n::error(&err)));
            } else {
                eprintln!("Error: {}", clean(&format!("{err:#}")));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

async fn start(mut opts: Options) -> Result<()> {
    let command = opts.command.take().unwrap_or(Command::Tui);
    if let Command::Update { check, yes } = command {
        return update::command(check, yes).await;
    }
    let root = opts.dir.take().map_or_else(default_dir, Ok)?;
    let server = opts.server.as_deref().unwrap_or(LOCAL_SERVER);
    let ca = opts.ca.as_deref();
    let pw_file = opts.password_file.as_deref();
    let reset = matches!(command, Command::Recover(_));
    match command {
        Command::Tui => {
            return tui::run(
                &root,
                opts.server.as_deref(),
                opts.account.as_deref(),
                ca,
                pw_file,
                opts.auto_update,
            )
            .await;
        }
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
            let address = email.map_or_else(|| prompt(tr("Email", "邮箱")), Ok)?;
            let invitation = if let Some(path) = invite_file {
                secret(Some(&path), "", false)?
            } else if settings.open_registration {
                Zeroizing::new(String::new())
            } else {
                ensure!(!otp_stdin, "this server requires --invite-file");
                secret(None, tr("Invitation: ", "邀请码："), false)?
            };
            let token = transport.request_otp(&address, &invitation).await?;
            let otp = if otp_stdin {
                Zeroizing::new(prompt(tr("Verification code", "验证码"))?)
            } else {
                secret(None, tr("Verification code: ", "验证码："), false)?
            };
            let ticket = transport.verify_otp(token, &otp).await?;
            let name = username.map_or_else(|| prompt(tr("Username", "用户名")), Ok)?;
            let directory = profile_path(&root, server, &name)?;
            let display = match display_name {
                Some(name) => name,
                None if otp_stdin => name.clone(),
                None => prompt(tr(
                    "Display name (blank for username)",
                    "显示名称（留空以使用用户名）",
                ))?,
            };
            let password = secret(
                pw_file,
                tr("New account password: ", "新的账号密码："),
                true,
            )?;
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
            println!(
                "{}",
                trf!(
                    "Registered @{} on {}",
                    "已注册 @{}，设备 {}",
                    c.username(),
                    c.device()
                )
            );
            return Ok(());
        }
        Command::Login(device) | Command::Recover(device) => {
            let name = &device.username;
            let directory = profile_path(&root, server, name)?;
            let password = secret(pw_file, tr("Account password: ", "账号密码："), false)?;
            let mut client = if !reset && directory.join("device.vault").is_file() {
                Client::login(&directory, password.as_bytes(), ca).await?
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
                "{}",
                trf!(
                    "@{} on {} with {count} new messages",
                    "已登录 @{}，设备 {}，{count} 条新消息",
                    client.username(),
                    client.device()
                )
            );
            return Ok(());
        }
        _ => {}
    }
    let info = select_profile(
        &profiles(&root)?,
        opts.server.as_deref(),
        opts.account.as_deref(),
    )?
    .context("no local account. Run chat register or chat login USER")?;
    if matches!(command, Command::Lock) {
        info.lock(&root)?;
        println!("{}", trf!("Locked @{}", "已锁定 @{}", info.username));
        return Ok(());
    }
    if let Command::Cache { clear } = command {
        println!("{}", i18n::cache(info.cache(&root, clear)?));
        return Ok(());
    }
    if let Command::Logout { yes } = command {
        let handle = format!("@{}", info.username);
        if !yes {
            let answer = prompt(&trf!(
                "Remove local history and pending sends on {}. Type {handle} to confirm",
                "将移除 {} 对应的本机历史与待发消息。输入 {handle} 确认",
                info.server
            ))?;
            ensure!(answer == handle, "logout cancelled");
        }
        info.logout(&root)?;
        println!(
            "{}",
            trf!(
                "Logged out {handle} on this machine",
                "已在本机登出 {handle}"
            )
        );
        return Ok(());
    }
    let dir = info.directory;
    let offline = matches!(command, Command::History { offline: true, .. });
    if pw_file.is_none()
        && !offline
        && !matches!(command, Command::Password { .. })
        && let Some(client) = Client::resume(&dir, ca).await?
    {
        return run(client, command).await;
    }
    let password = secret(pw_file, tr("Account password: ", "账号密码："), false)?;
    let mut c = if offline {
        Client::open_offline(&dir, password.as_bytes(), ca)?
    } else {
        Client::open(&dir, password.as_bytes(), ca).await?
    };
    match command {
        Command::Password { new_password_file } => {
            let new = secret(
                new_password_file.as_deref(),
                tr("New account password: ", "新的账号密码："),
                true,
            )?;
            c.change_password(password.as_bytes(), new.as_bytes())
                .await?;
            println!("{}", tr("Password changed", "密码已更改"));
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
        Command::Kick { device } => {
            c.sync().await?;
            c.kick(device).await?;
            println!("{}", trf!("Signed out {device}", "已踢出设备 {device}"));
        }
        Command::Revoke { device } => {
            c.revoke(device).await?;
            println!("{}", trf!("Revoked {device}", "已撤销设备 {device}"));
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
        Command::Avatar { path, .. } => {
            c.set_avatar(path).await?;
            println!("{}", tr("Public avatar updated", "公开头像已更新"));
        }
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
            println!("{}", trf!("Verified @{username}", "已核验 @{username}"));
        }
        Command::Sync => {
            c.resume_transfer().await?;
            let count = c.sync().await?;
            println!("{}", trf!("{count} new messages", "{count} 条新消息"));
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
            reply_to,
        } => {
            let kind = if as_file {
                FileKind::File
            } else {
                FileKind::Auto
            };
            println!("{}", c.send_file(room, &path, kind, reply_to).await?);
        }
        Command::SendImage {
            room,
            path,
            reply_to,
        } => {
            println!(
                "{}",
                c.send_file(room, &path, FileKind::Image, reply_to).await?
            )
        }
        Command::Download {
            room,
            position,
            destination,
        } => {
            c.sync().await?;
            let n = c.download(room, position, &destination).await?;
            println!("{}", trf!("Saved {n} bytes", "已保存 {n} 字节"));
        }
        Command::Send {
            room,
            text,
            reply_to,
        } => println!("{}", c.send_text(room, &read_text(text)?, reply_to).await?),
        Command::Recall { room, position } => {
            c.recall(room, position).await?;
            println!("{}", trf!("Recalled #{position}", "已撤回 #{position}"));
        }
        Command::History {
            room,
            offset,
            limit,
            offline,
        } => {
            if !offline {
                c.sync().await?;
            }
            let rows = c.history(room, offset, limit)?;
            for line in &rows {
                let reply = if line.reply_to.is_some() {
                    c.quoted(line)?.map_or_else(
                        || tr("↪ [unavailable] ", "↪ [不可见] ").into(),
                        |target| format!("↪ #{} {} ", target.position, c.handle(target.user)),
                    )
                } else {
                    String::new()
                };
                println!(
                    "{}\t{}\t{reply}{}",
                    line.position,
                    c.handle(line.user),
                    if c.recalled(line.position) {
                        tr("[recalled]", "[已撤回]").into()
                    } else {
                        clean(&line.content.display()?).replace('\n', "\n\t\t")
                    }
                );
            }
            if offset == 0 && !rows.is_empty() {
                if offline {
                    c.mark_read(room)?;
                } else {
                    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
                    if let Err(e) = c.send_read(room, &ids).await {
                        eprintln!(
                            "{}",
                            trf!(
                                "Read receipt failed ({})",
                                "已读回执发送失败（{}）",
                                i18n::error(&e)
                            )
                        );
                    }
                }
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
