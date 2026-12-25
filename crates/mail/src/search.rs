//! Mail search: the typed forms, the local full-text query with its filters, the KQL Outlook
//! searches with, and merging both into one list, local hits first.

use std::collections::{BTreeSet, HashSet};

use chrono::{DateTime, Local, NaiveDate, TimeZone as _, Utc};
use graph::MailMessage;
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension as _, params_from_iter};

use crate::Result;
use crate::mail_store::{
    HIGHLIGHT_END, HIGHLIGHT_START, MailStore, SearchRow, refresh_conversations, upsert_message,
};

const SNIPPET_TOKENS: i64 = 12;

/// What a search asks for: free words, the typed forms and the filters.
///
/// Typed forms: `from:`, `to:`, `subject:`, `is:unread`, `is:flagged`, `has:attachment`
/// (or Outlook's `hasattachments:yes`),
/// `after:2026-01-31`, `before:2026-01-31`, `in:<folder name>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub words: Vec<String>,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Vec<String>,
    /// From this day on, local time.
    pub after: Option<NaiveDate>,
    /// Before this day, local time.
    pub before: Option<NaiveDate>,
    /// A folder id; `in:` gives a name for the caller to resolve.
    pub folder: Option<String>,
    pub folder_name: Option<String>,
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
}

impl SearchQuery {
    pub fn parse(text: &str) -> Self {
        let mut query = SearchQuery::default();
        for word in text.split_whitespace() {
            let (head, rest) = match word.split_once(':') {
                Some((head, rest)) if !rest.is_empty() => (head.to_ascii_lowercase(), rest),
                _ => (String::new(), word),
            };
            let clean = |text: &str| text.trim_matches('"').to_owned();
            match head.as_str() {
                "from" => query.from.push(clean(rest)),
                "to" => query.to.push(clean(rest)),
                "subject" => query.subject.push(clean(rest)),
                "is" if rest.eq_ignore_ascii_case("unread") => query.unread = true,
                "is" if rest.eq_ignore_ascii_case("flagged") => query.flagged = true,
                "has" if rest.to_ascii_lowercase().starts_with("attachment") => {
                    query.attachments = true
                }
                // Outlook's own form.
                "hasattachments" | "hasattachment"
                    if ["yes", "true"]
                        .iter()
                        .any(|on| rest.eq_ignore_ascii_case(on)) =>
                {
                    query.attachments = true
                }
                "after" if date(rest).is_some() => query.after = date(rest),
                "before" if date(rest).is_some() => query.before = date(rest),
                "in" => query.folder_name = Some(clean(rest)),
                _ => query.words.push(clean(word)),
            }
        }
        query
            .words
            .retain(|word| word.chars().any(char::is_alphanumeric));
        query
    }

    /// Words to look for, in any field or one.
    pub fn has_terms(&self) -> bool {
        [&self.words, &self.from, &self.to, &self.subject]
            .iter()
            .any(|list| {
                list.iter()
                    .any(|word| word.chars().any(char::is_alphanumeric))
            })
    }

    /// Nothing to search for at all.
    pub fn is_empty(&self) -> bool {
        !self.has_terms()
            && !self.unread
            && !self.flagged
            && !self.attachments
            && self.after.is_none()
            && self.before.is_none()
    }

    /// The words a hit is highlighted with.
    pub fn highlight_terms(&self) -> Vec<String> {
        self.words
            .iter()
            .chain(&self.subject)
            .chain(&self.from)
            .chain(&self.to)
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .cloned()
            .collect()
    }

    /// The FTS5 expression: every word, as a prefix; a typed form limits it to its column.
    fn match_expression(&self) -> Option<String> {
        let quoted = |text: &str| format!("\"{}\"*", text.replace('"', "\"\""));
        let terms: Vec<String> = self
            .words
            .iter()
            .map(|word| (None, word))
            .chain(self.from.iter().map(|word| (Some("sender"), word)))
            .chain(self.to.iter().map(|word| (Some("recipients"), word)))
            .chain(self.subject.iter().map(|word| (Some("subject"), word)))
            .filter(|(_, word)| word.chars().any(char::is_alphanumeric))
            .map(|(column, word)| match column {
                Some(column) => format!("{column} : {}", quoted(word)),
                None => quoted(word),
            })
            .collect();
        (!terms.is_empty()).then(|| terms.join(" "))
    }

