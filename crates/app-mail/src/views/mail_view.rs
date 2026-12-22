//! The Mail page: folders, the message list and the reading pane, in one island like
//! Calendar. A narrower window folds the folders behind a button, and a narrow one shows the
//! list or the open conversation.

use std::ops::Range;

use app_mail_state::{LIST_PREFETCH, ListEnd, MailState, MailStatus, RowAction, mail};
use app_ui_kit::layout::{ISLAND_GAP, rail_space};
use app_ui_kit::widgets::icon;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::mail_folders::folder_pane;
use super::mail_list::{LIST_WIDTH, loading_row, row_element};
use super::mail_reading::{
    MessageCard, empty_reading_pane, message_card, notice_bar, thread_header, thread_toolbar,
};
use crate::app_state::AppState;
use crate::i18n::tr;
use crate::theme;

/// From this width of the page, folders, list and reading pane sit side by side.
const WIDE: f32 = 980.;
/// Below this width, only the list or only the open conversation shows.
const NARROW: f32 = 640.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailLayout {
    Wide,
    Medium,
    Narrow,
}

pub fn layout_for(page_width: f32) -> MailLayout {
    if page_width >= WIDE {
        MailLayout::Wide
    } else if page_width >= NARROW {
        MailLayout::Medium
    } else {
        MailLayout::Narrow
    }
}

pub struct MailView {
    state: Entity<AppState>,
    mail: Option<Entity<MailState>>,
    shown: bool,
    folders_open: bool,
    list_scroll: UniformListScrollHandle,
    reading_scroll: ScrollHandle,
    focus: FocusHandle,
    _observation: Option<Subscription>,
}

