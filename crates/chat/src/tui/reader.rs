//! A modal reader. Its future belongs to the open message, so closing the
//! reader or changing messages cancels pending I/O and discards stale work.
use super::colors;
use super::{
    controls::{Action, Controls},
    document::{Document, Page},
    graphics::Graphics,
    render::{panel, truncate},
    session::Message,
};
use crate::i18n::{error, tr, trf};
use anyhow::{Context, Result};
use chat_client::{Api, ORIGINAL_LIMIT, Original};
use image::DynamicImage;
use ratatui::{
    Frame,
    layout::{Margin, Rect, Size},
    style::{Color, Stylize},
    text::Line,
    widgets::{Paragraph, Wrap},
};
use ratatui_image::protocol::Protocol;
use std::{future::pending, pin::Pin, sync::Arc};
use tokio::sync::{Semaphore, watch};
use unicode_width::UnicodeWidthStr;

enum Content {
    Download(Arc<Original>),
    Document(Arc<Document>),
    Image(&'static str, Arc<DynamicImage>),
    Notice(String, Color),
}

enum Output {
    Loaded(Content),
    Page(Page),
    Picture(Protocol, &'static str),
}

type Job = Pin<Box<dyn Future<Output = Result<Output>> + Send>>;

pub struct Reader {
    pub position: u64,
    sender: String,
    timestamp: String,
    handle: String,
    file: String,
    bytes: u64,
    content: Content,
    progress: watch::Receiver<u64>,
    job: Option<Job>,
    source: bool,
    viewport: Option<Size>,
    page: Option<Page>,
    picture: Option<(Protocol, &'static str)>,
    pub height: usize,
}

// A cancelled spawn_blocking job can finish in the background. Admit just
// one expensive decoder, grammar or encoder at a time, even on rapid resizes.
async fn background(work: impl FnOnce() -> Result<Output> + Send + 'static) -> Result<Output> {
    static CPU: Semaphore = Semaphore::const_new(1);
    let permit = CPU.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .context(tr("Could not render preview", "无法渲染预览"))?
}

async fn download(file: Arc<Original>, api: Api, tx: watch::Sender<u64>) -> Result<Output> {
    let bytes = file
        .read_verified(&api, |n| {
            tx.send_replace(n);
        })
        .await?;
    tx.send_replace(file.size());
    background(move || {
        let content = if file.preview().is_some() || image::guess_format(&bytes).is_ok() {
            match chat_client::decode_image(&bytes) {
                Ok((format, image)) => Content::Image(format, Arc::new(image)),
                Err(_) if file.preview().is_some() => Content::Notice(
                    tr("Cannot decode this image within preview limits. Save the original to inspect it.",
                        "无法在预览限制内解码图片。可另存原件后查看。").into(), colors().warning),
                Err(_) => Content::Document(Arc::new(Document::file(file.name(), &bytes))),
            }
        } else {
            Content::Document(Arc::new(Document::file(file.name(), &bytes)))
        };
        Ok(Output::Loaded(content))
    }).await
}

impl Reader {
    pub fn new(message: &Message, file: &Arc<Original>) -> Self {
        let content = if file.size() > ORIGINAL_LIMIT {
            Content::Notice(
                tr(
                    "The preview limit is 64 MiB. Save the full attachment to open it locally.",
                    "预览上限为 64 MiB。可另存完整附件后在本地打开。",
                )
                .into(),
                colors().warning,
            )
        } else {
            Content::Download(file.clone())
        };
        Self {
            position: message.position,
            sender: message.heading.clone(),
            handle: message.handle.clone(),
            timestamp: message.when.full.clone(),
            file: file.name().into(),
            bytes: file.size(),
            content,
            progress: watch::channel(0).1,
            job: None,
            source: false,
            viewport: None,
            page: None,
            picture: None,
            height: 0,
        }
    }

    pub fn toggle(&mut self) {
        if let Content::Document(doc) = &self.content
            && doc.can_toggle()
        {
            self.source = !self.source;
            self.viewport = None;
        }
    }

    pub fn cycle(&mut self, graphics: &mut Graphics) {
        if matches!(self.content, Content::Image(..)) {
            graphics.cycle();
            self.viewport = None;
        }
    }

