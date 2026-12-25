//! The folder pane: Outlook's folders first, then the user's own, children indented.

use app_mail_state::MailState;
use app_ui_kit::widgets::icon;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use graph::WellKnownFolder;
use mail::FolderRow;

use crate::theme;

pub(crate) const FOLDER_PANE_WIDTH: f32 = 220.;
const ROW_HEIGHT: f32 = 32.;
const INDENT: f32 = 14.;

pub(crate) fn folder_icon(folder: Option<WellKnownFolder>) -> IconName {
    match folder {
        Some(WellKnownFolder::Inbox) => IconName::Inbox,
        Some(WellKnownFolder::Drafts) => IconName::FilePen,
        Some(WellKnownFolder::Sent) => IconName::Send,
        Some(WellKnownFolder::Archive) => IconName::Archive,
        Some(WellKnownFolder::Deleted) => IconName::Trash,
        Some(WellKnownFolder::Junk) => IconName::ShieldAlert,
        None => IconName::Folder,
    }
}

/// The number next to a folder: unread mail, or for Drafts every draft, like Outlook.
pub(crate) fn folder_count(folder: &FolderRow) -> Option<u32> {
    let count = if folder.well_known == Some(WellKnownFolder::Drafts) {
        folder.total
    } else {
        folder.unread
    };
    (count > 0).then_some(count)
}

pub(crate) fn folder_pane(
    mail: &Entity<MailState>,
    on_open: impl Fn(&mut App) + Clone + 'static,
    cx: &App,
) -> Div {
    let state = mail.read(cx);
    let current = state.folder().map(|folder| folder.id.clone());
    let rows = state.folders().iter().map(|folder| {
        let selected = current.as_deref() == Some(folder.id.as_str());
        folder_row(mail, folder, selected, on_open.clone())
    });
    v_flex()
        .debug_selector(|| "mail/folders".into())
        .w(px(FOLDER_PANE_WIDTH))
        .h_full()
        .flex_none()
        .border_r_1()
        .border_color(theme::border())
        .child(
            v_flex()
                .id("mail-folder-rows")
                .flex_1()
                .min_h_0()
                .py(px(6.))
                .children(rows)
                .overflow_y_scrollbar(),
        )
}

fn folder_row(
    mail: &Entity<MailState>,
    folder: &FolderRow,
    selected: bool,
    on_open: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    let count = folder_count(folder);
    let unread = folder.unread > 0 && folder.well_known != Some(WellKnownFolder::Drafts);
    let id = folder.id.clone();
    let mail = mail.clone();
    let selector = format!("mail/folder/{}", folder.name);
    h_flex()
        .id(SharedString::from(format!("mail-folder-{}", folder.id)))
        .debug_selector(move || selector)
        .h(px(ROW_HEIGHT))
        .flex_none()
        .mx(px(6.))
        .pl(px(10. + folder.depth as f32 * INDENT))
        .pr(px(10.))
        .gap(px(10.))
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .when(selected, |row| row.bg(theme::selection()))
        .when(!selected, |row| row.hover(|row| row.bg(theme::row_hover())))
        .child(icon(
            folder_icon(folder.well_known),
            16.,
            if selected {
                theme::accent_text()
            } else {
                theme::text_muted()
            },
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .when(unread || selected, |name| {
                    name.font_weight(FontWeight::SEMIBOLD)
                })
                .text_color(theme::text())
                .child(folder.name.clone()),
        )
        .when_some(count, |row, count| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .when(unread, |count| {
                        count
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent_text())
                    })
                    .when(!unread, |count| count.text_color(theme::text_muted()))
                    .child(count.to_string()),
            )
        })
        .on_click(move |_, _, cx| {
            mail.update(cx, |mail, cx| mail.open_folder(id.clone(), cx));
            on_open(cx);
        })
}
