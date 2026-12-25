use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use state::app_state::{AppState, Mode};
use store::Store;

use std::collections::HashSet;
use std::path::Path;

use chrono::Utc;
use graph::WellKnownFolder;
use mail::MAIL_DATABASE_FILE;

use super::{
    LIST_PAGE, ListEnd, MailState, MailStatus, PREFETCH_AHEAD, RowAction, body, existing_mail,
    mail, mail_database_path,
};

fn demo_app(cx: &mut TestAppContext) -> Entity<AppState> {
    app_with(cx, false)
}

fn app_with(cx: &mut TestAppContext, read_only: bool) -> Entity<AppState> {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mode = Mode {
        demo: true,
        read_only,
        ..Mode::default()
    };
    cx.update(|cx| cx.new(|_| AppState::new(store, mode)))
}

fn row_unread(mail: &Entity<MailState>, key: &str, cx: &mut TestAppContext) -> Option<u32> {
    cx.update(|cx| {
        mail.read(cx)
            .rows()
            .iter()
            .find(|row| row.key == key)
            .map(|row| row.unread)
    })
}

fn opened(cx: &mut TestAppContext) -> (Entity<AppState>, Entity<MailState>) {
    let app = demo_app(cx);
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    (app, mail)
}

#[gpui_kit::test]
fn nothing_of_mail_exists_until_it_opens(cx: &mut TestAppContext) {
    let app = demo_app(cx);
    cx.update(|cx| {
        assert!(app.read(cx).mail.is_none());
        assert!(existing_mail(&app, cx).is_none());
    });
    let first = cx.update(|cx| mail(&app, cx));
    let again = cx.update(|cx| mail(&app, cx));
    assert_eq!(
        first.entity_id(),
        again.entity_id(),
        "one Mail state per org"
    );
}

#[gpui_kit::test]
fn the_demo_opens_on_the_inbox(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert_eq!(mail.status(), MailStatus::Ready);
        assert_eq!(
            mail.folder().unwrap().well_known,
            Some(WellKnownFolder::Inbox)
        );
        assert_eq!(mail.rows()[0].key, "demo-conv-rollout", "newest first");
        assert_eq!(
            mail.list_end(),
            ListEnd::Complete,
            "the demo has no Outlook"
        );
        assert!(mail.inbox_unread() > 0);
        assert!(mail.selected().is_none());
    });
}

#[gpui_kit::test]
fn a_conversation_opens_with_its_newest_and_unread_messages(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    mail.update(cx, |mail, cx| mail.select("demo-conv-rollout".into(), cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        let ids: Vec<&str> = mail.thread().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            ["d-rollout-1", "d-rollout-2", "d-rollout-3"],
            "the sent reply too"
        );
        assert!(mail.is_expanded("d-rollout-1"));
        assert!(
            !mail.is_expanded("d-rollout-3"),
            "read and older: collapsed"
        );
        let body = mail.body("d-rollout-1").expect("body prepared");
        assert!(body::visible_text(body).contains("Freeze the branch"));
    });
    mail.update(cx, |mail, cx| mail.toggle_expanded("d-rollout-3", cx));
    cx.run_until_parked();
    cx.update(|cx| assert!(mail.read(cx).body("d-rollout-3").is_some()));
}

#[gpui_kit::test]
fn web_pictures_wait_for_the_reader(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    mail.update(cx, |mail, cx| mail.select("demo-conv-digest".into(), cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert_eq!(mail.body("d-digest").unwrap().remote_images, 1);
        assert!(!mail.pictures_shown("d-digest"));
    });
    mail.update(cx, |mail, cx| mail.show_pictures("d-digest", cx));
    cx.update(|cx| assert!(mail.read(cx).pictures_shown("d-digest")));
}

