//! Files of received mail: the list under a message, its `cid:` pictures, and saving a file
//! through the app's downloads. Network, SQLite and file writes run off the UI thread; GPUI
//! decodes the pictures in the background.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use app_base::downloads::{DownloadKey, PartFile, Replacement};
use app_base::ui_locale::tr;
use gpui_kit::*;
use graph::MailAttachment;

use crate::{BodyPart, ImageKind, MailState, error_kind};

/// `cid:` pictures kept in memory, the oldest dropped first.
const PICTURE_CACHE: usize = 32;

#[derive(Debug, Clone)]
pub enum MessageFiles {
    Loading,
    Ready(Arc<Vec<MailAttachment>>),
    Failed,
}

#[derive(Default)]
pub(crate) struct FileSlot {
    lists: HashMap<String, MessageFiles>,
    /// By message id and `cid:` url; `None` while it loads or when it cannot show.
    pictures: HashMap<(String, String), Option<Arc<Image>>>,
    picture_order: VecDeque<(String, String)>,
}

impl MailState {
    /// The files of a message, once asked for by [`Self::load_files`].
    pub fn files(&self, message_id: &str) -> Option<&MessageFiles> {
        self.files.lists.get(message_id)
    }

    /// A `cid:` picture of a message, when it has arrived.
    pub fn inline_picture(&self, message_id: &str, url: &str) -> Option<Arc<Image>> {
        self.files
            .pictures
            .get(&(message_id.to_owned(), url.to_owned()))
            .cloned()
            .flatten()
    }

    /// Loads the list of files of a message with some, then its `cid:` pictures.
    pub(crate) fn load_files(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let has_files = self
            .thread
            .iter()
            .any(|message| message.id == message_id && message.has_attachments);
        match self.files.lists.get(message_id) {
            Some(MessageFiles::Ready(_)) => return self.load_pictures(message_id, cx),
            Some(MessageFiles::Loading) => return,
            Some(MessageFiles::Failed) | None => {}
        }
        // A body can show `cid:` pictures without Outlook counting them as attachments.
        let inline_pictures = self.bodies.get(message_id).is_some_and(|body| {
            body.parts.iter().any(
                |part| matches!(part, BodyPart::Image(image) if image.kind == ImageKind::Inline),
            )
        });
        if !has_files && !inline_pictures {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let api = self.api.clone();
        let id = message_id.to_owned();
        self.files.lists.insert(id.clone(), MessageFiles::Loading);
        let loading = self.run(
            {
                let id = id.clone();
                async move { mail::message_files(api.as_deref(), &store, &id).await }
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let loaded = loading.await;
            this.update(cx, |this, cx| {
                let state = match loaded {
                    Some(Ok(files)) => MessageFiles::Ready(Arc::new(files)),
                    Some(Err(error)) => {
                        log::warn!("mail: files failed: {}", error_kind(&error));
                        MessageFiles::Failed
                    }
                    None => MessageFiles::Failed,
                };
                let ready = matches!(state, MessageFiles::Ready(_));
                this.files.lists.insert(id.clone(), state);
                if ready {
                    this.load_pictures(&id, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetches the `cid:` pictures of a message once both its body and its files are known.
    pub(crate) fn load_pictures(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let (Some(body), Some(MessageFiles::Ready(files))) = (
            self.bodies.get(message_id),
            self.files.lists.get(message_id),
        ) else {
            return;
        };
        let wanted: Vec<(String, MailAttachment)> = body
            .parts
            .iter()
            .filter_map(|part| match part {
                BodyPart::Image(image) if image.kind == ImageKind::Inline => Some(&image.url),
                _ => None,
            })
            .filter(|url| {
                !self
                    .files
                    .pictures
                    .contains_key(&(message_id.to_owned(), (*url).clone()))
            })
            .filter_map(|url| {
                let file = mail::inline_file(files, url)?;
                (file.size <= mail::INLINE_PICTURE_LIMIT && picture_format(file).is_some())
                    .then(|| (url.clone(), file.clone()))
            })
            .collect();
        for (url, file) in wanted {
            let key = (message_id.to_owned(), url);
            self.files.pictures.insert(key.clone(), None);
            let api = self.api.clone();
            let id = message_id.to_owned();
            let fetching = self.run(
                async move {
                    let bytes = mail::file_bytes(api.as_deref(), &id, &file).await?;
                    let format = picture_format(&file).unwrap_or(ImageFormat::Png);
                    mail::Result::Ok(Arc::new(Image::from_bytes(format, bytes)))
                },
                cx,
            );
            cx.spawn(async move |this, cx| {
                let fetched = fetching.await;
                this.update(cx, |this, cx| {
                    match fetched {
                        Some(Ok(picture)) => {
                            this.files.pictures.insert(key.clone(), Some(picture));
                            this.files.picture_order.push_back(key);
                            while this.files.picture_order.len() > PICTURE_CACHE {
                                if let Some(old) = this.files.picture_order.pop_front() {
                                    this.files.pictures.remove(&old);
                                }
                            }
                        }
                        Some(Err(error)) => {
                            log::warn!("mail: picture failed: {}", error_kind(&error));
                        }
                        None => {}
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Saves a file of a message to `target` through the app's downloads list.
    pub fn save_file(
        &mut self,
        message_id: &str,
        file: MailAttachment,
        target: PathBuf,
        replace: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = self.app() else {
            return;
        };
        let conv_key = self
            .thread
            .iter()
            .find(|message| message.id == message_id)
            .map(|message| message.conv_key.clone())
            .unwrap_or_default();
        let key = download_key(&conv_key, message_id, &file);
        let started = app.update(cx, |state, cx| {
            state.begin_download(key.clone(), &file.name, &tr("mail.title"), cx)
        });
        if !started {
            return;
        }
        let api = self.api.clone();
        let id = message_id.to_owned();
        let replacement = if replace {
            Replacement::confirm(&target)
        } else {
            None
        };
        let saving = self.run(
            async move {
                let bytes = mail::file_bytes(api.as_deref(), &id, &file)
                    .await
                    .map_err(|error| error_kind(&error).to_owned())?;
                let mut part = PartFile::create_at(&target, replacement)
                    .map_err(|error| error.kind().to_string())?;
                part.write(&bytes)
                    .map_err(|error| error.kind().to_string())?;
                part.finish_from(None)
                    .map_err(|error| error.kind().to_string())
            },
            cx,
        );
        cx.spawn(async move |_, cx| {
            let outcome = match saving.await {
                Some(Ok(path)) => Ok(path),
                Some(Err(kind)) => {
                    log::warn!("mail: saving a file failed: {kind}");
                    Err(tr("mail.save_failed"))
                }
                None => Err(tr("mail.save_failed")),
            };
            app.update(cx, |state, cx| state.finish_download(&key, outcome, cx));
        })
        .detach();
    }
}

/// The key of a mail file in the app's downloads list.
pub fn download_key(conv_key: &str, message_id: &str, file: &MailAttachment) -> DownloadKey {
    DownloadKey::new(conv_key, message_id, &format!("mail:{}", file.id))
}

/// Pictures GPUI can show. SVG stays out: it can name other files.
fn picture_format(file: &MailAttachment) -> Option<ImageFormat> {
    match file.content_type.to_ascii_lowercase().as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" | "image/pjpeg" => Some(ImageFormat::Jpeg),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::Webp),
        "image/bmp" => Some(ImageFormat::Bmp),
        "image/tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}
