//! Terminal onboarding. The identity form is reachable only with a verified
//! email ticket. Going back invalidates local tickets and clears secret fields.
use super::colors;
use super::{
    Editor, Event, EventStream, KeyCode, KeyEventKind, Mod, StreamExt,
    render::{panel, truncate},
};
use crate::{
    LOCAL_SERVER,
    i18n::{error, tr, trf},
};
use anyhow::{Context, Result, ensure};
use chat_client::{Client, ProfileInfo, Setup, Transport, profile_path, profiles, select_profile};
use chat_protocol::{
    api::{RegistrationTicket, Token},
    unsafe_char,
};
use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Margin, Rect},
    style::{Color, Stylize},
    widgets::{Block, Paragraph, Wrap},
};
use std::{collections::BTreeMap, path::Path};
use unicode_width::UnicodeWidthStr;
use zeroize::{Zeroize, Zeroizing};

pub(super) struct Launch<'a> {
    pub root: &'a Path,
    pub server: Option<&'a str>,
    pub account: Option<&'a str>,
    pub ca: Option<&'a Path>,
    pub password_file: Option<&'a Path>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    Server,
    User,
    Password,
    Confirm,
    Email,
    Invite,
    Code,
    Display,
    Device,
}
use Field::*;

impl Field {
    fn secret(self) -> bool {
        matches!(self, Password | Confirm | Invite | Code)
    }
    fn label(self) -> &'static str {
        match self {
            Server => tr("Server", "服务器"),
            User => tr("Username", "用户名"),
            Password => tr("Password", "密码"),
            Confirm => tr("Confirm password", "确认密码"),
            Email => tr("Email", "邮箱"),
            Invite => tr("Invitation code", "邀请码"),
            Code => tr("Verification code", "验证码"),
            Display => tr("Display name", "显示名称"),
            Device => tr("Device name", "设备名称"),
        }
    }
    fn hint(self) -> &'static str {
        match self {
            Server => "https://chat.example.org",
            User => tr("Case-sensitive", "区分大小写"),
            Email => "name@example.org",
            Invite => tr("Leave blank for open registration", "开放注册时留空"),
            Code => tr("6 digits from your email", "邮件中的 6 位数字"),
            Display => tr("Public · defaults to username", "公开显示，留空使用用户名"),
            Device => "Terminal",
            Password => tr("Account password", "账号密码"),
            Confirm => tr("Repeat your password", "再次输入密码"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Accounts,
    Login,
    Register,
    Verify,
    Identity,
}
impl Screen {
    fn fields(self) -> &'static [Field] {
        match self {
            Self::Login => &[Server, User, Password],
            Self::Register => &[Server, Email, Invite],
            Self::Verify => &[Code],
            Self::Identity => &[User, Display, Device, Password, Confirm],
            Self::Accounts => &[],
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Login => tr("Sign in", "登录"),
            Self::Register => tr("Register · 1/3", "注册 · 1/3"),
            Self::Verify => tr("Verify email · 2/3", "验证邮箱 · 2/3"),
            Self::Identity => tr("Create identity · 3/3", "创建身份 · 3/3"),
            Self::Accounts => tr("Choose an account", "选择账号"),
        }
    }
    fn submit_label(self) -> &'static str {
        match self {
            Self::Login => tr("Sign in", "登录"),
            Self::Register => tr("Send code", "发送验证码"),
            Self::Verify => tr("Verify", "验证"),
            Self::Identity => tr("Create account", "创建账号"),
            Self::Accounts => tr("Open", "打开"),
        }
    }

    fn alternate(self) -> (Screen, &'static str) {
        match self {
            Self::Login => (Self::Register, tr("Register", "注册")),
            Self::Accounts | Self::Register => (Self::Login, tr("Sign in", "登录")),
            Self::Verify | Self::Identity => (Self::Register, tr("Start over", "重新开始")),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Focus(usize),
    Open(usize),
    Lock(usize),
    Logout(usize),
    Cancel,
    Confirm,
    Go(Screen),
    Submit,
}

struct Form {
    screen: Screen,
    profiles: Vec<ProfileInfo>,
    focus: usize,
    entries: BTreeMap<Field, Editor>,
    token: Option<Token>,
    ticket: Option<RegistrationTicket>,
    issue: Option<String>,
    hits: Vec<(Rect, Action)>,
    logout: Option<usize>,
    lock: Option<usize>,
    resume: bool,
    hover: Option<(u16, u16)>,
}

impl Form {
    fn new(opts: &Launch<'_>, first: bool) -> Result<Self> {
        let accounts = profiles(opts.root)?;
        let mut form = Self {
            screen: Screen::Login,
            profiles: accounts,
            focus: 1,
            entries: BTreeMap::new(),
            token: None,
            ticket: None,
            issue: None,
            hits: vec![],
            logout: None,
            lock: None,
            resume: false,
            hover: None,
        };
        form.entries
            .insert(Server, Editor::from(opts.server.unwrap_or(LOCAL_SERVER)));
        if let Some(name) = opts.account {
            form.entries.insert(User, Editor::from(name));
            form.focus = 2;
        }
        if !form.profiles.is_empty() {
            if first && let Ok(Some(p)) = select_profile(&form.profiles, opts.server, opts.account)
            {
                form.use_profile(&p);
            } else if !first || opts.account.is_none() || opts.server.is_none() {
                form.change(Screen::Accounts);
            }
        }
        Ok(form)
    }

    fn use_profile(&mut self, p: &ProfileInfo) {
        self.change(Screen::Login);
        self.resume = p.remembered();
        self.entries
            .insert(Server, Editor::from(p.server.trim_end_matches('/')));
        self.entries.insert(User, Editor::from(&p.username));
        self.focus = 2;
    }

    fn change(&mut self, screen: Screen) {
        self.screen = screen;
        self.logout = None;
        self.lock = None;
        self.resume = false;
        self.issue = None;
        self.focus = match screen {
            Screen::Register | Screen::Login => 1,
            _ => 0,
        };
        self.entries.retain(|key, _| matches!(key, Server | Email));
        if screen != Screen::Verify {
            self.token = None;
        }
        if screen != Screen::Identity {
            self.ticket = None;
        }
    }

    fn value(&self, key: Field) -> &str {
        self.entries.get(&key).map_or("", |e| e.text.trim())
    }

    fn action(&mut self, action: Action) -> bool {
        self.issue = None;
        match action {
            Action::Go(to) => self.change(to),
            Action::Lock(i) => {
                if self.profiles.get(i).is_some_and(ProfileInfo::remembered) {
                    self.lock = Some(i);
                    return true;
                }
            }
            Action::Logout(i) if i < self.profiles.len() => {
                self.focus = i;
                self.logout = Some(i);
            }
            Action::Logout(_) => {}
            Action::Cancel => self.logout = None,
            Action::Confirm => return self.logout.is_some(),
            Action::Focus(i) => self.focus = i,
            Action::Open(i) => {
                if let Some(p) = self.profiles.get(i).cloned() {
                    self.use_profile(&p);
                    return self.resume;
                } else {
                    self.change(if i == self.profiles.len() {
                        Screen::Login
                    } else {
                        Screen::Register
                    });
                }
            }
            Action::Submit if self.screen == Screen::Accounts => {
                return self.action(Action::Open(self.focus));
            }
            Action::Submit => return true,
        }
        false
    }

    fn navigate(&mut self, next: bool) {
        let count = if self.screen == Screen::Accounts {
            self.profiles.len() + 2
        } else {
            self.screen.fields().len()
        };
        self.focus = (self.focus + if next { 1 } else { count - 1 }) % count;
        self.issue = None;
    }

    fn input(&mut self, event: Event) -> bool {
        if let Event::Mouse(m) = event {
            self.hover = Some((m.column, m.row));
        } else if matches!(event, Event::Key(_)) {
            self.hover = None;
        }
        if self.logout.is_some() {
            return match event {
                Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                    KeyCode::Char('y' | 'Y') => true,
                    KeyCode::Esc | KeyCode::Char('n' | 'N') => self.action(Action::Cancel),
                    _ => false,
                },
                Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(&(_, action)) = self
                        .hits
                        .iter()
                        .find(|(rect, _)| rect.contains((m.column, m.row).into()))
                    {
                        self.action(action)
                    } else {
                        false
                    }
                }
                _ => false,
            };
        }
        let fields = self.screen.fields();
        let field = fields.get(self.focus).copied();
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => {
                    let next = match self.screen {
                        Screen::Login if !self.profiles.is_empty() => Screen::Accounts,
                        Screen::Verify | Screen::Identity => Screen::Register,
                        _ => Screen::Login,
                    };
                    self.change(next);
                }
                KeyCode::Delete if self.screen == Screen::Accounts => {
                    return self.action(Action::Logout(self.focus));
                }
                KeyCode::Char('l' | 'L') if self.screen == Screen::Accounts => {
                    return self.action(Action::Lock(self.focus));
                }
                KeyCode::F(2) => self.change(self.screen.alternate().0),
                KeyCode::F(3) if !self.profiles.is_empty() => self.change(Screen::Accounts),
                KeyCode::Enter if self.focus + 1 < fields.len() => self.navigate(true),
                KeyCode::Enter => return self.action(Action::Submit),
                KeyCode::Tab | KeyCode::Down => self.navigate(true),
                KeyCode::BackTab | KeyCode::Up => self.navigate(false),
                _ => {
                    if let Some(k) = field {
                        self.issue = None;
                        let e = self.entries.entry(k).or_default();
                        if matches!(key.code, KeyCode::Char(c) if !unsafe_char(c))
                            && e.text.len() >= 4096
                        {
                            self.issue = Some(tr("Field too long", "输入过长").into());
                        } else if !matches!(key.code, KeyCode::Char(c) if unsafe_char(c)) {
                            e.edit(key);
                        }
                    }
                }
            },
            Event::Paste(value) => {
                if let Some(k) = field {
                    let text = Zeroizing::new(value);
                    let line = text.trim_end_matches(['\r', '\n']);
                    let e = self.entries.entry(k).or_default();
                    if line.chars().any(unsafe_char)
                        || e.text.len().saturating_add(line.len()) > 4096
                    {
                        self.issue = Some(
                            tr(
                                "Paste a single line up to 4096 bytes",
                                "请粘贴单行内容，最多 4096 字节",
                            )
                            .into(),
                        );
                    } else {
                        self.issue = None;
                        e.insert(line);
                    }
                }
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollDown => self.navigate(true),
                MouseEventKind::ScrollUp => self.navigate(false),
                MouseEventKind::Down(MouseButton::Right) if self.screen == Screen::Accounts => {
                    if let Some(&(_, Action::Open(i))) = self
                        .hits
                        .iter()
                        .find(|(r, _)| r.contains((mouse.column, mouse.row).into()))
                    {
                        return self.action(Action::Logout(i));
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(&(rect, action)) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|(r, _)| r.contains((mouse.column, mouse.row).into()))
                    {
                        if let Action::Focus(i) = action {
                            let key = fields[i];
                            self.entries.entry(key).or_default().move_to(
                                rect.width,
                                mouse.column - rect.x,
                                key.secret(),
                            );
                        }
                        return self.action(action);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        false
    }

    async fn advance(&mut self, config: &Launch<'_>) -> Result<Option<Client>> {
        if let Some(i) = self.lock.take() {
            self.profiles[i].lock(config.root)?;
            return Ok(None);
        }
        if let Some(i) = self.logout.take() {
            self.profiles[i].logout(config.root)?;
            self.profiles = profiles(config.root)?;
            self.focus = i.min(self.profiles.len().saturating_sub(1));
            if self.profiles.is_empty() {
                self.change(Screen::Login);
            }
            return Ok(None);
        }
        if std::mem::take(&mut self.resume) {
            let directory = profile_path(config.root, self.value(Server), self.value(User))?;
            return Client::resume(&directory, config.ca)
                .await?
                .context(tr(
                    "Session ended. Enter your password.",
                    "登录已失效，请输入密码。",
                ))
                .map(Some);
        }
        let server = self.value(Server);
        let transport = Transport::new(server, config.ca)?;
        match self.screen {
            Screen::Register => {
                let settings = transport.settings().await?;
                ensure!(
                    settings.mail_ready,
                    "email registration is not configured on this server"
                );
                ensure!(
                    settings.open_registration || !self.value(Invite).is_empty(),
                    "invitation required, expired or already used"
                );
                let token = transport
                    .request_otp(self.value(Email), self.value(Invite))
                    .await?;
                self.token = Some(token);
                self.change(Screen::Verify);
                Ok(None)
            }
            Screen::Verify => {
                let token = self.token.context("verify your email again")?;
                let ticket = transport.verify_otp(token, self.value(Code)).await?;
                self.ticket = Some(ticket);
                self.change(Screen::Identity);
                Ok(None)
            }
            Screen::Login | Screen::Identity => {
                let name = self.value(User);
                let directory = profile_path(config.root, server, name)?;
                let password = self
                    .entries
                    .get(&Password)
                    .context("empty password")?
                    .text
                    .as_bytes();
                ensure!(!password.is_empty(), "empty password");
                if self.screen == Screen::Login && directory.join("device.vault").is_file() {
                    return Ok(Some(Client::login(&directory, password, config.ca).await?));
                }
                let device = self.value(Device);
                let setup = Setup {
                    directory: &directory,
                    username: name,
                    password,
                    transport,
                    device_name: if device.is_empty() {
                        "Terminal"
                    } else {
                        device
                    }
                    .into(),
                };
                let client = if self.screen == Screen::Login {
                    setup.enroll(false).await?
                } else {
                    ensure!(
                        self.entries
                            .get(&Confirm)
                            .is_some_and(|e| e.text.as_bytes() == password),
                        "passwords do not match"
                    );
                    let display = self.value(Display);
                    setup
                        .register(
                            self.ticket.as_ref().context("verify your email again")?,
                            if display.is_empty() { name } else { display },
                        )
                        .await?
                };
                Ok(Some(client))
            }
            Screen::Accounts => Ok(None),
        }
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        if let Some(token) = &mut self.token {
            token[..].zeroize();
        }
        if let Some(ticket) = &mut self.ticket {
            ticket.proof[..].zeroize();
        }
    }
}

impl Form {
    fn draw(&mut self, f: &mut Frame<'_>, busy: bool) {
        self.hits.clear();
        let area = f.area();
        f.render_widget(
            Block::new().bg(colors().background).fg(colors().foreground),
            area,
        );
        if area.width < 32 || area.height < 12 {
            f.render_widget(
                Paragraph::new(tr(
                    "Resize to 32×12 or larger. Ctrl+C quits.",
                    "请将终端调整至 32×12 或更大。Ctrl+C 退出。",
                ))
                .fg(colors().warning)
                .wrap(Wrap { trim: true }),
                area,
            );
            return;
        }
        let w = (area.width - 2).min(70);
        if busy && self.resume {
            // A password is only needed if the online check fails. Keep the
            // form off screen while the saved session is being checked.
            let top = (area.height - 10) / 2;
            wordmark(f, area.width, top);
            let name = format!("@{}", self.value(User));
            let lines = [
                (name.as_str(), colors().foreground),
                (self.value(Server), colors().muted),
                (tr("Resuming session…", "正在恢复登录…"), colors().primary),
            ];
            for (n, (text, color)) in lines.into_iter().enumerate() {
                f.render_widget(
                    Paragraph::new(truncate(text, w as usize))
                        .fg(color)
                        .centered(),
                    Rect::new((area.width - w) / 2, top + 6 + n as u16, w, 1),
                );
            }
            return;
        }
        let rows = if self.screen == Screen::Accounts {
            (self.profiles.len() + 2).min(17)
        } else {
            self.screen.fields().len() * 3
        };
        let h = area.height.min((rows as u16 + 8).max(12));
        let art = if area.height >= h + 6 && self.logout.is_none() {
            6
        } else {
            0
        };
        let top = (area.height - h - art) / 2;
        if art != 0 {
            wordmark(f, area.width, top);
        }
        let bounds = Rect::new((area.width - w) / 2, top + art, w, h);
        let row = |n| Rect::new(bounds.x + 2, bounds.y + n, w - 4, 1);
        let title = format!("chat / {}", self.screen.title());
        f.render_widget(panel(&title).bg(colors().surface), bounds);
        if let Some(i) = self.logout {
            let p = &self.profiles[i];
            let c = colors();
            let title = tr("Log out locally?", "确认在本机登出？");
            f.render_widget(panel(title).bg(c.surface), bounds);
            f.render_widget(
                Paragraph::new(truncate(&format!("@{}", p.username), (w - 4) as usize))
                    .bold()
                    .fg(c.primary),
                row(1),
            );
            f.render_widget(
                Paragraph::new(truncate(&p.server, (w - 4) as usize)).fg(c.muted),
                row(2),
            );
            let mut warning = row(4);
            warning.height = h - 7;
            f.render_widget(
                Paragraph::new(logout_warning())
                    .wrap(Wrap { trim: true })
                    .fg(c.foreground),
                warning,
            );
            let mut x = bounds.x + 2;
            for (label, action, background) in [
                (tr("Y Log out", "Y 登出"), Action::Confirm, c.danger),
                (tr("Esc Cancel", "Esc 取消"), Action::Cancel, c.active),
            ] {
                let rect = Rect::new(x, bounds.bottom() - 2, label.width() as u16 + 2, 1);
                let fg = if matches!(action, Action::Confirm) {
                    c.primary_text
                } else {
                    c.foreground
                };
                let style = Paragraph::new(label)
                    .centered()
                    .fg(fg)
                    .bg(background)
                    .bold();
                f.render_widget(
                    if self.hover.is_some_and(|p| rect.contains(p.into())) {
                        style.underlined()
                    } else {
                        style
                    },
                    rect,
                );
                self.hits.push((rect, action));
                x += rect.width + 1;
            }
            return;
        }
        let note = match self.screen {
            Screen::Login => tr(
                "Use your username and account password.",
                "使用用户名和账号密码登录。",
            )
            .to_owned(),
            Screen::Accounts => tr(
                "Enter open · L lock · Delete or right-click to log out",
                "Enter 打开 · L 锁定 · Delete 或右键登出本机账号",
            )
            .into(),
            Screen::Register => tr(
                "Verify your email before choosing a username.",
                "验证邮箱后，再选择用户名。",
            )
            .into(),
            Screen::Verify => trf!(
                "Code sent to {} · expires in 10 minutes",
                "验证码已发送至 {}，10 分钟内有效",
                self.value(Email)
            ),
            Screen::Identity => tr(
                "Save your password. Email cannot reset it.",
                "请妥善保存密码，无法通过邮箱重置。",
            )
            .into(),
        };
        f.render_widget(
            Paragraph::new(truncate(&note, (w - 4) as usize)).fg(colors().muted),
            row(1),
        );
        let available = h - 8;
        if self.screen == Screen::Accounts {
            let count = self.profiles.len() + 2;
            let visible = usize::from(available);
            let start = self
                .focus
                .saturating_sub(visible / 2)
                .min(count.saturating_sub(visible));
            for i in start..(start + visible).min(count) {
                let line = row(3 + (i - start) as u16);
                let text = if let Some(p) = self.profiles.get(i) {
                    format!(" @{} · {}", p.username, p.server)
                } else if i == self.profiles.len() {
                    tr(" + Sign in to another account", " + 登录其他账号").into()
                } else {
                    tr(" + Register", " + 注册新账号").into()
                };
                let style = if self.hover.is_some_and(|p| line.contains(p.into())) {
                    (colors().foreground, colors().hover)
                } else if self.focus == i {
                    (colors().primary, colors().active)
                } else {
                    (colors().foreground, colors().background)
                };
                let logout = tr(" Log out ", " 登出 ");
                let lock = if self.profiles.get(i).is_some_and(ProfileInfo::remembered) {
                    tr(" Lock ", " 锁定 ")
                } else {
                    ""
                };
                let lock_width = lock.width() as u16;
                let width = if i < self.profiles.len() {
                    logout.width() as u16
                } else {
                    0
                };
                f.render_widget(
                    Paragraph::new(truncate(
                        &text,
                        line.width.saturating_sub(width + lock_width) as usize,
                    ))
                    .fg(style.0)
                    .bg(style.1),
                    line,
                );
                self.hits.push((line, Action::Open(i)));
                if lock_width > 0 {
                    let rect = Rect::new(line.right() - width - lock_width, line.y, lock_width, 1);
                    let hover = self.hover.is_some_and(|p| rect.contains(p.into()));
                    f.render_widget(
                        Paragraph::new(lock)
                            .fg(if hover {
                                colors().primary
                            } else {
                                colors().muted
                            })
                            .bg(style.1),
                        rect,
                    );
                    self.hits.push((rect, Action::Lock(i)));
                }
                if width > 0 {
                    let rect = Rect::new(line.right() - width, line.y, width, 1);
                    let hover = self.hover.is_some_and(|p| rect.contains(p.into()));
                    f.render_widget(
                        Paragraph::new(logout)
                            .fg(if hover {
                                colors().danger
                            } else {
                                colors().muted
                            })
                            .bg(style.1),
                        rect,
                    );
                    self.hits.push((rect, Action::Logout(i)));
                }
            }
        } else {
            let fields = self.screen.fields();
            let step = (available / fields.len() as u16).clamp(2, 3);
            let limit = (available / step) as usize;
            let first = (self.focus + 1).saturating_sub(limit);
            for (i, &field) in fields.iter().enumerate().skip(first).take(limit) {
                let top = 3 + (i - first) as u16 * step;
                let active = i == self.focus;
                let color = if active {
                    colors().primary
                } else {
                    colors().muted
                };
                f.render_widget(Paragraph::new(field.label()).fg(color), row(top));
                let line = row(top + 1);
                let hovered = self.hover.is_some_and(|p| line.contains(p.into()));
                f.render_widget(
                    Block::new().bg(if active {
                        colors().active
                    } else if hovered {
                        colors().hover
                    } else {
                        colors().background
                    }),
                    line,
                );
                let rect = line.inner(Margin::new(1, 0));
                let entry = self.entries.entry(field).or_default();
                let (visible, cursor) = entry.display(rect.width, field.secret());
                let (value, fg) = if visible.is_empty() {
                    (field.hint(), colors().muted)
                } else {
                    (visible.as_str(), colors().foreground)
                };
                f.render_widget(Paragraph::new(value).fg(fg), rect);
                if active && !busy {
                    f.set_cursor_position((rect.x + cursor, rect.y));
                }
                self.hits.push((rect, Action::Focus(i)));
            }
        }
        let button_row = row(h - 5);
        let alternate = self.screen.alternate();
        let mut x = button_row.x;
        let mut button = |label: &str, fg: Color, bg: Color, action| {
            let width = label.width() as u16 + 2;
            if x + width <= button_row.right() {
                let area = Rect::new(x, button_row.y, width, 1);
                let style = Paragraph::new(label).centered().fg(fg).bg(bg).bold();
                f.render_widget(
                    if self.hover.is_some_and(|p| area.contains(p.into())) {
                        style.underlined()
                    } else {
                        style
                    },
                    area,
                );
                self.hits.push((area, action));
                x += width + 1;
            }
        };
        button(
            self.screen.submit_label(),
            colors().primary_text,
            colors().primary,
            Action::Submit,
        );
        button(
            alternate.1,
            colors().foreground,
            colors().active,
            Action::Go(alternate.0),
        );
        if !self.profiles.is_empty() && self.screen != Screen::Accounts {
            button(
                tr("Accounts", "账号列表"),
                colors().foreground,
                colors().active,
                Action::Go(Screen::Accounts),
            );
        }
        let (line, fg) = if busy {
            (tr("Please wait…", "请稍候…"), colors().primary)
        } else if let Some(issue) = &self.issue {
            (issue.as_str(), colors().danger)
        } else {
            (
                tr(
                    "Tab/↑↓ · Enter · F2 switch · Ctrl+C quit",
                    "Tab/↑↓ 切换输入框 · Enter 确认 · F2 切换 · Ctrl+C 退出",
                ),
                colors().muted,
            )
        };
        let mut bottom = row(h - 3);
        bottom.height = 2;
        f.render_widget(
            Paragraph::new(line).fg(fg).wrap(Wrap { trim: true }),
            bottom,
        );
    }
}

pub(super) fn logout_warning() -> &'static str {
    tr(
        "Remove this local account, keys, history and pending sends. Other devices and the encrypted archive remain.",
        "移除本机账号、密钥、历史和待发消息。其他设备和加密归档保留。",
    )
}

