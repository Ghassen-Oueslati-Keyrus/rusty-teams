//! The reading pane: the selected conversation, newest message first. The newest and the
//! unread messages are open; the others show one line and open on a click, like Outlook.

use std::sync::Arc;

use app_base::format::{self, Zone};
use app_mail_state::{BodyPart, ImageKind, MailState, PreparedBody, RowAction};
use app_ui_kit::render::hooks::open_link;
use app_ui_kit::render::render_blocks;
use app_ui_kit::widgets::icon;
use chrono::Datelike as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use graph::MailAddress;
use mail::MessageDetail;
use state::agents::StartRequest;

use super::mail_files::files_element;
use super::mail_images::body_image;
use super::mail_list::subject_or_placeholder;
use crate::data::Directory;
use crate::i18n::tr;
use crate::theme;
use app_widgets::views::avatar::person_avatar;

const AVATAR: f32 = 32.;
const SMALL_AVATAR: f32 = 24.;

pub(crate) fn empty_reading_pane() -> Div {
    v_flex()
        .debug_selector(|| "mail/reading/empty".into())
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(icon(IconName::Mail, 40., theme::text_faint()))
        .child(
            div()
                .text_size(px(14.))
                .text_color(theme::text_muted())
                .child(tr("mail.select_item")),
        )
}

pub(crate) fn thread_header(thread: &[MessageDetail]) -> Div {
    let subject = thread
        .iter()
        .rev()
        .find(|message| !message.subject.trim().is_empty())
        .map_or_else(
            || tr("mail.no_subject"),
            |message| strip_prefixes(&message.subject),
        );
    div()
        .debug_selector(|| "mail/reading/subject".into())
        .px(px(20.))
        .pt(px(18.))
        .pb(px(10.))
        .text_size(px(20.))
        .line_height(px(26.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(subject)
}

/// The conversation's subject without the reply and forward prefixes of its newest message.
fn strip_prefixes(subject: &str) -> String {
    let mut rest = subject.trim();
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(prefix) = ["re:", "fw:", "fwd:", "aw:", "wg:", "tr:", "sv:", "rv:"]
            .into_iter()
            .find(|prefix| lower.starts_with(prefix))
        else {
            break;
        };
        rest = rest[prefix.len()..].trim_start();
    }
    subject_or_placeholder(rest)
}

pub(crate) struct MessageCard<'a> {
    pub mail: &'a Entity<MailState>,
    pub message: &'a MessageDetail,
    pub expanded: bool,
    pub body: Option<&'a Arc<PreparedBody>>,
    pub loading: bool,
    pub failed: bool,
    pub pictures_shown: bool,
    pub directory: &'a Directory,
}

pub(crate) fn message_card(card: MessageCard<'_>, cx: &App) -> AnyElement {
    if card.expanded {
        expanded_card(card, cx)
    } else {
        collapsed_card(card)
    }
}

fn sender_name(address: &MailAddress) -> String {
    if address.name.trim().is_empty() {
        address.address.clone()
    } else {
        address.name.clone()
    }
}

fn names(addresses: &[MailAddress]) -> String {
    addresses
        .iter()
        .map(sender_name)
        .collect::<Vec<_>>()
        .join("; ")
}

fn full_time(received: i64) -> String {
    let local = Zone::Local.at(mail::from_millis(received));
    let date = local.date_naive();
    let today = chrono::Local::now().date_naive();
    let day = if date.year() == today.year() {
        format::weekday_date_label(date)
    } else {
        format::weekday_date_year_label(date)
    };
    format!("{day} {}", format::clock_label(&local))
}

