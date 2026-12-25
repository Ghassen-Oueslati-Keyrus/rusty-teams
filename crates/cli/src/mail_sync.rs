//! `teams-probe mail-sync`: a read-only run of the mail sync against the signed-in mailbox.
//! Fork only: see `docs/fork-mail.md`.
//!
//! It syncs the folder list and the Inbox into a throwaway mail database, loads one older page
//! and one body, searches the local copy and Outlook, and lists the files of one message with
//! files (and fetches one). It changes nothing on the server and prints only counts, timings and
//! error kinds: never a subject, an address or a body.
//!
//! `--draft-to ADDRESS` is the one write, and only on request: it saves a new draft to that
//! address with a small text file through the app's own draft code, marks it with the category
//! the Done button gives, checks Outlook's copy, then discards it as Outlook's Discard does (to
//! Deleted Items). Nothing is sent.

use std::time::Instant;

use chrono::Utc;
use graph::MailAddress;
use graph::{Graph, WellKnownFolder};
use mail::compose::ComposeKind;
use mail::{DraftFile, Limited, LocalDraft, MailApi, MailStore, SyncConfig};

use crate::BoxedResult;

/// Opens Inbox delta links of three shapes, then polls them: which shapes report changes made
/// in Outlook meanwhile (a read state flipped there). Prints counts only.
pub async fn delta_watch(graph: &Graph, seconds: u64) -> BoxedResult<()> {
    let since = (Utc::now() - chrono::Duration::days(30))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let base = "https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages/delta?$select=id,isRead,receivedDateTime";
    let shapes = [
        (
            "filter+orderby",
            format!(
                "{base}&$filter=receivedDateTime%20ge%20{since}&$orderby=receivedDateTime%20desc"
            ),
        ),
        (
            "filter only   ",
            format!("{base}&$filter=receivedDateTime%20ge%20{since}"),
        ),
        ("plain         ", base.to_owned()),
    ];
    let mut links = Vec::new();
    for (name, url) in shapes {
        let mut link = url;
        let mut pages = 0;
        let delta = loop {
            let page = graph.mail_delta_at(&link).await?;
            pages += 1;
            if let Some(next) = page.next_link {
                link = next;
                if pages > 400 {
                    break None;
                }
                continue;
            }
            break page.delta_link;
        };
        println!("{name} opened after {pages} pages: {}", delta.is_some());
        if let Some(delta) = delta {
            links.push((name, delta));
        }
    }
    println!("now flip a read state in Outlook; watching {seconds} s");
    let started = Instant::now();
    while started.elapsed().as_secs() < seconds {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        for (name, link) in &mut links {
            let page = graph.mail_delta_at(link).await?;
            let removed = page
                .changes
                .iter()
                .filter(|change| matches!(change, graph::MailChange::Removed(_)))
                .count();
            println!(
                "{:>4} s  {name}  {} changed, {removed} removed",
                started.elapsed().as_secs(),
                page.changes.len() - removed
            );
            if let Some(next) = page.delta_link {
                *link = next;
            }
        }
    }
    Ok(())
}

pub async fn check(graph: Graph, word: Option<&str>, draft_to: Option<&str>) -> BoxedResult<()> {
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
    if let Some(word) = word {
        let started = Instant::now();
        // The query the app sends; the URL puts the quotes around it.
        let kql = mail::SearchQuery::parse(word).kql().unwrap_or_default();
        match api.search(None, &kql).await {
            Ok(found) => println!(
                "outlook search {} hits ({} ms)",
                found.len(),
                started.elapsed().as_millis()
            ),
            Err(error) => println!("outlook search failed: {error}"),
        }
    }

    files(&api, &store, &inbox).await?;

    if let Some(address) = draft_to {
        draft(&api, &store, address).await?;
    }

    drop(store);
    std::fs::remove_dir_all(&folder)?;
    Ok(())
}

/// The files of the newest cached message that has some: the list, `cid:` pictures among them,
/// and the bytes of one file.
async fn files<A: MailApi>(api: &A, store: &MailStore, inbox: &str) -> BoxedResult<()> {
    let rows = store.list(inbox, None, 200, false, false)?;
    let Some(row) = rows.iter().find(|row| row.has_attachments) else {
        println!("files          no cached message with files");
        return Ok(());
    };
    let started = Instant::now();
    let list = match api.attachments(&row.key).await {
        Ok(list) => list,
        Err(error) => {
            println!("files          failed: {error}");
            return Ok(());
        }
    };
    println!(
        "files          {} files, {} inline, {} with a content id ({} ms)",
        list.len(),
        list.iter().filter(|file| file.is_inline).count(),
        list.iter().filter(|file| file.content_id.is_some()).count(),
        started.elapsed().as_millis()
    );
    if let Some(file) = list.iter().min_by_key(|file| file.size) {
        let started = Instant::now();
        match api.attachment_bytes(&row.key, &file.id).await {
            Ok(bytes) => println!(
                "file bytes     {} bytes, listed as {} ({} ms)",
                bytes.len(),
                file.size,
                started.elapsed().as_millis()
            ),
            Err(error) => println!("file bytes     failed: {error}"),
        }
    }
    Ok(())
}

async fn draft(api: &Limited<Graph>, store: &MailStore, address: &str) -> BoxedResult<()> {
    let local_id = "teams-probe-draft";
    let mut draft = LocalDraft::new(local_id.into(), ComposeKind::New, Utc::now());
    draft.to = vec![MailAddress {
        name: String::new(),
        address: address.to_owned(),
    }];
    draft.subject = "Rusty Teams probe draft, safe to delete".into();
    draft.body_text = "A test draft from teams-probe. It is discarded at once.".into();
    draft.body_html = format!("<p>{}</p>", draft.body_text);
    store.save_local_draft(&draft)?;
    let file = DraftFile {
        local_id: "teams-probe-file".into(),
        name: "probe.txt".into(),
        content_type: "text/plain".into(),
        size: 2048,
        content_id: None,
        server_id: None,
    };
    store.add_draft_file(local_id, &file, &[b'x'; 2048])?;

    let started = Instant::now();
    // What the Done button does without the right to send: save with files, then the category.
    match mail::mark_ready(api, store, local_id, None).await {
        Ok(marked) => println!(
            "draft          saved to Outlook and marked: {marked} ({} ms)",
            started.elapsed().as_millis()
        ),
        Err(error) => println!("draft          failed: {}", kind(&error)),
    }
    let server_id = store
        .local_draft(local_id)?
        .and_then(|draft| draft.server_id);
    if let Some(server_id) = &server_id {
        match api.inner().mail_categories(server_id).await {
            Ok(names) => println!(
                "draft category Outlook has {}: {}",
                mail::READY_CATEGORY,
                names.iter().any(|name| name == mail::READY_CATEGORY)
            ),
            Err(error) => println!("draft category failed: {error}"),
        }
        match api.attachments(server_id).await {
            Ok(list) => println!("draft files    Outlook lists {} files", list.len()),
            Err(error) => println!("draft files    failed: {error}"),
        }
    }
    match mail::discard_draft(Some(api), store, local_id).await {
        Ok(()) => println!(
            "draft discard  done{}",
            if server_id.is_some() {
                " (moved to Deleted Items)"
            } else {
                ""
            }
        ),
        Err(error) => println!("draft discard  failed: {}", kind(&error)),
    }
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