fn quit(event: &Event) -> bool {
    matches!(event, Event::Key(k) if k.modifiers.contains(Mod::CONTROL) && matches!(k.code,KeyCode::Char('c'|'d')))
}

pub(super) async fn sign_in(
    terminal: &mut DefaultTerminal,
    input: &mut EventStream,
    config: &Launch<'_>,
    first: bool,
) -> Result<Option<Client>> {
    if first
        && let Some(path) = config.password_file
        && let Some(p) = select_profile(&profiles(config.root)?, config.server, config.account)?
    {
        let password = crate::secret(Some(path), "", false)?;
        return Ok(Some(
            Client::open(&p.directory, password.as_bytes(), config.ca).await?,
        ));
    }
    let mut form = Form::new(config, first)?;
    loop {
        if !form.resume {
            terminal.draw(|f| form.draw(f, false))?;
            let Some(event) = input.next().await.transpose()? else {
                return Ok(None);
            };
            if quit(&event) {
                return Ok(None);
            }
            if !form.input(event) {
                continue;
            }
        }
        terminal.draw(|f| form.draw(f, true))?;
        let result = {
            let operation = form.advance(config);
            tokio::pin!(operation);
            loop {
                tokio::select! {
                    result = &mut operation => break result,
                    event = input.next() => if event.transpose()?.is_none_or(|e|quit(&e)) {return Ok(None)}
                }
            }
        };
        match result {
            Ok(Some(client)) => return Ok(Some(client)),
            Ok(None) => {}
            Err(err) => {
                form.issue = Some(error(&err));
                if form.screen == Screen::Verify {
                    form.entries.remove(&Code);
                }
                if form.screen == Screen::Login {
                    form.entries.remove(&Password);
                    form.focus = 2;
                }
            }
        }
    }
}

