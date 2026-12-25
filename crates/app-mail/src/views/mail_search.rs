//! Search in the list column: the filters under the box, a line on how far the search got,
//! and the hits, matches marked and each with its folder.

use app_mail_state::{MailState, OutlookSearch, SearchFilters, SearchScope, SearchSince};
use app_ui_kit::widgets::icon;
use chrono::NaiveDate;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mail::{HIGHLIGHT_END, HIGHLIGHT_START, HitSource, SearchHit};

use super::mail_list::{ROW_HEIGHT, subject_or_placeholder};
use crate::i18n::tr;
use crate::theme;

/// The chips under the search box.
pub(crate) fn filter_bar(mail: &Entity<MailState>, cx: &App) -> Div {
    let filters = mail.read(cx).search_filters();
    let set = {
        let mail = mail.clone();
        move |change: fn(&mut SearchFilters)| {
            let mail = mail.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                mail.update(cx, |mail, cx| {
                    let mut filters = mail.search_filters();
                    change(&mut filters);
                    mail.set_search_filters(filters, cx)
                })
            }
        }
    };
    let chip = |id: &'static str, on: bool, label: String| {
        Button::new(id)
            .small()
            .label(label)
            .when(on, |button| button.outline())
            .when(!on, |button| button.ghost())
    };
    let since_label = tr(match filters.since {
        SearchSince::Any => "mail.search.any_time",
        SearchSince::Week => "mail.search.week",
        SearchSince::Month => "mail.search.month",
        SearchSince::Year => "mail.search.year",
    });
    let since_menu = {
        let mail = mail.clone();
        Button::new("mail-search-since")
            .small()
            .ghost()
            .when(filters.since != SearchSince::Any, |button| button.outline())
            .label(since_label)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for (since, key) in [
                    (SearchSince::Any, "mail.search.any_time"),
                    (SearchSince::Week, "mail.search.week"),
                    (SearchSince::Month, "mail.search.month"),
                    (SearchSince::Year, "mail.search.year"),
                ] {
                    let mail = mail.clone();
                    menu = menu.item(PopupMenuItem::new(tr(key)).on_click(move |_, _, cx| {
                        mail.update(cx, |mail, cx| {
                            let mut filters = mail.search_filters();
                            filters.since = since;
                            mail.set_search_filters(filters, cx)
                        })
                    }));
                }
                menu
            })
    };
    h_flex()
        .debug_selector(|| "mail/search/filters".into())
        .px(px(12.))
        .pb(px(8.))
        .gap(px(4.))
        .flex_wrap()
        .child(
            chip(
                "mail-search-scope",
                filters.scope == SearchScope::Folder,
                tr(match filters.scope {
                    SearchScope::All => "mail.search.all_folders",
                    SearchScope::Folder => "mail.search.this_folder",
                }),
            )
            .on_click(set(|filters| {
                filters.scope = match filters.scope {
                    SearchScope::All => SearchScope::Folder,
                    SearchScope::Folder => SearchScope::All,
                }
            })),
        )
        .child(
            chip(
                "mail-search-unread",
                filters.unread,
                tr("mail.unread_filter"),
            )
            .on_click(set(|filters| filters.unread = !filters.unread)),
        )
        .child(
            chip(
                "mail-search-flagged",
                filters.flagged,
                tr("mail.search.flagged"),
            )
            .on_click(set(|filters| filters.flagged = !filters.flagged)),
        )
        .child(
            chip(
                "mail-search-files",
                filters.attachments,
                tr("mail.search.attachments"),
            )
            .on_click(set(|filters| filters.attachments = !filters.attachments)),
        )
        .child(since_menu)
}

/// How far the search got, under the filters. `None` once every part has answered.
pub(crate) fn progress_line(mail: &Entity<MailState>, cx: &App) -> Option<Div> {
    let (local_done, outlook) = mail.read(cx).search_progress();
    let (glyph, text) = match (local_done, outlook) {
        (false, _) => (IconName::Search, tr("mail.search.searching")),
        (true, OutlookSearch::Waiting) => (IconName::RefreshCw, tr("mail.search.asking_outlook")),
        (true, OutlookSearch::ThisDeviceOnly) => {
            (IconName::WifiOff, tr("mail.search.this_device_only"))
        }
        (true, OutlookSearch::Failed) => (IconName::CircleAlert, tr("mail.search.outlook_failed")),
        (true, OutlookSearch::Idle | OutlookSearch::Done) => return None,
    };
    Some(
        h_flex()
            .debug_selector(|| "mail/search/progress".into())
            .px(px(16.))
            .pb(px(6.))
            .gap(px(6.))
            .items_center()
            .text_size(px(12.))
            .text_color(theme::text_muted())
            .child(icon(glyph, 12., theme::text_faint()))
            .child(text),
    )
}

