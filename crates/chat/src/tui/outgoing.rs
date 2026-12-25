//! A bounded queue of local echoes. A message never receives a selectable
//! history position until its authenticated delivery has been recorded.
use super::session::{Focus, Job, Task};
use crate::{clean, i18n::tr};
use anyhow::{Result, ensure};
use chat_protocol::{Hash, Id};
use std::{collections::VecDeque, sync::Arc};

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Status {
    Queued,
    Sending,
    Accepted,
    Uncertain,
    Failed,
}

pub struct Echo {
    id: Id,
    pub room: Id,
    head: Hash,
    text: Arc<str>,
    pub excerpt: String,
    pub reply: Option<u64>,
    pub status: Status,
}

#[derive(Default)]
pub struct Queue(VecDeque<Echo>);

impl Queue {
    pub fn push(&mut self, room: Id, head: Hash, input: &str, reply: Option<u64>) -> Result<()> {
        ensure!(
            self.0.len() < 64
                && input.len() + self.0.iter().map(|e| e.text.len()).sum::<usize>()
                    <= 4 * 1024 * 1024,
            tr(
                "Send queue full. Your draft was kept.",
                "发送队列已满，已保留草稿。"
            )
        );
        let text = input.strip_prefix('/').unwrap_or(input);
        let excerpt = clean(&text.chars().take(256).collect::<String>()).replace('\n', " ");
        self.0.push_back(Echo {
            id: Id::new(),
            room,
            head,
            text: Arc::from(input),
            excerpt,
            reply,
            status: Status::Queued,
        });
        Ok(())
    }

    pub fn dispatch(&mut self) -> Option<Job> {
        if self
            .0
            .iter()
            .any(|e| matches!(e.status, Status::Sending | Status::Uncertain))
        {
            return None;
        }
        let echo = self.0.iter_mut().find(|e| e.status == Status::Queued)?;
        echo.status = Status::Sending;
        Some(Job {
            focus: Focus {
                room: Some(echo.room),
                skip: 0,
            },
            task: Task::Text(echo.id, echo.head, echo.text.clone()),
            reply_to: echo.reply,
        })
    }

    pub fn finish(&mut self, id: Id, accepted: bool, pending: Option<Id>) {
        if let Some(echo) = self.0.iter_mut().find(|e| e.id == id) {
            echo.status = if accepted {
                Status::Accepted
            } else if pending == Some(id) {
                Status::Uncertain
            } else {
                Status::Failed
            };
        }
    }

    pub fn reconcile(&mut self, confirmed: &[Id], pending: Option<Id>, ok: bool) {
        self.0.retain(|e| !confirmed.contains(&e.id));
        for echo in &mut self.0 {
            if echo.status == Status::Uncertain && pending != Some(echo.id) {
                echo.status = if ok { Status::Accepted } else { Status::Failed };
            }
        }
    }

    pub fn failed(&mut self, room: Option<Id>) -> Option<(String, Option<u64>)> {
        let index = self
            .0
            .iter()
            .position(|e| Some(e.room) == room && e.status == Status::Failed)?;
        let row = self.0.remove(index)?;
        Some((row.text.to_string(), row.reply))
    }

    pub fn unsent(&self) -> bool {
        self.0
            .iter()
            .any(|e| matches!(e.status, Status::Queued | Status::Sending | Status::Failed))
    }

    pub fn awaiting_echo(&self) -> bool {
        self.0.iter().any(|e| e.status == Status::Accepted)
    }

    pub fn visible(&self, room: Option<Id>) -> impl Iterator<Item = &Echo> {
        self.0.iter().rev().filter(move |e| Some(e.room) == room)
    }
}
