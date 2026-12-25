//! `cargo t -- --ignored mail_limits --nocapture`: the work behind the list and reading
//! limits over 10,000 messages, as the app runs it off the UI thread. The UI thread's own
//! part (layout and paint) is in the frame log of `scripts/fork-mail-bench.py --mail`.

use std::time::Instant;

use chrono::Utc;
use graph::{MailBody, WellKnownFolder};
use mail::MailStore;

use super::LIST_PAGE;
use super::body::prepare;

fn timed<T>(runs: usize, mut work: impl FnMut() -> T) -> (f64, f64) {
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(work());
            started.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[runs / 2], times[runs - 1])
}

/// A large marketing newsletter: nested tables, 120 pictures, 400 links, about 300 KB.
fn heavy_body() -> MailBody {
    let mut html = String::from("<table width=\"640\">");
    for row in 0..120 {
        html.push_str(&format!(
            "<tr><td><table><tr><td><img src=\"https://news.example.org/p{row}.png\" width=\"600\" height=\"200\"></td></tr>\
             <tr><td style=\"font-family:Arial;color:#333\"><h2>Story {row}</h2><p>{}</p>\
             <a href=\"https://news.example.org/a{row}\">Read more</a> <a href=\"https://news.example.org/b{row}\">Share</a> \
             <a href=\"https://news.example.org/c{row}\">Save</a></td></tr></table></td></tr>",
            "Calm interfaces and empty states, with notes from the field. ".repeat(30)
        ));
    }
    html.push_str("</table>");
    MailBody {
        html: true,
        content: html,
    }
}

#[test]
#[ignore]
fn mail_limits() {
    let directory = tempfile::tempdir().unwrap();
    let store = MailStore::open(&directory.path().join("mail.sqlite3")).unwrap();
    mail::demo::seed(&store, Utc::now(), 10_000).unwrap();
    let inbox = store.folder_id(WellKnownFolder::Inbox).unwrap().unwrap();
    let report = |name: &str, (median, max): (f64, f64)| {
        println!("{name:>34}: median {median:.2} ms, max {max:.2} ms");
    };

    report(
        "first list page (grouped)",
        timed(15, || {
            store.list(&inbox, None, LIST_PAGE, false, true).unwrap()
        }),
    );
    report(
        "first list page (one per message)",
        timed(15, || {
            store.list(&inbox, None, LIST_PAGE, false, false).unwrap()
        }),
    );
    let first = store.list(&inbox, None, LIST_PAGE, false, true).unwrap();
    let cursor = first.last().unwrap().cursor();
    report(
        "next list page",
        timed(15, || {
            store
                .list(&inbox, Some(&cursor), LIST_PAGE, false, true)
                .unwrap()
        }),
    );
    let key = first[0].key.clone();
    let latest = first[0].latest_id.clone();
    report(
        "open a message (thread, body, layout)",
        timed(15, || {
            let thread = store.conversation(&key).unwrap();
            let body = store.body(&latest).unwrap().unwrap();
            (thread, prepare(&body))
        }),
    );
    // Click on Mail with a cached database: open the file, read the folders, the first page.
    let path = directory.path().join("mail.sqlite3");
    report(
        "open the cached database, folders, first page",
        timed(9, || {
            let store = MailStore::open(&path).unwrap();
            let folders = store.folders().unwrap();
            let inbox = store.folder_id(WellKnownFolder::Inbox).unwrap().unwrap();
            (
                folders,
                store.list(&inbox, None, LIST_PAGE, false, true).unwrap(),
            )
        }),
    );
    let heavy = heavy_body();
    println!("heavy body: {} KB", heavy.content.len() / 1024);
    report(
        "open a heavy message (layout)",
        timed(9, || prepare(&heavy)),
    );
}