/// Text with [`HIGHLIGHT_START`] and [`HIGHLIGHT_END`] marks, the marked parts in bold.
pub(crate) fn marked_text(snippet: &str) -> StyledText {
    let (text, ranges) = split_marks(snippet);
    let style = HighlightStyle {
        color: Some(theme::text_strong()),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    StyledText::new(text).with_highlights(ranges.into_iter().map(|range| (range, style)))
}

fn split_marks(snippet: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::with_capacity(snippet.len());
    let mut ranges = Vec::new();
    let mut start = None;
    for character in snippet.chars() {
        match character {
            HIGHLIGHT_START => start = Some(text.len()),
            HIGHLIGHT_END => {
                if let Some(begin) = start.take().filter(|begin| *begin < text.len()) {
                    ranges.push(begin..text.len());
                }
            }
            character => text.push(character),
        }
    }
    (text, ranges)
}

pub(crate) fn hit_row(
    hit: &SearchHit,
    index: usize,
    selected: bool,
    folder: Option<String>,
    today: NaiveDate,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let row = &hit.row;
    let unread = !row.is_read;
    // As the list dates its rows, and marks unread the same way.
    let time = super::mail_list::row_time(row.received, today);
    h_flex()
        .id(SharedString::from(format!("mail-hit-{index}")))
        .debug_selector(|| "mail/search/hit".into())
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_none()
        .px(px(6.))
        .child(
            v_flex()
                .size_full()
                .rounded(px(6.))
                .px(px(14.))
                .py(px(6.))
                .gap(px(1.))
                .relative()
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
                                .child(row.sender.clone()),
                        )
                        .when(row.has_attachments, |line| {
                            line.child(icon(IconName::Paperclip, 12., theme::text_muted()))
                        })
                        .when(row.flagged, |line| {
                            line.child(icon(IconName::Flag, 12., theme::red()))
                        })
                        .when(hit.source == HitSource::Outlook, |line| {
                            line.child(icon(IconName::Cloud, 12., theme::text_faint()))
                        })
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(theme::text_muted())
                                .child(time),
                        ),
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
                                .when(!unread, |subject| subject.text_color(theme::text_soft()))
                                .child(subject_or_placeholder(&row.subject)),
                        )
                        .when_some(folder, |line, folder| {
                            line.child(
                                div()
                                    .flex_none()
                                    .max_w(px(110.))
                                    .truncate()
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(theme::surface_raised())
                                    .text_size(px(11.))
                                    .text_color(theme::text_muted())
                                    .child(folder),
                            )
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(theme::text_muted())
                        .child(marked_text(&row.snippet)),
                ),
        )
        .on_click(on_click)
}

/// Nothing found, or nothing yet.
pub(crate) fn empty_hits(mail: &Entity<MailState>, cx: &App) -> Div {
    let (local_done, outlook) = mail.read(cx).search_progress();
    let still_looking = !local_done || outlook == OutlookSearch::Waiting;
    v_flex()
        .debug_selector(|| "mail/search/empty".into())
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(theme::text_muted())
        .child(icon(IconName::Search, 32., theme::text_faint()))
        .child(if still_looking {
            tr("mail.search.searching")
        } else {
            tr("mail.search.nothing")
        })
        .child(
            div()
                .max_w(px(280.))
                .text_size(px(12.))
                .text_color(theme::text_faint())
                .child(tr("mail.search.forms")),
        )
}

#[cfg(test)]
mod search_view_tests {
    use super::split_marks;

    #[test]
    fn marks_become_bold_ranges() {
        let (text, ranges) = split_marks("The \u{1}budget\u{2} for \u{1}2027\u{2}\u{1}");
        assert_eq!(text, "The budget for 2027");
        assert_eq!(ranges, [4..10, 15..19]);
    }
}
