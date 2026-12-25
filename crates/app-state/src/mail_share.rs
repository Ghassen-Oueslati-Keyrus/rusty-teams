//! Fork only (docs/fork-mail.md): Mail's database for the agents feature and the MCP mail
//! tools. Mail shares it when its database opens; nothing here opens Mail.
//!
//! An agent action on a mail gets that mail and the earlier ones of its conversation: the
//! user chose the action on it. The MCP tools read only when the user turned on Mail settings >
//! Agents can read mail. Nothing here writes to the mailbox.

use std::sync::{Arc, Mutex};

use chrono::{Local, TimeZone, Utc};
use graph::{MailAddress, WellKnownFolder};
use mail::{MailStore, MessageDetail};
use mcp::{MailSummary, MailText, SourceError};

/// Agent runs on a mail carry this before the conversation key as their conversation id.
pub const MAIL_CONVERSATION_PREFIX: &str = "fork-mail:";
const NOT_OPENED: &str =
    "Mail has not been opened in rusty-teams in this session: open Mail once, then try again";
const NOT_SHARED: &str =
    "mail is not shared with agents (turn on rusty-teams Mail settings > Agents can read mail)";
const UNKNOWN_FOLDER: &str = "no such mail folder";
const UNKNOWN_MESSAGE: &str = "no such mail (use a message_id from search_mail or recent_mail)";
const THREAD_LIMIT: usize = 20;
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M";
/// The MCP tools give at most this much text of one mail.
const MAX_TEXT_CHARS: usize = 50_000;
/// An agent action gets at most this much of the mail it runs on. Agents take the prompt as one
/// command-line argument: Linux refuses one over 128 KiB, Windows a line over 32,767
/// characters. The earlier mails of the thread come as their previews.
const MAX_AGENT_CHARS: usize = 16_000;

struct Shared {
    store: Arc<MailStore>,
    mcp_allowed: bool,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn shared<T>(read: impl FnOnce(&Option<Shared>) -> T) -> T {
    read(
        &SHARED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

/// Mail's database is open: agents and, when allowed, the MCP tools may read it.
pub fn share(store: Arc<MailStore>, mcp_allowed: bool) {
    *SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Shared { store, mcp_allowed });
}

/// The Mail setting "Agents can read mail" changed.
pub fn set_mcp_allowed(allowed: bool) {
    if let Some(shared) = SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        shared.mcp_allowed = allowed;
    }
}

/// Mail closed (sign-out, org switch): nothing reads its database any more. Only the Mail
/// that shared `store` stops the share.
pub fn stop_sharing(store: &Arc<MailStore>) {
    let mut shared = SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if shared
        .as_ref()
        .is_some_and(|shared| Arc::ptr_eq(&shared.store, store))
    {
        *shared = None;
    }
}

pub fn conversation_id(conv_key: &str) -> String {
    format!("{MAIL_CONVERSATION_PREFIX}{conv_key}")
}

pub fn conv_key(conversation_id: &str) -> Option<&str> {
    conversation_id.strip_prefix(MAIL_CONVERSATION_PREFIX)
}

fn store() -> Option<Arc<MailStore>> {
    shared(|shared| shared.as_ref().map(|shared| shared.store.clone()))
}

fn store_for_mcp() -> Result<Arc<MailStore>, SourceError> {
    shared(|shared| match shared {
        None => Err(SourceError::Failed(NOT_OPENED.to_owned())),
        Some(shared) if !shared.mcp_allowed => Err(SourceError::Failed(NOT_SHARED.to_owned())),
        Some(shared) => Ok(shared.store.clone()),
    })
}

fn person(address: &MailAddress) -> String {
    if address.name.trim().is_empty() {
        address.address.clone()
    } else {
        address.name.clone()
    }
}

/// Ends of lines and list items in mail HTML.
static LINE_BREAKS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)<br\s*/?>|</?(p|div|tr|h[1-6]|blockquote|ol|ul)\b[^>]*>|<li\b[^>]*>")
        .expect("valid pattern")
});
/// Stands for a line break while the tags go: whitespace would be folded away.
const LINE_MARK: char = '\u{1e}';

/// Mail HTML as plain text that keeps its lines, list items marked "- ".
fn html_text(html: &str) -> String {
    let marked = LINE_BREAKS.replace_all(html, |found: &regex::Captures| {
        if found[0].to_ascii_lowercase().starts_with("<li") {
            format!("{LINE_MARK}- ")
        } else {
            LINE_MARK.to_string()
        }
    });
    let mut lines: Vec<String> = Vec::new();
    for line in store::plain_text(&marked).split(LINE_MARK) {
        let line = line.trim();
        if !line.is_empty() || lines.last().is_some_and(|last| !last.is_empty()) {
            lines.push(line.to_owned());
        }
    }
    lines.join("\n").trim().to_owned()
}