    /// The KQL Outlook searches with. Read state and flags are not KQL: [`Self::admits`]
    /// checks them on what comes back. `None` when there is no word to send.
    pub fn kql(&self) -> Option<String> {
        if !self.has_terms() {
            return None;
        }
        let safe = |text: &str| -> String {
            text.chars()
                .filter(|character| !matches!(character, '"' | '\\' | '(' | ')'))
                .collect()
        };
        let mut parts: Vec<String> = self.words.iter().map(|word| safe(word)).collect();
        parts.extend(self.from.iter().map(|word| format!("from:{}", safe(word))));
        parts.extend(self.to.iter().map(|word| format!("to:{}", safe(word))));
        parts.extend(
            self.subject
                .iter()
                .map(|word| format!("subject:{}", safe(word))),
        );
        if self.attachments {
            parts.push("hasattachments:true".into());
        }
        if let Some(after) = self.after {
            parts.push(format!("received>={}", after.format("%Y-%m-%d")));
        }
        if let Some(before) = self.before {
            parts.push(format!("received<{}", before.format("%Y-%m-%d")));
        }
        parts.retain(|part| !part.is_empty());
        Some(parts.join(" "))
    }

    /// Whether a message Outlook found passes the filters KQL cannot express.
    pub fn admits(&self, message: &MailMessage) -> bool {
        (!self.unread || !message.is_read)
            && (!self.flagged || message.flagged)
            && (!self.attachments || message.has_attachments)
            && self
                .folder
                .as_ref()
                .is_none_or(|folder| &message.folder_id == folder)
            && self
                .after
                .is_none_or(|after| message.received >= day_start(after))
            && self
                .before
                .is_none_or(|before| message.received < day_start(before))
    }
}

fn date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

fn day_start(day: NaiveDate) -> DateTime<Utc> {
    let midnight = day.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|time| time.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&midnight))
}

/// Where a hit comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitSource {
    /// Mail on this device.
    Local,
    /// Found by Outlook only; kept on this device when opened.
    Outlook,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub row: SearchRow,
    pub source: HitSource,
}

