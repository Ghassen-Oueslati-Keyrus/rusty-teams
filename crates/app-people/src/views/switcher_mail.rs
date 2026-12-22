//! Fork only (docs/fork-mail.md): the Mail group of the Ctrl+K switcher. Mail lives in crates
//! this one cannot use; it answers through the hooks in `mail_slot`.

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::switcher::{Switcher, SwitcherEvent, parse_snippet};
use super::widgets::icon;
use crate::app_state::AppState;
use crate::i18n::tr;
use crate::theme;
use state::mail_slot::{MailSwitchHit, open_mail_from_switcher, search_mail_for_switcher};

/// Searches Mail for the switcher, when this org has Mail, and hands the hits to `apply`.
pub(super) fn search(
    app: &Entity<AppState>,
    query: String,
    cx: &mut Context<Switcher>,
    apply: impl FnOnce(&mut Switcher, Vec<MailSwitchHit>) + 'static,
) {
    let Some(searching) = search_mail_for_switcher(app.entity_id(), query, cx) else {
        return;
    };
    cx.spawn(async move |this, cx| {
        let hits = searching.await;
        this.update(cx, |switcher, cx| {
            apply(switcher, hits);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Opens a hit in Mail and closes the switcher.
pub(super) fn pick(app: &Entity<AppState>, hit: MailSwitchHit, cx: &mut Context<Switcher>) {
    open_mail_from_switcher(app.entity_id(), hit, cx);
    cx.emit(SwitcherEvent::Close);
}

/// The group's header and rows; `first` is the index of its first row in the switcher.
pub(super) fn rows(
    hits: &[MailSwitchHit],
    first: usize,
    highlighted: usize,
    app: &Entity<AppState>,
    cx: &mut Context<Switcher>,
) -> Vec<AnyElement> {
    if hits.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![
        div()
            .flex_none()
            .px(px(12.))
            .pt(px(8.))
            .pb(px(4.))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_muted())
            .child(tr("mail.title"))
            .into_any_element(),
    ];
    for (offset, hit) in hits.iter().enumerate() {
        let index = first + offset;
        let (snippet, matches) = parse_snippet(&hit.snippet);
        let marks = matches
            .into_iter()
            .map(|range| {
                (
                    range,
                    HighlightStyle {
                        color: Some(theme::text()),
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();
        let picked = hit.clone();
        let app = app.clone();
        rows.push(
            h_flex()
                .id(ElementId::Name(format!("switch-mail-{index}").into()))
                .debug_selector(|| "switcher/mail".into())
                .flex_none()
                .mx(px(6.))
                .px(px(6.))
                .h(px(52.))
                .gap(px(10.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .when(index == highlighted, |row| row.bg(theme::popup_hover()))
                .hover(|row| row.bg(theme::popup_hover()))
                .child(icon(IconName::Mail, 16., theme::text_muted()))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_baseline()
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(160.))
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .child(hit.sender.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(theme::text_muted())
                                        .child(format!("{} · {}", hit.subject, hit.folder)),
                                )
                                .child(div().flex_1())
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(theme::text_muted())
                                        .child(hit.date.clone()),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(theme::text_soft())
                                .child(StyledText::new(snippet).with_highlights(marks)),
                        ),
                )
                .on_click(cx.listener(move |_, _, _, cx| pick(&app, picked.clone(), cx)))
                .into_any_element(),
        );
    }
    rows
}