    fn prepare(&mut self, size: Size, graphics: &Graphics) {
        let size = match &self.content {
            Content::Document(_) => Size::new(size.width, 0),
            Content::Image(..) => size,
            _ => return,
        };
        if self.viewport == Some(size) {
            return;
        }
        self.viewport = Some(size);
        self.picture = None;
        self.page = None;
        self.job = None;
        match &self.content {
            Content::Document(doc) => {
                let doc = doc.clone();
                let source = self.source;
                self.job = Some(Box::pin(background(move || {
                    Ok(Output::Page(Page::layout(
                        doc,
                        size.width,
                        source,
                        colors(),
                    )))
                })));
            }
            Content::Image(_, image) => {
                if let Some(display) = graphics.renderer() {
                    let image = image.clone();
                    self.job = Some(Box::pin(background(move || {
                        let (protocol, name) = display
                            .original(&image, size)
                            .context(tr("Image encoder failed", "图片编码失败"))?;
                        Ok(Output::Picture(protocol, name))
                    })));
                }
            }
            _ => {}
        }
    }
}

pub async fn update(slot: &mut Option<Reader>, api: &Api) {
    let Some(reader) = slot else {
        return pending().await;
    };
    if reader.job.is_none()
        && let Content::Download(file) = &reader.content
    {
        let (tx, rx) = watch::channel(0);
        reader.progress = rx;
        reader.job = Some(Box::pin(download(file.clone(), api.clone(), tx)));
    }
    let Some(job) = &mut reader.job else {
        return pending().await;
    };
    let result = tokio::select! {
        output = job => output,
        Ok(()) = reader.progress.changed() => return,
    };
    reader.job = None;
    match result {
        Ok(Output::Loaded(content)) => reader.content = content,
        Ok(Output::Page(page)) => reader.page = Some(page),
        Ok(Output::Picture(protocol, name)) => reader.picture = Some((protocol, name)),
        Err(e) => {
            reader.content = Content::Notice(
                trf!(
                    "Preview unavailable · {}",
                    "无法预览 · {}",
                    crate::clean(&error(&e))
                ),
                colors().danger,
            )
        }
    }
}

impl Reader {
    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        controls: &mut Controls,
        graphics: &Graphics,
        offset: &mut usize,
    ) {
        let bounds = frame.area();
        let title = trf!(
            "Attachment #{} · {}",
            "附件 #{} · {}",
            self.position,
            self.file
        );
        let title = truncate(&title, bounds.width.saturating_sub(5) as usize);
        let hint = if bounds.width > 56 {
            tr(
                " ←/→ attachments · PgUp/PgDn · Esc close ",
                " ←/→ 切换附件 · PgUp/PgDn 翻页 · Esc 关闭 ",
            )
        } else {
            " Esc "
        };
        let block = panel(&title).title_bottom(Line::from(hint).fg(colors().muted).right_aligned());
        let inner = block.inner(bounds).inner(Margin::new(1, 0));
        frame.render_widget(block, bounds);
        let row = |y| Rect::new(inner.x, y, inner.width, 1);
        let width = usize::from(inner.width);
        let mut y = inner.y;
        let time = self.timestamp.as_str();
        let sender = if width >= time.width() + 12 {
            let mut line = Line::from(super::render::identity(
                &self.sender,
                &self.handle,
                width - time.width() - 3,
                colors().primary,
            ));
            line.push_span(format!(" · {time}").fg(colors().muted));
            line
        } else {
            let (date, detail) = if time.width() > width {
                time.split_once(' ').unwrap_or(("", time))
            } else {
                ("", time)
            };
            let suffix = if date.is_empty() {
                String::new()
            } else {
                format!(" · {date}")
            };
            let mut line = Line::from(super::render::identity(
                &self.sender,
                &self.handle,
                width.saturating_sub(suffix.width()),
                colors().primary,
            ));
            line.push_span(suffix.fg(colors().muted));
            frame.render_widget(line, row(y));
            y += 1;
            Line::from(detail).fg(colors().muted)
        };
        frame.render_widget(Paragraph::new(sender), row(y));
        y += 1;
        {
            let bytes = self.bytes;
            let info = match &self.content {
                Content::Document(doc) => doc.label.clone(),
                Content::Image(format, image) => {
                    let renderer = self
                        .picture
                        .as_ref()
                        .map_or(graphics.current(), |(_, kind)| *kind);
                    format!("{format} {}×{} · {renderer}", image.width(), image.height())
                }
                _ => String::new(),
            };
            let mut label = trf!("{bytes} bytes", "{bytes} 字节");
            if !info.is_empty() {
                label.push_str(&format!(" · {info}"));
            }
            frame.render_widget(
                Paragraph::new(truncate(&label, width)).fg(colors().muted),
                row(y),
            );
            y += 1;
        }
        if let Content::Document(doc) = &self.content
            && doc.clipped
        {
            frame.render_widget(
                Paragraph::new(tr(
                    "Partial preview · Save as for the complete file",
                    "仅预览部分内容 · 可另存完整文件",
                ))
                .fg(colors().warning),
                row(y),
            );
            y += 1;
        }
        if inner.height >= 10 {
            y += 1;
        }
        let footer = row(inner.bottom() - 1);
        let area = Rect::new(inner.x, y, inner.width, footer.y.saturating_sub(y));
        self.height = area.height as usize;
        self.prepare(area.as_size(), graphics);
        self.buttons(frame, controls, footer);
        match &self.content {
            Content::Download(original) => {
                let bytes = *self.progress.borrow();
                let done = (bytes * 100).checked_div(original.size()).unwrap_or(100);
                let state = if done == 100 {
                    tr("Decoding…", "解码中…").into()
                } else {
                    trf!(
                        "Downloading and verifying · {done}%",
                        "下载并校验中 · {done}%"
                    )
                };
                note(frame, area, &state, colors().primary);
            }
            Content::Notice(text, color) => note(frame, area, text, *color),
            Content::Document(_) if self.bytes == 0 => {
                note(frame, area, tr("Empty file", "空文件"), colors().muted);
            }
            Content::Document(_) if let Some(page) = &self.page => {
                *offset = (*offset).min(page.len().saturating_sub(self.height));
                let mut visible = page.visible(*offset, self.height);
                if let Some((x, y)) = controls.hover
                    && area.contains((x, y).into())
                    && let Some(line) = visible.get_mut(usize::from(y - area.y))
                {
                    Page::hover(line, usize::from(x - area.x), colors());
                }
                frame.render_widget(Paragraph::new(visible).fg(colors().foreground), area);
                if page.len() > self.height {
                    let text =
                        format!(" {}–{}/{} ", *offset + 1, *offset + self.height, page.len());
                    if text.width() + title.width() + 6 < usize::from(bounds.width) {
                        frame.render_widget(
                            Paragraph::new(text).fg(colors().muted).right_aligned(),
                            Rect::new(bounds.x + 1, bounds.y, bounds.width - 3, 1),
                        );
                    }
                }
            }
            Content::Image(..) if let Some((image, _)) = &self.picture => {
                let Size { width, height } = image.size();
                let centered = Rect::new(
                    area.x + area.width.saturating_sub(width) / 2,
                    area.y + area.height.saturating_sub(height) / 2,
                    width,
                    height,
                );
                frame.render_widget(ratatui_image::Image::new(image), centered);
            }
            Content::Image(..) if self.job.is_none() => note(
                frame,
                area,
                tr("Image display is off", "图片显示已关闭"),
                colors().muted,
            ),
            _ => note(frame, area, tr("Rendering…", "渲染中…"), colors().muted),
        }
    }

    fn buttons(&self, frame: &mut Frame<'_>, controls: &mut Controls, area: Rect) {
        let mut button = super::render::action_row(frame, controls, area);
        button(tr("Save as", "另存为"), Action::Save, true);
        button(tr("Close", "关闭"), Action::Close, false);
        match &self.content {
            Content::Document(doc) if doc.can_toggle() => {
                let label = if self.source {
                    tr("R styled", "R 排版")
                } else {
                    tr("R source", "R 源码")
                };
                button(label, Action::Source, false);
            }
            Content::Image(..) => button(tr("F4 images", "F4 图片"), Action::Images, false),
            _ => {}
        }
        button("←", Action::Earlier, false);
        button("→", Action::Later, false);
    }
}

fn note(frame: &mut Frame<'_>, area: Rect, text: &str, color: Color) {
    let rows = text.width().div_ceil(usize::from(area.width.max(1))) as u16;
    let top = area.height.saturating_sub(rows.saturating_add(1)) / 2;
    frame.render_widget(
        Paragraph::new(text)
            .fg(color)
            .centered()
            .wrap(Wrap { trim: true }),
        Rect::new(area.x, area.y + top, area.width, area.height - top),
    );
}