fn collapsed_card(card: MessageCard<'_>) -> AnyElement {
    let message = card.message;
    let mail = card.mail.clone();
    let id = message.id.clone();
    let today = chrono::Local::now().date_naive();
    let selector = format!("mail/message/{}", message.id);
    h_flex()
        .id(SharedString::from(format!("mail-message-{}", message.id)))
        .debug_selector(move || selector)
        .mx(px(16.))
        .px(px(12.))
        .py(px(10.))
        .gap(px(10.))
        .items_center()
        .rounded(px(8.))
        .bg(theme::surface_raised())
        .cursor_pointer()
        .hover(|card| card.bg(theme::row_hover()))
        .child(person_avatar(
            card.directory,
            None,
            &sender_name(&message.from),
            SMALL_AVATAR,
        ))
        .child(
            div()
                .flex_none()
                .max_w(px(180.))
                .truncate()
                .text_size(px(13.))
                .when(!message.is_read, |name| {
                    name.font_weight(FontWeight::SEMIBOLD)
                })
                .text_color(theme::text())
                .child(sender_name(&message.from)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .text_color(theme::text_muted())
                .child(message.preview.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(super::mail_list::row_time(message.received, today)),
        )
        .on_click(move |_, _, cx| mail.update(cx, |mail, cx| mail.toggle_expanded(&id, cx)))
        .into_any_element()
}

fn expanded_card(card: MessageCard<'_>, cx: &App) -> AnyElement {
    let message = card.message;
    let toggle = {
        let mail = card.mail.clone();
        let id = message.id.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            mail.update(cx, |mail, cx| mail.toggle_expanded(&id, cx))
        }
    };
    let selector = format!("mail/message/{}", message.id);
    let header = h_flex()
        .id(SharedString::from(format!(
            "mail-message-head-{}",
            message.id
        )))
        .gap(px(12.))
        .items_start()
        .cursor_pointer()
        .on_click(toggle)
        .child(person_avatar(
            card.directory,
            None,
            &sender_name(&message.from),
            AVATAR,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .when(message.is_draft, |line| {
                            line.child(
                                div()
                                    .flex_none()
                                    .text_size(px(13.))
                                    .text_color(theme::red())
                                    .child(tr("mail.draft")),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(sender_name(&message.from)),
                        )
                        .when(!message.from.address.is_empty(), |line| {
                            line.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme::text_muted())
                                    .child(format!("<{}>", message.from.address)),
                            )
                        }),
                )
                .when(!message.to.is_empty(), |lines| {
                    lines.child(recipient_line(&tr("mail.to"), &message.to))
                })
                .when(!message.cc.is_empty(), |lines| {
                    lines.child(recipient_line(&tr("mail.cc"), &message.cc))
                }),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .items_center()
                .when(message.has_attachments, |line| {
                    line.child(icon(IconName::Paperclip, 14., theme::text_muted()))
                })
                .when(message.flagged, |line| {
                    line.child(icon(IconName::Flag, 14., theme::red()))
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(full_time(message.received)),
                ),
        );
    let body = body_element(&card, cx);
    v_flex()
        .id(SharedString::from(format!("mail-message-{}", message.id)))
        .debug_selector(move || selector)
        .mx(px(16.))
        .p(px(16.))
        .gap(px(12.))
        .rounded(px(8.))
        .bg(theme::surface_raised())
        .child(header)
        .child(body)
        .into_any_element()
}

fn recipient_line(label: &str, addresses: &[MailAddress]) -> Div {
    h_flex()
        .gap(px(4.))
        .text_size(px(12.))
        .child(
            div()
                .flex_none()
                .text_color(theme::text_muted())
                .child(label.to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(theme::text_soft())
                .child(names(addresses)),
        )
}

fn body_element(card: &MessageCard<'_>, cx: &App) -> AnyElement {
    let message = card.message;
    let Some(body) = card.body else {
        if card.failed {
            let mail = card.mail.clone();
            let id = message.id.clone();
            return h_flex()
                .gap(px(10.))
                .items_center()
                .text_size(px(13.))
                .text_color(theme::text_muted())
                .child(tr("mail.body_failed"))
                .child(
                    Button::new(SharedString::from(format!(
                        "mail-body-retry-{}",
                        message.id
                    )))
                    .small()
                    .outline()
                    .label(tr("mail.retry"))
                    .on_click(move |_, _, cx| mail.update(cx, |mail, cx| mail.retry_body(&id, cx))),
                )
                .into_any_element();
        }
        let text = if card.loading {
            tr("mail.loading")
        } else {
            message.preview.clone()
        };
        return div()
            .text_size(px(14.))
            .text_color(theme::text_muted())
            .child(text)
            .into_any_element();
    };
    let mut column = v_flex().w_full().min_w_0().gap(px(8.));
    if body.remote_images > 0 && !card.pictures_shown {
        column = column.child(pictures_bar(card.mail, &message.id));
    }
    if body.simplified {
        column = column.child(simplified_bar(message.web_link.clone()));
    }
    let id_prefix = format!("mail-body-{}", message.id);
    let parts = body
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| match part {
            BodyPart::Blocks(blocks) => {
                render_blocks(blocks, &format!("{id_prefix}-{index}"), false, cx)
            }
            BodyPart::Image(image) => body_image(
                image,
                card.pictures_shown,
                format!("{id_prefix}-image-{index}"),
                (image.kind == ImageKind::Inline)
                    .then(|| card.mail.read(cx).inline_picture(&message.id, &image.url))
                    .flatten(),
            ),
        });
    column = column.child(
        v_flex()
            .debug_selector(|| "mail/reading/body".into())
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .text_size(px(14.))
            .text_color(theme::text())
            .children(parts),
    );
    if let Some(files) = files_element(card.mail, message, cx) {
        column = column.child(files);
    }
    if let Some(link) = message.web_link.clone().filter(|_| !body.simplified) {
        column = column.child(
            div().pt(px(4.)).child(
                Button::new(SharedString::from(format!(
                    "mail-open-outlook-{}",
                    message.id
                )))
                .small()
                .ghost()
                .icon(IconName::ExternalLink)
                .label(tr("mail.open_in_outlook"))
                .on_click(move |_, _, cx| open_link(&link, cx)),
            ),
        );
    }
    column.into_any_element()
}

fn pictures_bar(mail: &Entity<MailState>, message_id: &str) -> Div {
    let mail = mail.clone();
    let id = message_id.to_owned();
    notice_bar(IconName::ImageOff, tr("mail.pictures_blocked")).child(
        Button::new(SharedString::from(format!(
            "mail-show-pictures-{message_id}"
        )))
        .small()
        .outline()
        .label(tr("mail.show_pictures"))
        .on_click(move |_, _, cx| mail.update(cx, |mail, cx| mail.show_pictures(&id, cx))),
    )
}

fn simplified_bar(link: Option<String>) -> Div {
    notice_bar(IconName::Info, tr("mail.simplified")).when_some(link, |bar, link| {
        bar.child(
            Button::new("mail-simplified-open")
                .small()
                .outline()
                .icon(IconName::ExternalLink)
                .label(tr("mail.open_in_outlook"))
                .on_click(move |_, _, cx| open_link(&link, cx)),
        )
    })
}

pub(crate) fn notice_bar(glyph: IconName, text: String) -> Div {
    h_flex()
        .w_full()
        .gap(px(10.))
        .items_center()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(6.))
        .bg(theme::surface_raised())
        .child(icon(glyph, 16., theme::text_muted()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .text_color(theme::text_soft())
                .child(text),
        )
}

#[cfg(test)]
mod reading_tests {
    use super::strip_prefixes;

    #[test]
    fn the_thread_subject_drops_reply_prefixes() {
        let _guard = crate::i18n::locale_test_lock();
        app_base::ui_locale::apply_locale("en");
        assert_eq!(strip_prefixes("RE: FW: Release 42"), "Release 42");
        assert_eq!(strip_prefixes("Aw: Budget"), "Budget");
        assert_eq!(strip_prefixes("Re:"), "(No subject)");
        assert_eq!(strip_prefixes("Rerun the build"), "Rerun the build");
    }
}

/// Actions on the open conversation, as Outlook's reading pane offers them. None in read-only
/// mode, and no button for a move that has nowhere to go.
pub(crate) fn thread_toolbar(mail: &Entity<MailState>, cx: &App) -> Option<Div> {
    let state = mail.read(cx);
    if !state.can_triage() {
        return None;
    }
    let key = state.selected()?.to_owned();
    let row = state.rows().iter().find(|row| row.key == key);
    let unread = row.map_or_else(
        || state.thread().iter().any(|message| !message.is_read),
        |row| row.unread > 0,
    );
    let flagged = row.map_or_else(
        || state.thread().iter().any(|message| message.flagged),
        |row| row.flagged,
    );
    let action = |action: RowAction| {
        let (mail, key) = (mail.clone(), key.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            mail.update(cx, |mail, cx| mail.act(&key, action.clone(), cx))
        }
    };
    let current = state.folder().map(|folder| folder.id.clone());
    let targets: Vec<(String, String, u32)> = state
        .folders()
        .iter()
        .filter(|folder| current.as_ref() != Some(&folder.id))
        .map(|folder| (folder.id.clone(), folder.name.clone(), folder.depth))
        .collect();
    let move_menu = {
        let (mail, key) = (mail.clone(), key.clone());
        Button::new("mail-move")
            .small()
            .ghost()
            .icon(IconName::FolderInput)
            .label(tr("mail.move"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for (id, name, depth) in &targets {
                    let (mail, key, id) = (mail.clone(), key.clone(), id.clone());
                    let label = format!("{}{name}", "    ".repeat(*depth as usize));
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        mail.update(cx, |mail, cx| {
                            mail.act(&key, RowAction::MoveTo(id.clone()), cx)
                        })
                    }));
                }
                menu
            })
    };
    let archive = state.move_target(RowAction::Archive).is_some();
    let delete = state.move_target(RowAction::Delete).is_some();
    Some(
        h_flex()
            .debug_selector(|| "mail/reading/toolbar".into())
            .flex_none()
            .flex_wrap()
            .gap(px(2.))
            .px(px(12.))
            .pt(px(8.))
            .child(
                Button::new("mail-read-toggle")
                    .small()
                    .ghost()
                    .icon(if unread {
                        IconName::MailOpen
                    } else {
                        IconName::Mail
                    })
                    .label(tr(if unread {
                        "mail.mark_read"
                    } else {
                        "mail.mark_unread"
                    }))
                    .on_click(action(RowAction::Read(unread))),
            )
            .child(
                Button::new("mail-flag-toggle")
                    .small()
                    .ghost()
                    .icon(IconName::Flag)
                    .label(tr(if flagged { "mail.unflag" } else { "mail.flag" }))
                    .on_click(action(RowAction::Flag(!flagged))),
            )
            .when(archive, |bar| {
                bar.child(
                    Button::new("mail-archive")
                        .small()
                        .ghost()
                        .icon(IconName::Archive)
                        .label(tr("mail.archive"))
                        .on_click(action(RowAction::Archive)),
                )
            })
            .when(delete, |bar| {
                bar.child(
                    Button::new("mail-delete")
                        .small()
                        .ghost()
                        .icon(IconName::Trash)
                        .label(tr("mail.delete"))
                        .on_click(action(RowAction::Delete)),
                )
            })
            .child(move_menu),
    )
}

