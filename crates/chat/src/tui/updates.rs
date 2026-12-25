//! Downloads never take focus or interpret a chat keystroke as consent.
use super::{Panel, Ui, controls::Confirm};
use crate::{
    i18n::{error, tr, trf},
    update::{self, Package},
};
use anyhow::Result;
use std::time::Duration;
use tokio::{
    task::JoinSet,
    time::{self, Instant},
};

enum Change {
    Downloaded(Option<Box<Package>>),
    Installed,
}

#[derive(Default)]
pub(super) struct Updates {
    jobs: JoinSet<Result<Change>>,
    next: Option<Instant>,
    ready: Option<Box<Package>>,
    manual: bool,
    installed: bool,
    installing: bool,
}

impl Updates {
    pub(super) fn new(automatic: bool) -> Self {
        Self {
            next: automatic.then(Instant::now),
            ..Self::default()
        }
    }

    fn check(&mut self, manual: bool) {
        self.manual |= manual;
        if self.jobs.is_empty() {
            self.next = self
                .next
                .map(|_| Instant::now() + Duration::from_secs(12 * 3600));
            self.jobs
                .spawn(async { Ok(Change::Downloaded(update::download().await?.map(Box::new))) });
        }
    }

    pub(super) fn badge(&self) -> Option<String> {
        if self.installed {
            return Some(tr("Restart chat", "重启 chat").into());
        }
        if self.installing {
            return Some(tr("Installing…", "正在安装…").into());
        }
        self.ready
            .as_ref()
            .map(|p| trf!("Update {}", "更新 {}", p.version()))
    }

    /// Keep a single timer and at most one task across account switches.
    pub(super) async fn poll(&mut self) -> Option<Result<String>> {
        if self.jobs.is_empty() {
            if let Some(when) = self.next
                && self.ready.is_none()
                && !self.installed
            {
                time::sleep_until(when).await;
                self.check(false);
            } else {
                std::future::pending::<()>().await;
            }
        }
        let result = self
            .jobs
            .join_next()
            .await?
            .map_err(anyhow::Error::from)
            .and_then(|r| r);
        let manual = std::mem::take(&mut self.manual);
        self.installing = false;
        match result {
            Ok(Change::Downloaded(Some(package))) => {
                self.ready = Some(package);
                Some(Ok(tr(
                    "Update verified · /update to review",
                    "更新已校验 · 输入 /update 查看",
                )
                .into()))
            }
            Ok(Change::Installed) => {
                self.installed = true;
                Some(Ok(tr(
                    "Update installed. Restart chat.",
                    "更新已安装，请重启 chat。",
                )
                .into()))
            }
            Ok(Change::Downloaded(None)) if manual => {
                Some(Ok(tr("Already up to date", "已是最新版本").into()))
            }
            Err(e) if manual => Some(Err(e)),
            _ => None,
        }
    }

    pub(super) fn install(&mut self) {
        let Some(package) = self.ready.take() else {
            return;
        };
        self.manual = true;
        self.installing = true;
        self.jobs.spawn(async move {
            package.install().await?;
            Ok(Change::Installed)
        });
    }
}

impl Ui {
    pub(super) fn update_prompt(&mut self) {
        if let Some(package) = &self.updates.ready {
            let mut lines = package.details();
            lines.push(String::new());
            lines.push(tr("Y to install · Esc to postpone", "Y 安装 · Esc 暂缓").into());
            self.open(Panel {
                title: tr("Install client update?", "安装客户端更新？").into(),
                lines,
            });
            self.confirm = Some(Confirm::Update);
        } else if self.updates.installed || self.updates.installing {
            self.notice = self.updates.badge();
        } else {
            self.updates.check(true);
            self.notice =
                Some(tr("Checking GitHub for updates…", "正在从 GitHub 检查更新…").into());
        }
    }

    pub(super) fn updated(&mut self, event: Result<String>) {
        match event {
            Ok(message) => self.notice = Some(message),
            Err(e) => self.error = Some(trf!("Update failed ({})", "更新失败（{}）", error(&e))),
        }
    }
}
