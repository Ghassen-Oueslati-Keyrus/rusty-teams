//! Mail's settings, in the reading pane: grouping, new-mail notifications, undo send and the
//! plain-text signature. They are kept in the mail database of this account.

use app_mail_state::MailState;
use app_mail_state::compose::UNDO_SEND_CHOICES;
use app_widgets::views::settings_rows::{caption, toggle_row};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::tr;
use crate::theme;

pub struct MailSettings {
    mail: Entity<MailState>,
    signature: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}

impl MailSettings {
    pub fn new(mail: Entity<MailState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = mail.read(cx).signature().to_owned();
        let signature = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(tr("mail.settings.signature_placeholder"));
            state.set_value(current, window, cx);
            state
        });
        let subscriptions = vec![
            cx.subscribe(&signature, |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.mail
                        .update(cx, |mail, cx| mail.set_signature(text, cx));
                }
            }),
            cx.observe(&mail, |_, _, cx| cx.notify()),
        ];
        MailSettings {
            mail,
            signature,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for MailSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.mail.read(cx);
        let grouped = state.grouped();
        let notify = state.notifies_new_mail();
        let agents = state.agents_read_mail();
        let undo = state.undo_send_seconds();
        let can_send = state.can_send();
        let mail = self.mail.clone();
        let undo_choices = h_flex()
            .gap(px(4.))
            .flex_wrap()
            .children(UNDO_SEND_CHOICES.iter().map(|seconds| {
                let seconds = *seconds;
                let mail = mail.clone();
                Button::new(SharedString::from(format!("mail-undo-{seconds}")))
                    .small()
                    .label(if seconds == 0 {
                        tr("mail.settings.undo_off")
                    } else {
                        format!("{seconds} s")
                    })
                    .when(seconds == undo, |button| button.outline())
                    .when(seconds != undo, |button| button.ghost())
                    .on_click(move |_, _, cx| {
                        mail.update(cx, |mail, cx| mail.set_undo_send_seconds(seconds, cx))
                    })
            }));
        v_flex()
            .debug_selector(|| "mail/settings".into())
            .w_full()
            .max_w(px(640.))
            .gap(px(4.))
            .p(px(12.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_strong())
                            .child(tr("mail.settings.title")),
                    )
                    .child(
                        Button::new("mail-settings-close")
                            .small()
                            .ghost()
                            .icon(IconName::X)
                            .tooltip(tr("mail.settings.close"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(MailSettingsEvent::Close))),
                    ),
            )
            .child(caption(tr("mail.settings.reading")))
            .child(
                toggle_row(
                    "mail-settings-grouped",
                    tr("mail.settings.grouped"),
                    tr("mail.settings.grouped_detail"),
                    theme::text_muted(),
                    grouped,
                )
                .on_click({
                    let mail = mail.clone();
                    move |_, _, cx| mail.update(cx, |mail, cx| mail.set_grouped(!grouped, cx))
                }),
            )
            .child(
                toggle_row(
                    "mail-settings-notify",
                    tr("mail.settings.notify"),
                    tr("mail.settings.notify_detail"),
                    theme::text_muted(),
                    notify,
                )
                .on_click({
                    let mail = mail.clone();
                    move |_, _, cx| {
                        mail.update(cx, |mail, cx| mail.set_notify_new_mail(!notify, cx))
                    }
                }),
            )
            .child(
                toggle_row(
                    "mail-settings-agents",
                    tr("mail.settings.agents"),
                    tr("mail.settings.agents_detail"),
                    theme::text_muted(),
                    agents,
                )
                .on_click({
                    let mail = mail.clone();
                    move |_, _, cx| {
                        mail.update(cx, |mail, cx| mail.set_agents_read_mail(!agents, cx))
                    }
                }),
            )
            .child(caption(tr("mail.settings.writing")))
            .when(can_send, |column| {
                column.child(
                    v_flex()
                        .px(px(12.))
                        .py(px(8.))
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(theme::text())
                                .child(tr("mail.settings.undo_send")),
                        )
                        .child(undo_choices),
                )
            })
            .child(
                v_flex()
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(theme::text())
                            .child(tr("mail.settings.signature")),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(theme::surface_raised())
                            .text_size(px(13.))
                            .child(
                                Textarea::new(&self.signature)
                                    .appearance(false)
                                    .bordered(false),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_faint())
                            .child(tr("mail.settings.signature_detail")),
                    ),
            )
    }
}

pub enum MailSettingsEvent {
    Close,
}

impl EventEmitter<MailSettingsEvent> for MailSettings {}