/// Reply, Reply all and Forward on the newest message of the open conversation. None in
/// read-only mode. While an answer is open under it they stay, disabled, so the toolbar does
/// not move under the pointer that just clicked Reply.
pub(crate) fn reply_bar(mail: &Entity<MailState>, answering: bool, cx: &App) -> Option<Div> {
    let state = mail.read(cx);
    if !state.can_compose() {
        return None;
    }
    let newest = state.thread().first()?;
    let source = newest.id.clone();
    let agents = agents_menu(&newest.conv_key, &source, cx);
    let answer = |kind: mail::compose::ComposeKind| {
        let (mail, source) = (mail.clone(), source.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            mail.update(cx, |mail, cx| {
                mail.start_compose(kind, Some(source.clone()), cx)
            })
        }
    };
    Some(
        h_flex()
            .debug_selector(|| "mail/reading/replies".into())
            .flex_none()
            .gap(px(2.))
            .px(px(12.))
            .pt(px(8.))
            .child(
                Button::new("mail-reply")
                    .small()
                    .ghost()
                    .icon(IconName::Reply)
                    .label(tr("mail.compose.reply"))
                    .tooltip(tr("mail.compose.reply_hint"))
                    .disabled(answering)
                    .on_click(answer(mail::compose::ComposeKind::Reply)),
            )
            .child(
                Button::new("mail-reply-all")
                    .small()
                    .ghost()
                    .icon(IconName::ReplyAll)
                    .label(tr("mail.compose.reply_all"))
                    .tooltip(tr("mail.compose.reply_all_hint"))
                    .disabled(answering)
                    .on_click(answer(mail::compose::ComposeKind::ReplyAll)),
            )
            .child(
                Button::new("mail-forward")
                    .small()
                    .ghost()
                    .icon(IconName::Forward)
                    .label(tr("mail.compose.forward"))
                    .tooltip(tr("mail.compose.forward_hint"))
                    .disabled(answering)
                    .on_click(answer(mail::compose::ComposeKind::Forward)),
            )
            .children(agents),
    )
}