/// The body as plain text, and whether it was downloaded; else the preview.
fn text_of(store: &MailStore, message: &MessageDetail) -> (String, bool) {
    match store.body(&message.id) {
        Ok(Some(body)) => {
            let text = if body.html {
                html_text(&body.content)
            } else {
                body.content
            };
            (text.chars().take(MAX_TEXT_CHARS).collect(), true)
        }
        _ => (message.preview.clone(), false),
    }
}

fn local_time(received: i64) -> String {
    Local
        .timestamp_millis_opt(received)
        .single()
        .map(|time| time.format(TIME_FORMAT).to_string())
        .unwrap_or_default()
}

/// One earlier mail of the thread an agent gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierMail {
    pub sender: String,
    pub text: String,
    pub time: String,
}

/// What an agent action on a mail gets. Plain data: the agents code makes its prompt context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailContext {
    pub sender: String,
    pub chat: String,
    pub message: String,
    pub thread: Vec<EarlierMail>,
}

/// What an agent action on a mail gets: the mail, and the previews of the earlier mails of
/// its conversation (not drafts, not deleted ones). One body read: it runs on the UI thread.
pub fn agent_context(conversation_id: &str, message_id: &str) -> Option<MailContext> {
    let conv_key = conv_key(conversation_id)?;
    let store = store()?;
    let message = store.message(message_id).ok()??;
    let text: String = text_of(&store, &message)
        .0
        .chars()
        .take(MAX_AGENT_CHARS)
        .collect();
    let deleted = store.folder_id(WellKnownFolder::Deleted).ok().flatten();
    let mut earlier: Vec<MessageDetail> = store
        .conversation(conv_key)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.received < message.received && entry.id != message.id)
        .filter(|entry| !entry.is_draft && deleted.as_ref() != Some(&entry.folder_id))
        .collect();
    earlier.sort_by_key(|entry| entry.received);
    let skipped = earlier.len().saturating_sub(THREAD_LIMIT);
    let thread = earlier[skipped..]
        .iter()
        .map(|entry| EarlierMail {
            sender: person(&entry.from),
            text: entry.preview.clone(),
            time: local_time(entry.received),
        })
        .collect();
    Some(MailContext {
        sender: person(&message.from),
        chat: format!("Mail: {}", message.subject),
        message: format!("Subject: {}\n\n{text}", message.subject),
        thread,
    })
}

fn folder_names(store: &MailStore) -> Vec<(String, String)> {
    store
        .folders()
        .unwrap_or_default()
        .into_iter()
        .map(|folder| (folder.id, folder.name))
        .collect()
}

fn summary(message: &MessageDetail, folders: &[(String, String)]) -> MailSummary {
    MailSummary {
        message_id: message.id.clone(),
        conversation_key: message.conv_key.clone(),
        folder: folders
            .iter()
            .find(|(id, _)| *id == message.folder_id)
            .map(|(_, name)| name.clone())
            .unwrap_or_default(),
        from: person(&message.from),
        from_address: message.from.address.clone(),
        subject: message.subject.clone(),
        received: Utc
            .timestamp_millis_opt(message.received)
            .single()
            .map(|time| time.to_rfc3339())
            .unwrap_or_default(),
        preview: message.preview.clone(),
        unread: !message.is_read,
        flagged: message.flagged,
        has_attachments: message.has_attachments,
    }
}

fn failed(error: mail::Error) -> SourceError {
    SourceError::Failed(error.to_string())
}

fn summaries(
    store: &MailStore,
    ids: impl IntoIterator<Item = String>,
) -> Result<Vec<MailSummary>, SourceError> {
    let folders = folder_names(store);
    let mut found = Vec::new();
    for id in ids {
        if let Some(message) = store.message(&id).map_err(failed)? {
            found.push(summary(&message, &folders));
        }
    }
    Ok(found)
}

pub fn search(query: &str, limit: usize) -> Result<Vec<MailSummary>, SourceError> {
    let store = store_for_mcp()?;
    let hits = store.search(query, limit).map_err(failed)?;
    summaries(&store, hits.into_iter().map(|hit| hit.message_id))
}

