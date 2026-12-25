use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use state::app_state::{AppState, Mode};
use store::Store;

use super::search::{LOCAL_DELAY, SearchFilters};
use super::{MailState, mail};

fn opened(cx: &mut TestAppContext) -> Entity<MailState> {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mode = Mode {
        demo: true,
        ..Mode::default()
    };
    let app = cx.update(|cx| cx.new(|_| AppState::new(store, mode)));
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    mail
}

fn hit_subjects(mail: &Entity<MailState>, cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        mail.read(cx)
            .search_hits()
            .iter()
            .map(|hit| hit.row.subject.clone())
            .collect()
    })
}

fn search(mail: &Entity<MailState>, text: &str, cx: &mut TestAppContext) {
    mail.update(cx, |mail, cx| mail.set_search_text(text.into(), cx));
    cx.executor().advance_clock(LOCAL_DELAY * 2);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn typing_searches_after_a_pause_and_the_latest_text_wins(cx: &mut TestAppContext) {
    let mail = opened(cx);
    mail.update(cx, |mail, cx| mail.set_search_text("budget".into(), cx));
    mail.update(cx, |mail, cx| mail.set_search_text("lisbon".into(), cx));
    cx.run_until_parked();
    assert!(
        hit_subjects(&mail, cx).is_empty(),
        "nothing before the pause"
    );
    cx.executor().advance_clock(LOCAL_DELAY * 2);
    cx.run_until_parked();
    assert_eq!(
        hit_subjects(&mail, cx),
        ["Your trip to Lisbon is confirmed"]
    );
    cx.update(|cx| {
        let hit = &mail.read(cx).search_hits()[0];
        assert!(hit.row.snippet.contains('\u{1}'), "the match is marked");
    });
}

#[gpui_kit::test]
fn filters_and_typed_forms_narrow_the_hits(cx: &mut TestAppContext) {
    let mail = opened(cx);
    search(&mail, "rollout", cx);
    assert_eq!(hit_subjects(&mail, cx).len(), 3);
    search(&mail, "rollout in:sent", cx);
    assert_eq!(hit_subjects(&mail, cx), ["RE: Release 42 rollout plan"]);
    search(&mail, "rollout in:nowhere", cx);
    assert!(hit_subjects(&mail, cx).is_empty());
    search(&mail, "has:attachment", cx);
    assert!(hit_subjects(&mail, cx).contains(&"Q1 budget review".to_owned()));
    search(&mail, "", cx);
    mail.update(cx, |mail, cx| {
        mail.set_search_filters(
            SearchFilters {
                flagged: true,
                ..SearchFilters::default()
            },
            cx,
        )
    });
    cx.executor().advance_clock(LOCAL_DELAY * 2);
    cx.run_until_parked();
    let flagged = hit_subjects(&mail, cx);
    assert!(flagged.contains(&"Your trip to Lisbon is confirmed".to_owned()));
    assert!(!flagged.contains(&"Build 1873 passed".to_owned()));
    mail.update(cx, |mail, cx| mail.clear_search(cx));
    cx.run_until_parked();
    cx.update(|cx| assert!(!mail.read(cx).search_active()));
}

#[gpui_kit::test]
fn a_hit_in_deleted_items_opens_its_conversation(cx: &mut TestAppContext) {
    let mail = opened(cx);
    search(&mail, "spring sale", cx);
    assert_eq!(hit_subjects(&mail, cx), ["Last chance: spring sale"]);
    mail.update(cx, |mail, cx| mail.open_hit(0, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert_eq!(mail.thread().len(), 1);
        assert_eq!(mail.thread()[0].subject, "Last chance: spring sale");
    });
}

/// Like Outlook, a hit in an older, read message of a conversation opens with that message
/// expanded, not only the newest.
#[gpui_kit::test]
fn a_hit_in_an_older_message_opens_expanded(cx: &mut TestAppContext) {
    let mail = opened(cx);
    search(&mail, "extra hour", cx);
    let hit = cx.update(|cx| mail.read(cx).search_hits()[0].row.message_id.clone());
    mail.update(cx, |mail, cx| mail.open_hit(0, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert!(mail.thread().len() > 1);
        assert_ne!(mail.thread()[0].id, hit, "the hit is not the newest");
        assert!(mail.is_expanded(&hit));
        assert!(mail.is_expanded(&mail.thread()[0].id));
    });
}
