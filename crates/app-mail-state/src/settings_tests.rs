use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use graph::WellKnownFolder;
use state::app_state::{AppState, Mode};
use state::mail_slot::take_new_mail;
use store::Store;

use super::{MailState, mail};

fn opened(cx: &mut TestAppContext) -> (Entity<AppState>, Entity<MailState>) {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mode = Mode {
        demo: true,
        ..Mode::default()
    };
    let app = cx.update(|cx| cx.new(|_| AppState::new(store, mode)));
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    (app, mail)
}

/// The newest unread Inbox message, as a sync would report it.
fn inbox_unread(mail: &Entity<MailState>, cx: &mut TestAppContext) -> (String, String) {
    cx.update(|cx| {
        let mail = mail.read(cx);
        let store = mail.store.clone().unwrap();
        let inbox = mail.well_known_id(WellKnownFolder::Inbox).unwrap();
        let row = store
            .list(&inbox, None, 50, true, false)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let message = store.message(&row.key).unwrap().unwrap();
        (message.id, message.conv_key)
    })
}

#[gpui_kit::test]
fn new_inbox_mail_is_announced_unless_turned_off_or_open(cx: &mut TestAppContext) {
    let (app, mail) = opened(cx);
    let (id, conv_key) = inbox_unread(&mail, cx);
    mail.update(cx, |mail, cx| mail.announce_new_mail(vec![id.clone()], cx));
    cx.run_until_parked();
    let announced = cx.update(take_new_mail);
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].0, app.entity_id(), "tagged with its org");
    assert_eq!(announced[0].1.conv_key, conv_key);
    assert!(!announced[0].1.sender.is_empty());

    // Open on screen: nothing to announce.
    mail.update(cx, |mail, cx| {
        mail.set_visible(true, cx);
        mail.select(conv_key.clone(), cx);
    });
    cx.run_until_parked();
    mail.update(cx, |mail, cx| mail.announce_new_mail(vec![id.clone()], cx));
    cx.run_until_parked();
    // Selecting it read it, and read mail is not new either.
    assert!(cx.update(take_new_mail).is_empty());

    mail.update(cx, |mail, cx| {
        mail.clear_selection(cx);
        mail.set_visible(false, cx);
        mail.set_notify_new_mail(false, cx);
    });
    let (other, _) = inbox_unread(&mail, cx);
    mail.update(cx, |mail, cx| mail.announce_new_mail(vec![other], cx));
    cx.run_until_parked();
    assert!(cx.update(take_new_mail).is_empty(), "turned off");
}

#[gpui_kit::test]
fn grouping_off_lists_one_row_per_message_and_is_kept(cx: &mut TestAppContext) {
    let (app, mail) = opened(cx);
    mail.update(cx, |mail, cx| mail.set_visible(true, cx));
    cx.run_until_parked();
    let grouped = cx.update(|cx| mail.read(cx).rows().len());
    let messages: u32 = cx.update(|cx| mail.read(cx).rows().iter().map(|row| row.count).sum());
    assert!(messages as usize > grouped, "the demo Inbox has a thread");

    mail.update(cx, |mail, cx| mail.set_grouped(false, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let rows = mail.read(cx).rows();
        assert_eq!(rows.len(), messages as usize);
        assert!(rows.iter().all(|row| row.count == 1));
    });

    // A row opens just its message.
    let key = cx.update(|cx| mail.read(cx).rows()[0].key.clone());
    mail.update(cx, |mail, cx| mail.select(key, cx));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| mail.read(cx).thread().len()), 1);

    // Kept in the mail database: a new state for the same database reads it back.
    let store = cx.update(|cx| mail.read(cx).store.clone().unwrap());
    let fresh = cx.update(|cx| cx.new(|cx| MailState::new(&app, cx)));
    cx.run_until_parked();
    fresh.update(cx, |state, cx| {
        state.store = Some(store);
        state.load_settings(cx);
    });
    cx.run_until_parked();
    assert!(!cx.update(|cx| fresh.read(cx).grouped()));
}