/// The actions of the agents feature on the newest mail, as chats offer them on a message:
/// the agent gets this mail and the earlier ones of the conversation. None without actions.
fn agents_menu(conv_key: &str, message_id: &str, cx: &App) -> Option<AnyElement> {
    let runs = state::agents::runs_handle(cx)?;
    let settings = runs.read(cx).settings();
    let conversation_id = state::mail_share::conversation_id(conv_key);
    let entries: Vec<(String, StartRequest)> = settings
        .actions
        .iter()
        .map(|action| {
            let agent = settings
                .agents
                .iter()
                .find(|agent| agent.id == action.agent_id)
                .map(|agent| agent.name.clone())
                .unwrap_or_default();
            let label = state::agents::display_action_label(&action.label);
            let request = StartRequest {
                action_id: action.id.clone(),
                conversation_id: conversation_id.clone(),
                message_id: message_id.to_owned(),
            };
            (format!("{label} · {agent}"), request)
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    Some(
        Button::new("mail-agents")
            .small()
            .ghost()
            .icon(IconName::Bot)
            .label(tr("mail.agents"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for (label, request) in &entries {
                    let request = request.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .icon(IconName::Bot)
                            .on_click(move |_, _, cx| state::agents::delegate(request.clone(), cx)),
                    );
                }
                menu.separator().item(
                    PopupMenuItem::new(tr("message_menu.manage_actions"))
                        .on_click(|_, _, cx| state::agents::open_settings(cx)),
                )
            })
            .into_any_element(),
    )
}
