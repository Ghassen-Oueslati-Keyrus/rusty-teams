//! The files attached to received mail: their list is kept with the message, so it shows
//! offline; their bytes are fetched when a picture shows or a file is saved.

use chrono::{DateTime, Utc};
use graph::MailAttachment;
use rusqlite::{OptionalExtension as _, params};
use serde_json::{Value, json};

use crate::api::MailApi;
use crate::mail_store::MailStore;
use crate::{Result, demo};

/// Pictures shown in a body are fetched up to this size; larger ones stay a placeholder.
pub const INLINE_PICTURE_LIMIT: u64 = 8 * 1024 * 1024;

impl MailStore {
    pub fn set_message_files(
        &self,
        message_id: &str,
        files: &[MailAttachment],
        now: DateTime<Utc>,
    ) -> Result<()> {
        let encoded = Value::Array(files.iter().map(encode).collect()).to_string();
        self.lock().execute(
            "INSERT OR REPLACE INTO message_files (message_id, files, fetched_at)
             VALUES (?1, ?2, ?3)",
            params![message_id, encoded, now.timestamp_millis()],
        )?;
        Ok(())
    }

    /// The files of a message, when their list was fetched before.
    pub fn message_files(&self, message_id: &str) -> Result<Option<Vec<MailAttachment>>> {
        let stored: Option<String> = self
            .lock()
            .prepare_cached("SELECT files FROM message_files WHERE message_id = ?1")?
            .query_row([message_id], |row| row.get(0))
            .optional()?;
        Ok(stored.map(|text| decode_all(&text)))
    }
}

/// The files of a message: from this device when known, else from Outlook (and kept).
pub async fn message_files<A: MailApi>(
    api: Option<&A>,
    store: &MailStore,
    message_id: &str,
) -> Result<Vec<MailAttachment>> {
    if let Some(files) = store.message_files(message_id)? {
        return Ok(files);
    }
    let Some(api) = api else {
        return Ok(Vec::new());
    };
    let files = api.attachments(message_id).await?;
    store.set_message_files(message_id, &files, Utc::now())?;
    Ok(files)
}

/// The bytes of one file. The demo mailbox makes its own.
pub async fn file_bytes<A: MailApi>(
    api: Option<&A>,
    message_id: &str,
    file: &MailAttachment,
) -> Result<Vec<u8>> {
    match api {
        Some(api) => Ok(api.attachment_bytes(message_id, &file.id).await?),
        None => Ok(demo::file_bytes(&file.id)),
    }
}

/// The file a `cid:` picture names, as Outlook gives `contentId` with or without `<>`.
pub fn inline_file<'a>(files: &'a [MailAttachment], url: &str) -> Option<&'a MailAttachment> {
    let wanted = url.strip_prefix("cid:").unwrap_or(url);
    let wanted = wanted.trim_matches(['<', '>']);
    files.iter().find(|file| {
        file.content_id
            .as_deref()
            .is_some_and(|id| id.trim_matches(['<', '>']).eq_ignore_ascii_case(wanted))
    })
}

fn encode(file: &MailAttachment) -> Value {
    json!({
        "id": file.id,
        "name": file.name,
        "contentType": file.content_type,
        "size": file.size,
        "isInline": file.is_inline,
        "contentId": file.content_id,
    })
}

fn decode_all(text: &str) -> Vec<MailAttachment> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            Some(MailAttachment {
                id: item.get("id")?.as_str()?.to_owned(),
                name: item.get("name")?.as_str()?.to_owned(),
                content_type: item.get("contentType")?.as_str()?.to_owned(),
                size: item.get("size")?.as_u64()?,
                is_inline: item.get("isInline")?.as_bool()?,
                content_id: item
                    .get("contentId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect()
}

#[cfg(test)]
mod files_tests {
    use chrono::Utc;
    use graph::MailAttachment;

    use super::inline_file;
    use crate::mail_store::MailStore;

    fn file(id: &str, content_id: Option<&str>) -> MailAttachment {
        MailAttachment {
            id: id.into(),
            name: format!("{id}.png"),
            content_type: "image/png".into(),
            size: 10,
            is_inline: content_id.is_some(),
            content_id: content_id.map(str::to_owned),
        }
    }

    #[test]
    fn the_file_list_is_kept_and_goes_with_its_message() {
        let directory = tempfile::tempdir().unwrap();
        let store = MailStore::open(&directory.path().join("mail.sqlite3")).unwrap();
        assert_eq!(store.message_files("m1").unwrap(), None);
        let files = vec![file("a", None), file("b", Some("<logo@x>"))];
        store.set_message_files("m1", &files, Utc::now()).unwrap();
        assert_eq!(store.message_files("m1").unwrap(), Some(files));
    }

    #[test]
    fn a_cid_picture_finds_its_file_with_or_without_brackets() {
        let files = [file("a", None), file("b", Some("<Logo@X>"))];
        assert_eq!(inline_file(&files, "cid:logo@x").unwrap().id, "b");
        assert_eq!(inline_file(&files, "cid:<logo@x>").unwrap().id, "b");
        assert!(inline_file(&files, "cid:other").is_none());
    }
}
