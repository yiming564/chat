//! Run network operations independently of local history navigation.
//! Only this task commits verified state. One publication may be in flight
//! per device so a retry always uses the exact persisted envelope.
use super::{
    files::{self, Upload},
    session::{self, Completed, Focus, Job, Outcome, Reply, Summaries, Task, View},
};
use crate::i18n::{error, tr, trf};
use anyhow::{Context, Result, bail, ensure};
use chat_client::{Checked, Client, Draft, Publication, StagedFile, SyncBatch};
use chat_protocol::{Hash, Id};
use std::collections::VecDeque;
use tokio::{sync::mpsc, task::JoinSet};

enum TransferStep {
    Prepared(Box<StagedFile>),
    Uploaded(Result<()>),
    Saved(String),
}

struct Batch {
    files: Upload,
    room: Id,
    head: Hash,
    reply: Option<u64>,
    index: usize,
}

#[derive(Default)]
struct Transfers {
    jobs: JoinSet<Result<TransferStep>>,
    paths: Option<Batch>,
}

impl Transfers {
    fn save(&mut self, client: &Client, room: Id, line: &str) -> Result<()> {
        ensure!(
            self.jobs.is_empty(),
            tr("Transfer in progress", "正在传输文件")
        );
        let usage = tr("Use /save N PATH", "请使用 /save N PATH");
        let (pos, path) = line
            .trim()
            .split_once(' ')
            .and_then(|(_, args)| args.trim().split_once(' '))
            .context(usage)?;
        let dest = files::destination(path)?;
        let save = client.save_file(room, pos.parse().context(usage)?, dest.clone())?;
        self.jobs.spawn(async move {
            let n = save.await?;
            Ok(TransferStep::Saved(trf!(
                "Saved {n} bytes to {}",
                "已保存 {n} 字节至 {}",
                dest.display()
            )))
        });
        Ok(())
    }

    fn next_file(&mut self, client: &Client) -> Result<()> {
        let batch = self.paths.as_mut().context("missing upload")?;
        ensure!(
            client.room(batch.room)?.head == batch.head,
            "room changed during upload"
        );
        let path = batch.files.paths[batch.index].clone();
        batch.index += 1;
        let job = client.prepare_file(batch.room, path.clone(), batch.files.kind, batch.reply)?;
        self.jobs.spawn(async move {
            match job.await {
                Ok(file) => Ok(TransferStep::Prepared(Box::new(file))),
                Err(e) => bail!("{} · {}", error(&e), path.display()),
            }
        });
        Ok(())
    }

    fn resume(&mut self, client: &Client) -> bool {
        if self.jobs.is_empty()
            && let Some(job) = client.transfer()
        {
            self.jobs
                .spawn(async move { Ok(TransferStep::Uploaded(job.await)) });
            return true;
        }
        false
    }

    fn sent(&mut self, client: &Client) -> Result<Option<String>> {
        let count = if let Some(batch) = &self.paths {
            if batch.index < batch.files.paths.len() {
                self.next_file(client)?;
                return Ok(None);
            }
            batch.index
        } else {
            1
        };
        self.paths = None;
        Ok(Some(trf!(
            "Sent {count} attachment(s)",
            "已发送 {count} 个附件"
        )))
    }
}

enum Step {
    Checked(Box<Checked>),
    Posted(Publication),
}

#[derive(Default)]
struct Writer {
    steps: JoinSet<Result<Step>>,
    operation: Option<Completed>,
}

impl Writer {
    fn idle(&self) -> bool {
        self.steps.is_empty()
    }

    fn begin(&mut self, client: &Client, draft: Draft, op: Completed) -> Result<()> {
        let check = client.check_send(draft)?;
        self.operation = Some(op);
        self.lookup(check);
        Ok(())
    }

    fn lookup(&mut self, check: impl Future<Output = Result<Checked>> + Send + 'static) {
        self.steps
            .spawn(async move { Ok(Step::Checked(Box::new(check.await?))) });
    }

    fn post(&mut self, client: &Client, resume: bool) -> Result<()> {
        if resume {
            self.operation = Some(Completed::Sync { more: false });
        }
        let send = client.publish(!resume).context("missing outbox")?;
        self.steps
            .spawn(async move { Ok(Step::Posted(send.await)) });
        Ok(())
    }

    fn advance(&mut self, client: &mut Client, step: Step) -> Result<bool> {
        match step {
            Step::Checked(checked) => {
                if let Some(next) = client.stage_send(*checked)? {
                    self.lookup(next);
                } else {
                    self.post(client, false)?;
                }
                Ok(false)
            }
            Step::Posted(result) => {
                client.confirm(result)?;
                Ok(true)
            }
        }
    }
}

