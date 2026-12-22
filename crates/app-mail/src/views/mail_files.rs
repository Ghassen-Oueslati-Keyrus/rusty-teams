//! The files under a received message. A click saves one through the app's downloads, as a
//! file in a chat does: to Downloads, or where the user picks when they asked to be asked. A
//! saved file shows in its folder.

use app_base::downloads::{self, ClickAction, DownloadState, RevealTarget};
use app_mail_state::{MailState, MessageFiles, download_key};
use app_ui_kit::widgets::icon;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use graph::MailAttachment;
use mail::MessageDetail;

use super::mail_compose::file_size;
use crate::i18n::tr;
use crate::theme;

pub(crate) fn files_element(
    mail: &Entity<MailState>,
    message: &MessageDetail,
    cx: &App,
) -> Option<AnyElement> {
    let state = mail.read(cx);
    let files = match state.files(&message.id)? {
        MessageFiles::Loading => {
            return Some(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_faint())
                    .child(tr("mail.files_loading"))
                    .into_any_element(),
            );
        }
        MessageFiles::Failed => {
            return Some(
                h_flex()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(theme::text_muted())
                    .child(icon(IconName::Paperclip, 12., theme::text_faint()))
                    .child(tr("mail.files_failed"))
                    .into_any_element(),
            );
        }
        MessageFiles::Ready(files) => files.clone(),
    };
    // Pictures shown in the text are not listed again, as in Outlook.
    let listed: Vec<MailAttachment> = files
        .iter()
        .filter(|file| !file.is_inline)
        .cloned()
        .collect();
    if listed.is_empty() {
        return None;
    }
    let app = state.app()?;
    let downloads = &app.read(cx).downloads;
    let chips = listed.into_iter().enumerate().map(|(index, file)| {
        let key = download_key(&message.conv_key, &message.id, &file);
        let progress = downloads.state(&key).cloned();
        let detail = match &progress {
            Some(DownloadState::Saving(percent)) => downloads::percent_label(*percent),
            Some(DownloadState::Saved(_)) => tr("mail.file_saved"),
            Some(DownloadState::Failed(_)) => tr("mail.save_failed"),
            None => file_size(file.size),
        };
        let mail = mail.clone();
        let message_id = message.id.clone();
        h_flex()
            .id(SharedString::from(format!(
                "mail-file-{}-{index}",
                message.id
            )))
            .debug_selector(|| "mail/reading/file".into())
            .flex_none()
            .max_w(px(280.))
            .gap(px(8.))
            .items_center()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(theme::surface())
            .cursor_pointer()
            .hover(|chip| chip.bg(theme::row_hover()))
            .child(icon(file_icon(&file), 16., theme::text_muted()))
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::text())
                            .child(file.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(match progress {
                                Some(DownloadState::Failed(_)) => theme::red(),
                                _ => theme::text_faint(),
                            })
                            .child(detail),
                    ),
            )
            .child(icon(
                match progress {
                    Some(DownloadState::Saved(_)) => IconName::FolderOpen,
                    _ => IconName::Download,
                },
                14.,
                theme::text_faint(),
            ))
            .on_click(move |_, _, cx| open_file(&mail, &message_id, file.clone(), cx))
    });
    Some(
        h_flex()
            .debug_selector(|| "mail/reading/files".into())
            .flex_wrap()
            .gap(px(6.))
            .children(chips)
            .into_any_element(),
    )
}

fn open_file(mail: &Entity<MailState>, message_id: &str, file: MailAttachment, cx: &mut App) {
    let Some(app) = mail.read(cx).app() else {
        return;
    };
    let conv_key = mail
        .read(cx)
        .thread()
        .iter()
        .find(|message| message.id == message_id)
        .map(|message| message.conv_key.clone())
        .unwrap_or_default();
    let key = download_key(&conv_key, message_id, &file);
    let current = app.read(cx).downloads.state(&key).cloned();
    match downloads::click_action(current.as_ref()) {
        ClickAction::Ignore => {}
        ClickAction::Reveal(path) if path.exists() => {
            let folder = downloads::saved_folder(&path);
            match downloads::reveal_target(&path, true, folder) {
                RevealTarget::File(path) => downloads::reveal_in_file_manager(&path),
                RevealTarget::Folder(folder) => cx.open_with_system(&folder),
            }
        }
        ClickAction::Start | ClickAction::Reveal(_) => {
            let (demo, store) = {
                let state = app.read(cx);
                (state.mode.demo, state.store.clone())
            };
            let mail = mail.clone();
            let message_id = message_id.to_owned();
            cx.spawn(async move |cx| {
                // The setting is in the app's database: read off the UI thread.
                let ask = cx
                    .background_spawn(async move { downloads::load_ask_where(&store) })
                    .await;
                let directory = if demo {
                    downloads::demo_directory()
                } else {
                    downloads::downloads_directory()
                };
                let name = downloads::free_name(&directory, &file.name);
                let (target, replace) = if ask {
                    let receiver = cx.update(|cx| cx.prompt_for_new_path(&directory, Some(&name)));
                    match receiver.await {
                        Ok(Ok(Some(target))) => {
                            let replace = target.exists();
                            (target, replace)
                        }
                        _ => return,
                    }
                } else {
                    (directory.join(name), false)
                };
                mail.update(cx, |mail, cx| {
                    mail.save_file(&message_id, file, target, replace, cx)
                });
            })
            .detach();
        }
    }
}

fn file_icon(file: &MailAttachment) -> IconName {
    let kind = file.content_type.to_ascii_lowercase();
    if kind.starts_with("image/") {
        IconName::Image
    } else if kind.contains("spreadsheet") || kind.contains("excel") || kind == "text/csv" {
        IconName::Sheet
    } else if kind.contains("zip") {
        IconName::FileArchive
    } else {
        IconName::FileText
    }
}