impl MailView {
    /// Cheap: the Mail state and its database wait for [`Self::set_shown`].
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        MailView {
            state,
            mail: None,
            shown: false,
            folders_open: false,
            list_scroll: UniformListScrollHandle::new(),
            reading_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _observation: None,
        }
    }

    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown && self.mail.is_none() {
            let entity = mail(&self.state, cx);
            self._observation = Some(cx.observe(&entity, |_, _, cx| cx.notify()));
            self.mail = Some(entity);
        }
        self.shown = shown;
        if let Some(mail) = &self.mail {
            mail.update(cx, |mail, cx| mail.set_visible(shown, cx));
        }
        cx.notify();
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn mail(&self) -> Option<&Entity<MailState>> {
        self.mail.as_ref()
    }

    fn list_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(mail_entity) = self.mail.clone() else {
            return Vec::new();
        };
        let today = chrono::Local::now().date_naive();
        let more = {
            let mail = mail_entity.read(cx);
            range.end + LIST_PREFETCH >= mail.rows().len() && mail.list_end() == ListEnd::More
        };
        if more {
            let loading = mail_entity.clone();
            cx.defer(move |cx| loading.update(cx, |mail, cx| mail.load_more(cx)));
        }
        let mail = mail_entity.read(cx);
        let rows = mail.rows();
        let selected = mail.selected().map(str::to_owned);
        range
            .map(|index| match rows.get(index) {
                Some(row) => {
                    let key = row.key.clone();
                    let target = mail_entity.clone();
                    let focus = self.focus.clone();
                    row_element(
                        row,
                        selected.as_deref() == Some(row.key.as_str()),
                        today,
                        move |_, window, cx| {
                            window.focus(&focus, cx);
                            target.update(cx, |mail, cx| mail.select(key.clone(), cx));
                        },
                    )
                    .into_any_element()
                }
                None => loading_row().into_any_element(),
            })
            .collect()
    }

    fn list_column(
        &self,
        mail_entity: &Entity<MailState>,
        layout: MailLayout,
        cx: &mut Context<Self>,
    ) -> Div {
        let mail = mail_entity.read(cx);
        let title = mail
            .folder()
            .map_or_else(|| tr("mail.title"), |folder| folder.name.clone());
        let unread_only = mail.unread_only();
        let rows = mail.rows().len();
        let footer = usize::from(mail.list_end() == ListEnd::Loading && rows > 0);
        let empty = rows == 0;
        let loading = empty && (mail.list_end() == ListEnd::Loading || mail.syncing_folder());
        let banner = status_banner(mail_entity, mail.status());
        let syncing = mail.syncing_folder();
        let filter = {
            let mail = mail_entity.clone();
            move |unread: bool| {
                let mail = mail.clone();
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    mail.update(cx, |mail, cx| mail.set_unread_only(unread, cx))
                }
            }
        };
        let header = v_flex()
            .flex_none()
            .child(
                h_flex()
                    .h(px(52.))
                    .pl(px(16.))
                    .pr(px(12.))
                    .gap(px(6.))
                    .items_center()
                    .when(layout != MailLayout::Wide, |header| {
                        header.child(
                            Button::new("mail-folders-toggle")
                                .small()
                                .ghost()
                                .icon(IconName::PanelLeft)
                                .tooltip(tr("mail.folders"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.folders_open = !this.folders_open;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "mail/list/title".into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .when(syncing, |header| {
                        header.child(icon(IconName::RefreshCw, 14., theme::text_faint()))
                    }),
            )
            .child(
                h_flex()
                    .px(px(12.))
                    .pb(px(8.))
                    .gap(px(4.))
                    .child(
                        Button::new("mail-filter-all")
                            .small()
                            .when(unread_only, |button| button.ghost())
                            .when(!unread_only, |button| button.outline())
                            .label(tr("mail.all_filter"))
                            .on_click(filter(false)),
                    )
                    .child(
                        Button::new("mail-filter-unread")
                            .small()
                            .when(unread_only, |button| button.outline())
                            .when(!unread_only, |button| button.ghost())
                            .label(tr("mail.unread_filter"))
                            .on_click(filter(true)),
                    ),
            )
            .children(banner);
        let body = if empty {
            v_flex()
                .debug_selector(|| "mail/list/empty".into())
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_size(px(13.))
                .text_color(theme::text_muted())
                .child(icon(IconName::Inbox, 32., theme::text_faint()))
                .child(if loading {
                    tr("mail.loading")
                } else if unread_only {
                    tr("mail.empty_unread")
                } else {
                    tr("mail.empty_folder")
                })
                .into_any_element()
        } else {
            uniform_list(
                "mail-list",
                rows + footer,
                cx.processor(|this, range, _, cx| this.list_rows(range, cx)),
            )
            .track_scroll(&self.list_scroll)
            .flex_1()
            .w_full()
            .into_any_element()
        };
        v_flex()
            .debug_selector(|| "mail/list".into())
            .h_full()
            .min_w_0()
            .map(|column| match layout {
                MailLayout::Narrow => column.flex_1(),
                _ => column.w(px(LIST_WIDTH)).flex_none(),
            })
            .when(layout != MailLayout::Narrow, |column| {
                column.border_r_1().border_color(theme::border())
            })
            .child(header)
            .child(body)
    }

    fn reading_pane(
        &self,
        mail_entity: &Entity<MailState>,
        layout: MailLayout,
        cx: &mut Context<Self>,
    ) -> Div {
        let mail = mail_entity.read(cx);
        let pane = v_flex()
            .debug_selector(|| "mail/reading".into())
            .flex_1()
            .min_w_0()
            .h_full();
        if mail.selected().is_none() || mail.thread().is_empty() {
            return pane.child(empty_reading_pane());
        }
        let directory = &self.state.read(cx).directory;
        let cards: Vec<AnyElement> = mail
            .thread()
            .iter()
            .map(|message| {
                message_card(
                    MessageCard {
                        mail: mail_entity,
                        message,
                        expanded: mail.is_expanded(&message.id),
                        body: mail.body(&message.id),
                        loading: mail.is_loading_body(&message.id),
                        failed: mail.body_failed(&message.id),
                        pictures_shown: mail.pictures_shown(&message.id),
                        directory,
                    },
                    cx,
                )
            })
            .collect();
        let toolbar = thread_toolbar(mail_entity, cx);
        pane.when(layout == MailLayout::Narrow, |pane| {
            pane.child(
                h_flex().px(px(8.)).pt(px(8.)).child(
                    Button::new("mail-back")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .label(tr("mail.back"))
                        .on_click({
                            let mail = mail_entity.clone();
                            move |_, _, cx| mail.update(cx, |mail, cx| mail.clear_selection(cx))
                        }),
                ),
            )
        })
        .children(toolbar)
        .child(
            v_flex()
                .id("mail-reading-scroll")
                .flex_1()
                .min_h_0()
                .pb(px(16.))
                .gap(px(10.))
                .track_scroll(&self.reading_scroll)
                .child(thread_header(mail.thread()))
                .children(cards)
                .overflow_y_scrollbar(),
        )
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(mail) = self.mail.clone() else {
            return;
        };
        let modifiers = &event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            // Opens the conversation under the cursor; with none yet, the first one.
            "enter" if mail.read(cx).selected().is_none() => true,
            "escape" => {
                if mail.read(cx).selected().is_some() {
                    mail.update(cx, |mail, cx| mail.clear_selection(cx));
                    cx.stop_propagation();
                }
                return;
            }
            "delete" => {
                let key = mail.read(cx).selected().map(str::to_owned);
                if let Some(key) = key {
                    mail.update(cx, |mail, cx| mail.act(&key, RowAction::Delete, cx));
                    cx.stop_propagation();
                }
                return;
            }
            _ => return,
        };
        if let Some(index) = mail.update(cx, |mail, cx| mail.select_adjacent(forward, cx)) {
            self.list_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
            self.reading_scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.stop_propagation();
    }
}

fn status_banner(mail: &Entity<MailState>, status: MailStatus) -> Option<Div> {
    let (glyph, text, retry) = match status {
        MailStatus::Offline => (IconName::WifiOff, tr("mail.offline"), false),
        MailStatus::SignIn => (IconName::CircleAlert, tr("mail.sign_in"), false),
        MailStatus::Failed => (IconName::CircleAlert, tr("mail.sync_failed"), true),
        MailStatus::Opening | MailStatus::Ready => return None,
    };
    let mail = mail.clone();
    Some(
        div()
            .debug_selector(|| "mail/banner".into())
            .px(px(12.))
            .pb(px(8.))
            .child(notice_bar(glyph, text).when(retry, |bar| {
                bar.child(
                    Button::new("mail-retry")
                        .small()
                        .outline()
                        .label(tr("mail.retry"))
                        .on_click(move |_, _, cx| mail.update(cx, |mail, cx| mail.retry(cx))),
                )
            })),
    )
}

impl Render for MailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_width = f32::from(window.viewport_size().width);
        let page_width = window_width - rail_space(window_width) - 2. * ISLAND_GAP;
        let layout = layout_for(page_width);
        let page = h_flex()
            .debug_selector(|| "shell/islands/mail".into())
            .key_context("Mail")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .w_full()
            .min_w_0()
            .h_full()
            .rounded(px(10.))
            .bg(theme::surface())
            .overflow_hidden();
        let Some(mail_entity) = self.mail.clone() else {
            return page;
        };
        if layout == MailLayout::Wide {
            self.folders_open = false;
        }
        let show_folders = layout == MailLayout::Wide || self.folders_open;
        let selected = mail_entity.read(cx).selected().is_some();
        let folders = show_folders.then(|| {
            let view = cx.entity().downgrade();
            folder_pane(
                &mail_entity,
                move |cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| {
                            if layout != MailLayout::Wide {
                                view.folders_open = false;
                            }
                            view.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
                            cx.notify();
                        });
                    }
                },
                cx,
            )
        });
        let page = page.children(folders);
        match layout {
            MailLayout::Narrow if selected && !self.folders_open => {
                page.child(self.reading_pane(&mail_entity, layout, cx))
            }
            // The folders take the whole narrow page until one is picked.
            MailLayout::Narrow if self.folders_open => page,
            MailLayout::Narrow => page.child(self.list_column(&mail_entity, layout, cx)),
            _ => page
                .child(self.list_column(&mail_entity, layout, cx))
                .child(self.reading_pane(&mail_entity, layout, cx)),
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::{MailLayout, layout_for};

    #[test]
    fn the_page_folds_as_the_window_narrows() {
        assert_eq!(layout_for(1400.), MailLayout::Wide);
        assert_eq!(layout_for(800.), MailLayout::Medium);
        assert_eq!(layout_for(500.), MailLayout::Narrow);
    }
}