#[gpui_kit::test]
fn a_long_folder_loads_in_pages(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    let store = cx.update(|cx| mail.read(cx).store.clone().unwrap());
    // Three messages to a conversation: about three pages of rows.
    mail::demo::seed(&store, Utc::now(), 9 * LIST_PAGE).unwrap();
    mail.update(cx, |mail, cx| {
        let inbox = mail.folder.clone().unwrap();
        mail.list_generation += 1;
        mail.rows.clear();
        mail.open_folder(inbox, cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(mail.read(cx).rows().len(), LIST_PAGE);
        assert_eq!(mail.read(cx).list_end(), ListEnd::More);
    });
    for _ in 0..4 {
        mail.update(cx, |mail, cx| mail.load_more(cx));
        cx.run_until_parked();
    }
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert_eq!(mail.list_end(), ListEnd::Complete);
        let keys: HashSet<&str> = mail.rows().iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys.len(), mail.rows().len(), "no conversation twice");
        assert!(mail.rows().len() > 2 * LIST_PAGE);
    });
}

#[gpui_kit::test]
fn another_folder_and_the_unread_filter(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    mail.update(cx, |mail, cx| mail.select("demo-conv-rollout".into(), cx));
    mail.update(cx, |mail, cx| mail.open_folder("receipts".into(), cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        assert!(mail.rows().is_empty(), "an empty folder");
        assert!(
            mail.selected().is_none(),
            "the reading pane clears with the folder"
        );
    });
    mail.update(cx, |mail, cx| {
        mail.open_folder("inbox".into(), cx);
        mail.set_unread_only(true, cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let rows = mail.read(cx).rows();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.unread > 0));
    });
}

#[gpui_kit::test]
fn arrow_keys_walk_the_list(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    let first = mail.update(cx, |mail, cx| mail.select_adjacent(true, cx));
    assert_eq!(first, Some(0));
    let second = mail.update(cx, |mail, cx| mail.select_adjacent(true, cx));
    assert_eq!(second, Some(1));
    let back = mail.update(cx, |mail, cx| mail.select_adjacent(false, cx));
    assert_eq!(back, Some(0));
}

#[test]
fn each_account_has_its_own_mail_database() {
    let first = mail_database_path(Path::new("/data/accounts/a/cache.sqlite3"));
    let second = mail_database_path(Path::new("/data/accounts/b/cache.sqlite3"));
    assert_ne!(first, second);
    assert_eq!(
        first,
        Path::new("/data/accounts/a").join(MAIL_DATABASE_FILE)
    );
}

#[gpui_kit::test]
fn opening_a_conversation_reads_it_and_the_badge_follows(cx: &mut TestAppContext) {
    let (app, mail) = opened(cx);
    let before = cx.update(|cx| mail.read(cx).inbox_unread());
    cx.update(|cx| {
        assert_eq!(state::mail_slot::mail_unread(app.entity_id(), cx), before);
    });
    assert_eq!(row_unread(&mail, "demo-conv-budget", cx), Some(1));
    mail.update(cx, |mail, cx| mail.select("demo-conv-budget".into(), cx));
    cx.run_until_parked();
    assert_eq!(row_unread(&mail, "demo-conv-budget", cx), Some(0));
    cx.update(|cx| {
        assert_eq!(mail.read(cx).inbox_unread(), before - 1);
        assert_eq!(
            state::mail_slot::mail_unread(app.entity_id(), cx),
            before - 1,
            "the rail badge"
        );
    });
    mail.update(cx, |mail, cx| {
        mail.act("demo-conv-budget", RowAction::Read(false), cx)
    });
    cx.run_until_parked();
    assert_eq!(row_unread(&mail, "demo-conv-budget", cx), Some(1));
}

#[gpui_kit::test]
fn archive_opens_the_next_conversation_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let (app, mail) = opened(cx);
    let keys: Vec<String> = cx.update(|cx| {
        mail.read(cx)
            .rows()
            .iter()
            .map(|row| row.key.clone())
            .collect()
    });
    let (first, second) = (keys[0].clone(), keys[1].clone());
    mail.update(cx, |mail, cx| mail.select(first.clone(), cx));
    cx.run_until_parked();
    mail.update(cx, |mail, cx| mail.act(&first, RowAction::Archive, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let state = mail.read(cx);
        assert!(state.rows().iter().all(|row| row.key != first));
        assert_eq!(
            state.selected(),
            Some(second.as_str()),
            "the next one opens"
        );
        let notice = app.read(cx).notice.as_ref().expect("a notice with Undo");
        assert!(notice.action.is_some());
    });
    app.update(cx, |app, cx| app.run_notice_action(cx));
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(mail.read(cx).rows()[0].key, first, "back in the Inbox");
    });
}