// Keep the wordmark in plain ASCII so glyph width stays stable over SSH.
fn wordmark(frame: &mut Frame<'_>, width: u16, top: u16) {
    const NAME: [&str; 5] = [
        r"        __          __ ",
        r"  _____/ /_  ____ _/ /_",
        r" / ___/ __ \/ __ `/ __/",
        r"/ /__/ / / / /_/ / /_  ",
        r"\___/_/ /_/\__,_/\__/  ",
    ];
    const BUBBLE: [&str; 5] = [
        " .---------.  ",
        " |         |  ",
        " |  o o o  |  ",
        " '---.  .--'  ",
        "     |_/      ",
    ];
    let icon = if width >= 41 { 14 } else { 0 };
    let left = (width - 23 - icon) / 2;
    for (n, row) in NAME.iter().enumerate() {
        let y = top + n as u16;
        if icon > 0 {
            frame.render_widget(
                Paragraph::new(BUBBLE[n])
                    .fg(if n == 2 {
                        colors().foreground
                    } else {
                        colors().primary
                    })
                    .bold(),
                Rect::new(left, y, icon, 1),
            );
        }
        frame.render_widget(
            Paragraph::new(*row)
                .fg(if n < 3 {
                    colors().foreground
                } else {
                    colors().primary
                })
                .bold(),
            Rect::new(left + icon, y, 23, 1),
        );
    }
}