enum Event {
    Job(Job),
    Sync(Box<Result<SyncBatch>>),
    Outgoing(Result<Step>),
    Transfer(Result<TransferStep>),
}

async fn interactive(
    jobs: &mut mpsc::Receiver<Job>,
    writer: &mut Writer,
    files: &mut Transfers,
) -> Result<Option<Event>> {
    tokio::select! {
        job = jobs.recv() => Ok(job.map(Event::Job)),
        Some(step) = writer.steps.join_next() => Ok(Some(Event::Outgoing(step?))),
        Some(step) = files.jobs.join_next(), if writer.idle() => Ok(Some(Event::Transfer(step?))),
    }
}

pub async fn work(
    mut client: Client,
    mut focus: Focus,
    mut cache: Summaries,
    mut jobs: mpsc::Receiver<Job>,
    replies: mpsc::Sender<Reply>,
) -> Result<()> {
    let mut pulls = JoinSet::new();
    let mut writer = Writer::default();
    let mut files = Transfers::default();
    let mut waiting = VecDeque::new();
    let mut echoes = Vec::new();
    let mut refresh = false;
    let mut priority = None;
    files.resume(&client);
    loop {
        let event = if let Some(event) = priority.take() {
            event
        } else if writer.idle()
            && let Some(job) = waiting.pop_front()
        {
            Event::Job(job)
        } else {
            tokio::select! {
                event = interactive(&mut jobs, &mut writer, &mut files) => match event? {
                    Some(event) => event,
                    None => return Ok(()),
                },
                Some(batch) = pulls.join_next(), if writer.idle() || client.can_receive() => Event::Sync(Box::new(batch?)),
            }
        };
        let mut retry = None;
        let mut capture = false;
        let (kind, result) = match event {
            Event::Job(job) => {
                let room = || job.focus.room.context("choose an active room");
                match job.task {
                    Task::Sync(manual) => {
                        if manual && writer.idle() {
                            files.resume(&client);
                        }
                        if client.pending().is_some() && writer.idle() {
                            writer.post(&client, true)?;
                        } else {
                            pulls.spawn(client.fetch_sync());
                        }
                        continue;
                    }
                    Task::Read => {
                        focus = job.focus;
                        capture = true;
                        (Completed::Command, Ok(Outcome::default()))
                    }
                    Task::Save(line) => {
                        match room().and_then(|id| files.save(&client, id, &line)) {
                            Ok(()) => continue,
                            Err(e) => {
                                retry = Some(line);
                                (Completed::Transfer, Err(e))
                            }
                        }
                    }
                    Task::Upload(upload, head) => {
                        let start = room().and_then(|id| {
                            ensure!(
                                files.jobs.is_empty(),
                                tr("Transfer in progress", "正在传输文件")
                            );
                            files.paths = Some(Batch {
                                files: upload,
                                room: id,
                                head,
                                reply: job.reply_to,
                                index: 0,
                            });
                            files.next_file(&client)
                        });
                        match start {
                            Ok(()) => continue,
                            Err(e) => (Completed::Transfer, Err(e)),
                        }
                    }
                    _ if !writer.idle() => {
                        // Only operations which modify the sending device
                        // wait. Pulls, local reads and transfers stay live.
                        waiting.push_back(job);
                        continue;
                    }
                    Task::Text(id, head, input) => {
                        let text = input.strip_prefix('/').unwrap_or(&input);
                        let start = room()
                            .and_then(|room| {
                                // The recipients may have changed while another
                                // envelope was waiting for its acknowledgement.
                                ensure!(
                                    client.room(room)?.head == head,
                                    "room changed. Sync again"
                                );
                                Draft::text(room, id, text, job.reply_to)
                            })
                            .and_then(|draft| writer.begin(&client, draft, Completed::Text(id)));
                        match start {
                            Ok(()) => {
                                if focus.room == job.focus.room {
                                    focus.skip = 0;
                                }
                                echoes.push(id);
                                continue;
                            }
                            Err(e) => (Completed::Text(id), Err(e)),
                        }
                    }
                    Task::Receipt(ids) => {
                        let start =
                            room()
                                .and_then(|id| client.receipt(id, &ids))
                                .and_then(|draft| {
                                    draft
                                        .map(|d| writer.begin(&client, d, Completed::Receipt))
                                        .transpose()
                                });
                        match start {
                            Ok(Some(())) => continue,
                            result => {
                                capture = true;
                                (Completed::Receipt, result.map(|_| Outcome::default()))
                            }
                        }
                    }
                    Task::Input(text) => {
                        let result = session::submit(&mut client, &mut focus, &text).await;
                        if result.is_err() {
                            retry = Some(text);
                        }
                        capture = true;
                        refresh |= !pulls.is_empty();
                        (Completed::Command, result)
                    }
                    Task::Recall(n) => {
                        let start = room()
                            .and_then(|room| client.recall_draft(room, n))
                            .and_then(|draft| writer.begin(&client, draft, Completed::Recall(n)));
                        match start {
                            Ok(()) => continue,
                            Err(e) => (Completed::Command, Err(e)),
                        }
                    }
                }
            }
            Event::Sync(batch) => {
                // An explicit command can advance the room while a read is
                // outstanding. Never apply an old snapshot over that change.
                if std::mem::take(&mut refresh) || !client.can_receive() {
                    (
                        Completed::Sync {
                            more: client.pending().is_none(),
                        },
                        Ok(Outcome::default()),
                    )
                } else {
                    let result = async {
                        client
                            .apply_until((*batch)?, interactive(&mut jobs, &mut writer, &mut files))
                            .await
                    }
                    .await;
                    match result {
                        Ok((page, interrupted)) => {
                            if let Some(event) = interrupted {
                                priority = event?;
                                if priority.is_none() {
                                    return Ok(());
                                }
                            }
                            capture = page.changed;
                            (Completed::Sync { more: page.more }, Ok(Outcome::default()))
                        }
                        Err(e) => {
                            capture = true;
                            (Completed::Sync { more: false }, Err(e))
                        }
                    }
                }
            }
            Event::Outgoing(step) => {
                let result = step.and_then(|step| writer.advance(&mut client, step));
                if matches!(result, Ok(false)) {
                    continue;
                }
                let kind = writer.operation.take().context("missing operation")?;
                if let Completed::Text(id) = kind
                    && result.is_err()
                    && client.pending() != Some(id)
                {
                    echoes.retain(|&msg| msg != id);
                }
                match kind {
                    Completed::Sync { .. } if result.is_ok() => {
                        // Report a successful retry immediately, independently
                        // of whether the following inbox read succeeds.
                        (Completed::Sync { more: true }, Ok(Outcome::default()))
                    }
                    Completed::Transfer if result.is_ok() => match files.sent(&client) {
                        Ok(None) => continue,
                        Ok(notice) => (
                            kind,
                            Ok(Outcome {
                                notice,
                                panel: None,
                            }),
                        ),
                        Err(e) => (kind, Err(e)),
                    },
                    Completed::Recall(n) if result.is_ok() => (
                        kind,
                        Ok(Outcome {
                            notice: Some(trf!("Recalled #{n}", "已撤回 #{n}")),
                            panel: None,
                        }),
                    ),
                    _ => {
                        capture = matches!(kind, Completed::Receipt) && result.is_ok();
                        (kind, result.map(|_| Outcome::default()))
                    }
                }
            }
            Event::Transfer(step) => {
                let result = (|| match step? {
                    TransferStep::Saved(notice) => Ok(Some(notice)),
                    TransferStep::Prepared(file) => {
                        client.stage_file(*file)?;
                        ensure!(files.resume(&client), "missing upload");
                        Ok(None)
                    }
                    TransferStep::Uploaded(result) => {
                        let draft = client.transfer_draft(result)?;
                        writer.begin(&client, draft, Completed::Transfer)?;
                        Ok(None)
                    }
                })();
                match result {
                    Ok(None) => continue,
                    Ok(notice) => (
                        Completed::Transfer,
                        Ok(Outcome {
                            notice,
                            panel: None,
                        }),
                    ),
                    Err(e) => {
                        files.paths = None;
                        (Completed::Transfer, Err(e))
                    }
                }
            }
        };
        let view = capture.then(|| View::capture(&client, focus, &mut cache));
        let mut confirmed = Vec::new();
        if let Some(Ok(view)) = &view {
            focus = view.focus;
            echoes.retain(|&id| {
                if client.position(id).is_some() {
                    confirmed.push(id);
                    false
                } else {
                    true
                }
            });
        }
        // Even while retrying, a local read must not turn '?' into a check.
        let pending = client.pending();
        if replies
            .send(Reply {
                view,
                result,
                retry,
                kind,
                confirmed,
                pending,
            })
            .await
            .is_err()
        {
            return Ok(());
        }
    }
}
