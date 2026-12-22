//! Rows of the message list: one per conversation, newest first, as Outlook groups them.

use app_base::format::{self, Zone};
use app_ui_kit::widgets::icon;
use chrono::NaiveDate;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail::ListRow;

use crate::i18n::tr;
use crate::theme;

/// One height for every row, so the list can be a `uniform_list` of any length.
pub(crate) const ROW_HEIGHT: f32 = 76.;
pub(crate) const LIST_WIDTH: f32 = 360.;

pub(crate) fn subject_or_placeholder(subject: &str) -> String {
    if subject.trim().is_empty() {
        tr("mail.no_subject")
    } else {
        subject.to_owned()
    }
}

pub(crate) fn row_element(
    row: &ListRow,
    selected: bool,
    today: NaiveDate,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let unread = row.unread > 0;
    let time = format::list_time_label(mail::from_millis(row.received), today, Zone::Local);
    let selector = format!("mail/row/{}", row.key);
    h_flex()
        .id(SharedString::from(format!("mail-row-{}", row.key)))
        .debug_selector(move || selector)
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .px(px(6.))
        .child(
            h_flex()
                .size_full()
                .relative()
                .rounded(px(6.))
                .pl(px(14.))
                .pr(px(10.))
                .py(px(8.))
                .cursor_pointer()
                .when(selected, |row| row.bg(theme::selection()))
                .when(!selected, |row| row.hover(|row| row.bg(theme::row_hover())))
                .when(unread, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left(px(4.))
                            .top(px(10.))
                            .bottom(px(10.))
                            .w(px(3.))
                            .rounded(px(2.))
                            .bg(theme::accent()),
                    )
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(14.))
                                        .when(unread, |name| name.font_weight(FontWeight::SEMIBOLD))
                                        .text_color(theme::text())
                                        .child(row.senders.clone()),
                                )
                                .when(row.has_attachments, |line| {
                                    line.child(icon(IconName::Paperclip, 13., theme::text_muted()))
                                })
                                .when(row.high_importance, |line| {
                                    line.child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::red())
                                            .child("!"),
                                    )
                                })
                                .when(row.flagged, |line| {
                                    line.child(icon(IconName::Flag, 13., theme::red()))
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .when(unread, |subject| {
                                            subject
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::accent_text())
                                        })
                                        .when(!unread, |subject| subject.text_color(theme::text()))
                                        .child(subject_or_placeholder(&row.subject)),
                                )
                                .when(row.count > 1, |line| {
                                    line.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(theme::text_muted())
                                            .child(row.count.to_string()),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.))
                                        .text_color(if unread {
                                            theme::accent_text()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(time),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(theme::text_muted())
                                .child(row.preview.clone()),
                        ),
                ),
        )
        .on_click(on_click)
}

/// The last row while more mail loads.
pub(crate) fn loading_row() -> Stateful<Div> {
    div()
        .id("mail-list-loading")
        .h(px(ROW_HEIGHT))
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .text_color(theme::text_muted())
        .child(tr("mail.loading"))
}
