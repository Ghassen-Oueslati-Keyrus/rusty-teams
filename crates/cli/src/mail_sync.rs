//! `teams-probe mail-sync`: a read-only run of the mail sync against the signed-in mailbox.
//! Fork only: see `docs/fork-mail.md`.
//!
//! It syncs the folder list and the Inbox into a throwaway mail database, loads one older page
//! and one body, and searches the local copy. It changes nothing on the server and prints only
//! counts, timings and error kinds: never a subject, an address or a body.

use std::time::Instant;

use chrono::Utc;
use graph::{Graph, WellKnownFolder};
use mail::{Limited, MailApi, MailStore, SyncConfig};

use crate::BoxedResult;

pub async fn check(graph: Graph, word: Option<&str>) -> BoxedResult<()> {
    let folder = tempfile_dir()?;
    let path = folder.join(mail::MAIL_DATABASE_FILE);
    let store = MailStore::open(&path)?;
    let api = Limited::new(graph);

    let started = Instant::now();
    match mail::refresh_folders(&api, &store).await {
        Ok(()) => println!(
            "folders        {} folders, well-known: {}  ({} ms)",
            store.folders()?.len(),
            well_known_names(&store)?,
            started.elapsed().as_millis()
        ),
        Err(error) => {
            println!("folders        failed: {}", kind(&error));
            return Ok(());
        }
    }
    let Some(inbox) = store.folder_id(WellKnownFolder::Inbox)? else {
        println!("inbox          not found");
        return Ok(());
    };

    let started = Instant::now();
    let mut first_page_ms = None;
    let outcome = mail::sync_folder(
        &api,
        &store,
        &inbox,
        SyncConfig::default(),
        Utc::now(),
        |_| {
            first_page_ms.get_or_insert(started.elapsed().as_millis());
        },
    )
    .await;
    match outcome {
        Ok(outcome) => println!(
            "inbox delta    {} pages, {} messages, {} removals, first page {} ms, all {} ms, delta link kept: {}",
            outcome.pages,
            outcome.upserts,
            outcome.removals,
            first_page_ms.unwrap_or_default(),
            started.elapsed().as_millis(),
            store.folder_sync(&inbox)?.delta_link.is_some()
        ),
        Err(error) => {
            println!("inbox delta    failed: {}", kind(&error));
            return Ok(());
        }
    }

    let started = Instant::now();
    match mail::sync_folder(
        &api,
        &store,
        &inbox,
        SyncConfig::default(),
        Utc::now(),
        |_| {},
    )
    .await
    {
        Ok(outcome) => println!(
            "inbox again    {} pages, {} changes ({} ms)",
            outcome.pages,
            outcome.upserts + outcome.removals,
            started.elapsed().as_millis()
        ),
        Err(error) => println!("inbox again    failed: {}", kind(&error)),
    }

    let grouped = store.list(&inbox, None, 50, false, true)?;
    println!(
        "list           {} conversations in the first page, {} cached messages",
        grouped.len(),
        store.message_count(&inbox)?
    );

    let started = Instant::now();
    match mail::load_older(&api, &store, &inbox, Utc::now()).await {
        Ok(count) => println!(
            "older page     {count} messages ({} ms)",
            started.elapsed().as_millis()
        ),
        Err(error) => println!("older page     failed: {}", kind(&error)),
    }

    if let Some(row) = grouped.first() {
        let started = Instant::now();
        match api.body(&row.latest_id).await {
            Ok(body) => {
                println!(
                    "body           html: {}, {} bytes ({} ms)",
                    body.html,
                    body.content.len(),
                    started.elapsed().as_millis()
                );
                store.set_body(&row.latest_id, &body, Utc::now())?;
            }
            Err(error) => println!("body           failed: {error}"),
        }
    }

    if let Some(word) = word {
        let started = Instant::now();
        let hits = store.search(word, 50)?;
        println!(
            "local search   {} hits ({} µs)",
            hits.len(),
            started.elapsed().as_micros()
        );
    }
    drop(store);
    std::fs::remove_dir_all(&folder)?;
    Ok(())
}

fn well_known_names(store: &MailStore) -> BoxedResult<String> {
    Ok(store
        .folders()?
        .iter()
        .filter_map(|folder| folder.well_known.map(|known| known.graph_name()))
        .collect::<Vec<_>>()
        .join(","))
}

fn kind(error: &mail::Error) -> String {
    match error {
        mail::Error::Api(api) => api.to_string(),
        mail::Error::Database(_) => "database".into(),
        other => other.to_string(),
    }
}

fn tempfile_dir() -> BoxedResult<std::path::PathBuf> {
    let folder = std::env::temp_dir().join(format!("teams-probe-mail-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}