pub fn recent(
    folder: Option<&str>,
    unread_only: bool,
    limit: usize,
) -> Result<Vec<MailSummary>, SourceError> {
    let store = store_for_mcp()?;
    let name = folder.unwrap_or("inbox").trim();
    let folder_id = match WellKnownFolder::from_graph_name(&name.to_ascii_lowercase()) {
        Some(known) => store.folder_id(known).map_err(failed)?,
        None => store
            .folders()
            .map_err(failed)?
            .into_iter()
            .find(|folder| folder.name.eq_ignore_ascii_case(name))
            .map(|folder| folder.id),
    }
    .ok_or_else(|| SourceError::Failed(UNKNOWN_FOLDER.to_owned()))?;
    let rows = store
        .list(&folder_id, None, limit, unread_only, false)
        .map_err(failed)?;
    summaries(&store, rows.into_iter().map(|row| row.latest_id))
}

pub fn read(message_id: &str) -> Result<MailText, SourceError> {
    let store = store_for_mcp()?;
    let message = store
        .message(message_id)
        .map_err(failed)?
        .ok_or_else(|| SourceError::Failed(UNKNOWN_MESSAGE.to_owned()))?;
    let (text, body_cached) = text_of(&store, &message);
    let files = store
        .message_files(message_id)
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .filter(|file| !file.is_inline)
        .map(|file| file.name)
        .collect();
    let addresses = |list: &[MailAddress]| list.iter().map(person).collect();
    Ok(MailText {
        summary: summary(&message, &folder_names(&store)),
        to: addresses(&message.to),
        cc: addresses(&message.cc),
        text,
        body_cached,
        files,
    })
}

#[cfg(test)]
mod mail_share_tests {
    use super::*;

    #[test]
    fn mail_html_keeps_its_lines_and_list_items() {
        assert_eq!(
            html_text(
                "<p>Hi all,<br>Here is the plan:</p><ol><li>Freeze</li><li>Tag <b>it</b></li></ol>See you<div>Thanks</div>"
            ),
            "Hi all,\nHere is the plan:\n\n- Freeze\n- Tag it\nSee you\nThanks"
        );
    }

    /// One test: the share is a process global.
    #[test]
    fn agents_get_a_mail_with_its_thread_and_mcp_reads_only_when_allowed() {
        let store = Arc::new(MailStore::open_in_memory().unwrap());
        mail::demo::seed(&store, Utc::now(), 0).unwrap();
        let inbox = store.folder_id(WellKnownFolder::Inbox).unwrap().unwrap();
        let row = store
            .list(&inbox, None, 50, false, true)
            .unwrap()
            .into_iter()
            .find(|row| row.count > 1)
            .expect("the demo has a conversation of several mails");

        stop_sharing(&store);
        assert!(agent_context(&conversation_id(&row.key), &row.latest_id).is_none());
        assert!(search("plan", 5).is_err());

        share(store.clone(), false);
        let context = agent_context(&conversation_id(&row.key), &row.latest_id).unwrap();
        assert!(context.message.starts_with("Subject: "));
        // The earlier mails of the conversation, from every folder (a reply sent is too).
        let deleted = store.folder_id(WellKnownFolder::Deleted).unwrap();
        let earlier = store
            .conversation(&row.key)
            .unwrap()
            .iter()
            .filter(|entry| !entry.is_draft && deleted.as_ref() != Some(&entry.folder_id))
            .count()
            - 1;
        assert_eq!(context.thread.len(), earlier);
        assert!(earlier >= row.count as usize - 1);
        assert!(
            agent_context(&row.key, &row.latest_id).is_none(),
            "not a mail id"
        );
        let refused = recent(None, false, 5).unwrap_err().to_string();
        assert!(refused.contains("not shared"), "{refused}");

        set_mcp_allowed(true);
        let inbox_mail = recent(None, false, 5).unwrap();
        assert!(!inbox_mail.is_empty());
        assert!(
            inbox_mail
                .windows(2)
                .all(|pair| pair[0].received >= pair[1].received)
        );
        let one = read(&inbox_mail[0].message_id).unwrap();
        assert_eq!(one.summary.message_id, inbox_mail[0].message_id);
        assert!(read("nope").is_err());
        assert!(recent(Some("no such folder"), false, 5).is_err());
        stop_sharing(&Arc::new(MailStore::open_in_memory().unwrap()));
        assert!(
            search("plan", 5).is_ok(),
            "another store does not stop this share"
        );
        stop_sharing(&store);
        assert!(search("plan", 5).is_err());
    }
}