#[gpui_kit::test]
fn delete_moves_to_deleted_items_and_never_deletes_for_good(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    mail.update(cx, |mail, cx| {
        mail.act("demo-conv-budget", RowAction::Delete, cx)
    });
    cx.run_until_parked();
    let deleted = cx.update(|cx| {
        mail.read(cx)
            .move_target(RowAction::Delete)
            .expect("Deleted Items")
    });
    mail.update(cx, |mail, cx| mail.open_folder(deleted, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let state = mail.read(cx);
        assert!(state.rows().iter().any(|row| row.key == "demo-conv-budget"));
        assert_eq!(
            state.move_target(RowAction::Delete),
            None,
            "no Delete in Deleted Items: that would delete for good"
        );
    });
}

#[gpui_kit::test]
fn read_only_mode_changes_no_mail(cx: &mut TestAppContext) {
    let app = app_with(cx, true);
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    assert!(!cx.update(|cx| mail.read(cx).can_triage()));
    mail.update(cx, |mail, cx| mail.select("demo-conv-budget".into(), cx));
    cx.run_until_parked();
    assert_eq!(
        row_unread(&mail, "demo-conv-budget", cx),
        Some(1),
        "opening reads nothing"
    );
    mail.update(cx, |mail, cx| {
        mail.act("demo-conv-budget", RowAction::Archive, cx)
    });
    cx.run_until_parked();
    assert_eq!(row_unread(&mail, "demo-conv-budget", cx), Some(1));
}

#[gpui_kit::test]
fn the_next_two_bodies_wait_ready_and_no_more(cx: &mut TestAppContext) {
    let (_, mail) = opened(cx);
    let latest: Vec<String> = cx.update(|cx| {
        mail.read(cx)
            .rows()
            .iter()
            .map(|row| row.latest_id.clone())
            .collect()
    });
    let first = cx.update(|cx| mail.read(cx).rows()[0].key.clone());
    mail.update(cx, |mail, cx| mail.select(first, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let mail = mail.read(cx);
        for id in &latest[1..=PREFETCH_AHEAD] {
            assert!(mail.body(id).is_some(), "fetched ahead");
        }
        assert!(
            mail.body(&latest[PREFETCH_AHEAD + 1]).is_none(),
            "only the next two"
        );
    });
}

/// A signed-in run opens the app on Mail before sign-in has made the engine (the app restores
/// the last view). Mail must connect once the engine arrives, not stay offline for good.
#[gpui_kit::test]
fn mail_shown_before_sign_in_connects_when_the_engine_arrives(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mode = Mode {
        read_only: true,
        ..Mode::default()
    };
    let app = cx.update(|cx| {
        cx.new(|_| {
            let mut state = AppState::new(store.clone(), mode);
            state.database = Some(folder.path().join("cache.sqlite3"));
            state
        })
    });
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    cx.update(|cx| assert!(mail.read(cx).api.is_none(), "no engine yet"));

    app.update(cx, |state, cx| {
        state.engine = Some(state::app_state::test_engine(store));
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|cx| assert!(mail.read(cx).api.is_some(), "connected on the engine"));
}

/// `database` is set only by `--database`: a normal run keeps Mail in the account's data
/// folder, next to its chat cache, not in memory.
#[gpui_kit::test]
fn mail_is_kept_on_disk_without_the_database_flag(cx: &mut TestAppContext) {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let app = cx.update(|cx| cx.new(|_| AppState::new(store, Mode::default())));
    cx.update(|cx| {
        let state = app.read(cx);
        let expected = state
            .account
            .data_local_dir()
            .map(|folder| folder.join(MAIL_DATABASE_FILE));
        assert!(expected.is_some());
        assert_eq!(state.mail_database(), expected);
    });
    app.update(cx, |state, _| {
        state.database = Some("/data/a/cache.sqlite3".into())
    });
    cx.update(|cx| {
        assert_eq!(
            app.read(cx).mail_database(),
            Some(mail_database_path(Path::new("/data/a/cache.sqlite3")))
        )
    });
    let demo = demo_app(cx);
    cx.update(|cx| assert_eq!(demo.read(cx).mail_database(), None));
}