impl MailStore {
    /// Mail on this device matching `query`, newest first.
    pub fn search_mail(&self, query: &SearchQuery, limit: usize) -> Result<Vec<SearchRow>> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let expression = query.match_expression();
        if query.has_terms() && expression.is_none() {
            return Ok(Vec::new());
        }
        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<SqlValue> = Vec::new();
        let snippet = match &expression {
            Some(expression) => {
                values.push(SqlValue::Text(expression.clone()));
                conditions.push("message_search MATCH ?".into());
                format!("snippet(message_search, -1, char(1), char(2), '…', {SNIPPET_TOKENS})")
            }
            None => "m.preview".into(),
        };
        if query.unread {
            conditions.push("m.is_read = 0".into());
        }
        if query.flagged {
            conditions.push("m.flagged = 1".into());
        }
        if query.attachments {
            conditions.push("m.has_attachments = 1".into());
        }
        if let Some(after) = query.after {
            conditions.push("m.received >= ?".into());
            values.push(SqlValue::Integer(day_start(after).timestamp_millis()));
        }
        if let Some(before) = query.before {
            conditions.push("m.received < ?".into());
            values.push(SqlValue::Integer(day_start(before).timestamp_millis()));
        }
        if let Some(folder) = &query.folder {
            conditions.push("m.folder_id = ?".into());
            values.push(SqlValue::Text(folder.clone()));
        }
        values.push(SqlValue::Integer(limit as i64));
        let from = if expression.is_some() {
            "message_search JOIN messages m ON m.rowid = message_search.rowid"
        } else {
            "messages m"
        };
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!(
            "SELECT m.id, m.folder_id, m.conv_key, m.subject,
                 CASE WHEN m.sender_name = '' THEN m.sender_address ELSE m.sender_name END,
                 {snippet}, m.received, m.is_read, m.flagged, m.has_attachments
             FROM {from} {where_clause}
             ORDER BY m.received DESC LIMIT ?"
        );
        let connection = self.lock();
        let mut statement = connection.prepare_cached(&sql)?;
        let rows = statement
            .query_map(params_from_iter(values), |row| {
                Ok(SearchRow {
                    message_id: row.get(0)?,
                    folder_id: row.get(1)?,
                    conv_key: row.get(2)?,
                    subject: row.get(3)?,
                    sender: row.get(4)?,
                    snippet: row.get(5)?,
                    received: row.get(6)?,
                    is_read: row.get(7)?,
                    flagged: row.get(8)?,
                    has_attachments: row.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Keeps a message Outlook found, so it opens like any other. The folder counts already
    /// hold it: they do not change.
    pub fn keep_found(&self, message: &MailMessage) -> Result<()> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let known: Option<i64> = transaction
            .prepare_cached("SELECT rowid FROM messages WHERE id = ?1")?
            .query_row([&message.id], |row| row.get(0))
            .optional()?;
        if known.is_none() {
            let mut touched = BTreeSet::new();
            let mut message = message.clone();
            crate::actions::overlay_pending(&transaction, &mut message)?;
            upsert_message(&transaction, &message, None, &mut touched)?;
            refresh_conversations(&transaction, &touched)?;
        }
        transaction.commit()?;
        Ok(())
    }
}

/// Local hits first, newest first, then what only Outlook found, at most `limit` in all.
pub fn merge_hits(
    local: Vec<SearchRow>,
    found: Vec<MailMessage>,
    query: &SearchQuery,
    limit: usize,
) -> Vec<SearchHit> {
    let known: HashSet<String> = local.iter().map(|row| row.message_id.clone()).collect();
    let terms = query.highlight_terms();
    let mut extra: Vec<SearchHit> = found
        .into_iter()
        .filter(|message| !known.contains(&message.id) && query.admits(message))
        .map(|message| SearchHit {
            row: SearchRow {
                snippet: highlight(&message.preview, &terms),
                sender: message
                    .from
                    .as_ref()
                    .map(|from| {
                        if from.name.is_empty() {
                            from.address.clone()
                        } else {
                            from.name.clone()
                        }
                    })
                    .unwrap_or_default(),
                conv_key: message
                    .conversation_id
                    .clone()
                    .unwrap_or_else(|| message.id.clone()),
                message_id: message.id,
                folder_id: message.folder_id,
                subject: message.subject,
                received: message.received.timestamp_millis(),
                is_read: message.is_read,
                flagged: message.flagged,
                has_attachments: message.has_attachments,
            },
            source: HitSource::Outlook,
        })
        .collect();
    extra.sort_by(|a, b| b.row.received.cmp(&a.row.received));
    let mut seen = HashSet::new();
    local
        .into_iter()
        .map(|row| SearchHit {
            row,
            source: HitSource::Local,
        })
        .chain(extra)
        .filter(|hit| seen.insert(hit.row.message_id.clone()))
        .take(limit)
        .collect()
}

/// Marks each word of `terms` found at the start of a word of `text`, as the local snippets
/// are marked, case ignored.
pub fn highlight(text: &str, terms: &[String]) -> String {
    let lower: Vec<String> = terms.iter().map(|term| term.to_lowercase()).collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut rest = text;
    let mut at_word_start = true;
    while let Some(character) = rest.chars().next() {
        if at_word_start && character.is_alphanumeric() {
            let tail = rest.to_lowercase();
            if let Some(term) = lower
                .iter()
                .filter(|term| !term.is_empty() && tail.starts_with(term.as_str()))
                .max_by_key(|term| term.len())
            {
                // The same number of characters in the original text.
                let count = term.chars().count();
                let end = rest
                    .char_indices()
                    .nth(count)
                    .map_or(rest.len(), |(index, _)| index);
                out.push(HIGHLIGHT_START);
                out.push_str(&rest[..end]);
                out.push(HIGHLIGHT_END);
                rest = &rest[end..];
                at_word_start = false;
                continue;
            }
        }
        at_word_start = !character.is_alphanumeric();
        out.push(character);
        rest = &rest[character.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod search_tests {
    use chrono::{NaiveDate, Utc};
    use graph::MailChange;

    use super::*;
    use crate::mail_store::mail_store_tests::message;

    fn store() -> (tempfile::TempDir, MailStore) {
        let directory = tempfile::tempdir().unwrap();
        let store = MailStore::open(&directory.path().join("mail.sqlite3")).unwrap();
        (directory, store)
    }

    #[test]
    fn outlooks_attachment_form_is_a_filter_not_a_word() {
        for typed in [
            "hasattachments:yes",
            "HasAttachments:true",
            "hasattachment:yes",
        ] {
            let query = SearchQuery::parse(&format!("from:priya {typed}"));
            assert!(query.attachments, "{typed}");
            assert!(query.words.is_empty(), "{typed}");
        }
        assert!(!SearchQuery::parse("hasattachments:no").attachments);
    }

    #[test]
    fn typed_forms_become_filters() {
        let query = SearchQuery::parse(
            "budget from:priya to:dana subject:q1 is:unread is:flagged has:attachments \
             after:2026-01-01 before:2026-02-01 in:Projects",
        );
        assert_eq!(query.words, ["budget"]);
        assert_eq!(query.from, ["priya"]);
        assert_eq!(query.to, ["dana"]);
        assert_eq!(query.subject, ["q1"]);
        assert!(query.unread && query.flagged && query.attachments);
        assert_eq!(query.after, NaiveDate::from_ymd_opt(2026, 1, 1));
        assert_eq!(query.before, NaiveDate::from_ymd_opt(2026, 2, 1));
        assert_eq!(query.folder_name.as_deref(), Some("Projects"));
        assert_eq!(
            query.kql().unwrap(),
            "budget from:priya to:dana subject:q1 hasattachments:true \
             received>=2026-01-01 received<2026-02-01"
        );
        assert!(SearchQuery::parse("is:unread").kql().is_none());
        assert!(SearchQuery::parse("  \" ").is_empty());
    }

    #[test]
    fn local_search_applies_the_filters() {
        let (_directory, store) = store();
        let day = |day| Utc.with_ymd_and_hms(2026, 12, day, 9, 0, 0).unwrap();
        let mut budget = message("m1", "inbox", "c1", day(1));
        budget.subject = "Budget review".into();
        budget.is_read = false;
        let mut old = message("m2", "inbox", "c2", day(2));
        old.subject = "Budget numbers".into();
        old.has_attachments = true;
        old.is_read = true;
        let mut elsewhere = message("m3", "archive", "c3", day(3));
        elsewhere.subject = "Budget archive".into();
        elsewhere.is_read = true;
        store
            .apply_changes(
                "inbox",
                &[MailChange::Upsert(budget), MailChange::Upsert(old)],
                None,
            )
            .unwrap();
        store
            .apply_changes("archive", &[MailChange::Upsert(elsewhere)], None)
            .unwrap();
        let ids = |text: &str, folder: Option<&str>| -> Vec<String> {
            let mut query = SearchQuery::parse(text);
            query.folder = folder.map(str::to_owned);
            store
                .search_mail(&query, 10)
                .unwrap()
                .into_iter()
                .map(|row| row.message_id)
                .collect()
        };
        assert_eq!(ids("budg", None), ["m3", "m2", "m1"]);
        assert_eq!(ids("budget is:unread", None), ["m1"]);
        assert_eq!(ids("budget has:attachment", None), ["m2"]);
        assert_eq!(ids("budget", Some("archive")), ["m3"]);
        assert_eq!(ids("is:unread", None), ["m1"]);
        assert_eq!(ids("subject:numbers", None), ["m2"]);
        let hit = &store.search_mail(&SearchQuery::parse("budget"), 1).unwrap()[0];
        assert!(hit.snippet.contains(HIGHLIGHT_START));
        assert_eq!(hit.conv_key, "c3");
    }

    #[test]
    fn merged_hits_put_local_first_without_doubles() {
        let at = |day| Utc.with_ymd_and_hms(2026, 12, day, 9, 0, 0).unwrap();
        let local = vec![SearchRow {
            message_id: "m1".into(),
            folder_id: "inbox".into(),
            conv_key: "c1".into(),
            subject: "Budget".into(),
            sender: "Priya".into(),
            snippet: "budget".into(),
            received: at(1).timestamp_millis(),
            is_read: true,
            flagged: false,
            has_attachments: false,
        }];
        let mut same = message("m1", "inbox", "c1", at(1));
        same.preview = "same".into();
        let mut newer = message("m2", "archive", "c2", at(5));
        newer.preview = "The Budget for 2027".into();
        let mut older = message("m3", "archive", "c3", at(3));
        older.preview = "budgets".into();
        let mut read = message("m4", "archive", "c4", at(4));
        read.is_read = true;
        let query = SearchQuery::parse("budget");
        let hits = merge_hits(
            local.clone(),
            vec![older.clone(), same, newer, read.clone()],
            &query,
            10,
        );
        let ids: Vec<&str> = hits.iter().map(|hit| hit.row.message_id.as_str()).collect();
        assert_eq!(ids, ["m1", "m2", "m4", "m3"]);
        assert_eq!(hits[0].source, HitSource::Local);
        assert_eq!(hits[1].source, HitSource::Outlook);
        assert_eq!(hits[1].row.snippet, "The \u{1}Budget\u{2} for 2027");
        // Outlook cannot filter read state: the merge does.
        let mut unread_only = SearchQuery::parse("budget is:unread");
        unread_only.unread = true;
        let hits = merge_hits(Vec::new(), vec![read, older], &unread_only, 10);
        assert!(hits.iter().all(|hit| hit.row.message_id != "m4"));
        assert_eq!(merge_hits(local, Vec::new(), &query, 0).len(), 0);
    }

    #[test]
    fn a_found_message_is_kept_without_changing_the_counts() {
        let (_directory, store) = store();
        let at = Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap();
        let mut found = message("m9", "inbox", "c9", at);
        found.is_read = false;
        store.keep_found(&found).unwrap();
        store.keep_found(&found).unwrap();
        assert_eq!(store.conversation("c9").unwrap().len(), 1);
    }

    #[test]
    fn highlight_marks_word_starts_only() {
        let terms = vec!["plan".to_owned()];
        assert_eq!(
            highlight("Plan the airplane plans", &terms),
            "\u{1}Plan\u{2} the airplane \u{1}plan\u{2}s"
        );
    }

    /// `cargo t -- --ignored search_over_ten_thousand --nocapture`: timings of the limits.
    #[test]
    #[ignore]
    fn search_over_ten_thousand() {
        let (_directory, store) = store();
        crate::demo::seed(&store, Utc::now(), 10_000).unwrap();
        for text in [
            "status",
            "numbers week 12",
            "from:priya",
            "is:unread",
            "zzzz",
        ] {
            let query = SearchQuery::parse(text);
            let mut times = Vec::new();
            let mut found = 0;
            for _ in 0..7 {
                let started = std::time::Instant::now();
                found = store.search_mail(&query, 200).unwrap().len();
                times.push(started.elapsed().as_secs_f64() * 1000.);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{text:>18}: {found:>3} hits, median {:.2} ms, max {:.2} ms",
                times[3], times[6]
            );
        }
    }
}
