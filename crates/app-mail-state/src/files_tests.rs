use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use state::app_state::{AppState, Mode};
use store::Store;

use super::{MailState, MessageFiles, mail};

fn opened(conv: &str, cx: &mut TestAppContext) -> (Entity<AppState>, Entity<MailState>) {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mode = Mode {
        demo: true,
        ..Mode::default()
    };
    let app = cx.update(|cx| cx.new(|_| AppState::new(store, mode)));
    let mail = cx.update(|cx| mail(&app, cx));
    cx.run_until_parked();
    mail.update(cx, |mail, cx| mail.select(conv.into(), cx));
    cx.run_until_parked();
    (app, mail)
}

#[gpui_kit::test]
fn a_message_lists_its_files_and_shows_its_cid_picture(cx: &mut TestAppContext) {
    let (_, mail) = opened("demo-conv-travel", cx);
    cx.update(|cx| {
        let mail = mail.read(cx);
        let Some(MessageFiles::Ready(files)) = mail.files("d-travel") else {
            panic!("the files are listed");
        };
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|file| file.is_inline));
        assert!(
            mail.inline_picture("d-travel", "cid:northwind-logo@example")
                .is_some(),
            "the logo in the text has arrived"
        );
    });
}

#[gpui_kit::test]
fn a_message_without_files_asks_for_none(cx: &mut TestAppContext) {
    let (_, mail) = opened("demo-conv-build", cx);
    let id = cx.update(|cx| mail.read(cx).thread()[0].id.clone());
    cx.update(|cx| assert!(mail.read(cx).files(&id).is_none()));
}

#[gpui_kit::test]
fn a_saved_file_lands_on_disk_and_in_the_downloads_list(cx: &mut TestAppContext) {
    let (app, mail) = opened("demo-conv-travel", cx);
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("tickets.txt");
    let (file, conv_key) = cx.update(|cx| {
        let mail = mail.read(cx);
        let Some(MessageFiles::Ready(files)) = mail.files("d-travel") else {
            panic!("the files are listed");
        };
        let file = files.iter().find(|file| !file.is_inline).unwrap().clone();
        (file, mail.thread()[0].conv_key.clone())
    });
    let key = super::download_key(&conv_key, "d-travel", &file);
    mail.update(cx, |mail, cx| {
        mail.save_file("d-travel", file, target.clone(), false, cx)
    });
    cx.run_until_parked();
    assert!(
        std::fs::read_to_string(&target)
            .unwrap()
            .contains("NW-48213")
    );
    cx.update(|cx| {
        assert!(matches!(
            app.read(cx).downloads.state(&key),
            Some(app_base::downloads::DownloadState::Saved(_))
        ));
    });
}
