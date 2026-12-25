//! Triage: a change shows in the cache at once and waits in `pending_actions` until Outlook has
//! it. The queue keeps one row per message and kind, so toggling twice sends nothing and a
//! replay never sends a change twice. Each row keeps what the message held before, to roll back
//! a change Outlook refuses.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use graph::{MailMessage, MailUpdate};
use rusqlite::{OptionalExtension, Transaction, params};

use crate::api::{ApiError, MailApi};
use crate::error::Result;
use crate::mail_store::{MailStore, adjust_counts, refresh_conversations, unread_state};

/// A triage change of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Triage {
    Read(bool),
    Flag(bool),
    /// To this folder id. Delete is a move to Deleted Items; nothing deletes for good.
    Move(String),
}

impl Triage {
    fn kind(&self) -> &'static str {
        match self {
            Triage::Read(_) => "read",
            Triage::Flag(_) => "flag",
            Triage::Move(_) => "move",
        }
    }

    fn value(&self) -> String {
        match self {
            Triage::Read(value) | Triage::Flag(value) => if *value { "1" } else { "0" }.to_owned(),
            Triage::Move(folder) => folder.clone(),
        }
    }

    fn parse(kind: &str, value: &str) -> Option<Triage> {
        match kind {
            "read" => Some(Triage::Read(value == "1")),
            "flag" => Some(Triage::Flag(value == "1")),
            "move" => Some(Triage::Move(value.to_owned())),
            _ => None,
        }
    }
}

/// A change Outlook does not have yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAction {
    pub seq: i64,
    pub message_id: String,
    pub action: Triage,
    /// What the message held before, which Outlook still holds.
    pub previous: Triage,
}

/// What a message held before a change: undoing applies these.
pub type Undo = Vec<(String, Triage)>;

impl MailStore {
    /// Applies `action` to each cached message and queues it for Outlook. Returns what each
    /// changed message held before; messages already in that state are left out.
    pub fn triage(
        &self,
        message_ids: &[String],
        action: &Triage,
        now: DateTime<Utc>,
    ) -> Result<Undo> {
        self.bump_triage();
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let mut touched = BTreeSet::new();
        let mut undo = Vec::new();
        for id in message_ids {
            let Some(previous) = set_local(&transaction, id, action, &mut touched)? else {
                continue;
            };
            queue(&transaction, id, action, &previous, now)?;
            undo.push((id.clone(), previous));
        }
        refresh_conversations(&transaction, &touched)?;
        transaction.commit()?;
        Ok(undo)
    }

    /// Puts each message back as it was before a change, queueing what Outlook then needs.
    pub fn undo(&self, undo: &Undo, now: DateTime<Utc>) -> Result<()> {
        self.bump_triage();
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let mut touched = BTreeSet::new();
        for (id, previous) in undo {
            if let Some(current) = set_local(&transaction, id, previous, &mut touched)? {
                queue(&transaction, id, previous, &current, now)?;
            }
        }
        refresh_conversations(&transaction, &touched)?;
        transaction.commit()?;
        Ok(())
    }

    fn bump_triage(&self) {
        self.triage_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Changes with every triage and every answer Outlook gives to one.
    pub fn triage_epoch(&self) -> u64 {
        self.triage_epoch.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Takes Outlook's read and flag state of cached messages, which delta does not report
    /// when they change in Outlook. A change of ours still queued for Outlook wins. `epoch` is
    /// [`Self::triage_epoch`] from before Outlook was asked: if a triage or its reply came in
    /// between, the answer may predate it, so nothing is taken. Returns how many messages
    /// changed.
    pub fn apply_states(&self, states: &[graph::MessageState], epoch: u64) -> Result<usize> {
        let mut connection = self.lock();
        if self.triage_epoch() != epoch {
            return Ok(0);
        }
        let transaction = connection.transaction()?;
        let mut touched = BTreeSet::new();
        let mut changed = 0;
        for state in states {
            let mut moved = false;
            for action in [Triage::Read(state.is_read), Triage::Flag(state.flagged)] {
                let queued: Option<i64> = transaction
                    .prepare_cached(
                        "SELECT 1 FROM pending_actions WHERE message_id = ?1 AND kind = ?2",
                    )?
                    .query_row(params![state.id, action.kind()], |row| row.get(0))
                    .optional()?;
                if queued.is_none()
                    && set_local(&transaction, &state.id, &action, &mut touched)?.is_some()
                {
                    moved = true;
                }
            }
            changed += usize::from(moved);
        }
        refresh_conversations(&transaction, &touched)?;
        transaction.commit()?;
        Ok(changed)
    }

    /// Outlook's unread count of a folder, after changes this device only learnt of. Kept as
    /// ours while a change of ours is queued or one came in since `epoch`: Outlook's count does
    /// not hold it yet.
    pub fn set_folder_unread(&self, folder_id: &str, unread: u32, epoch: u64) -> Result<()> {
        let connection = self.lock();
        let queued: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pending_actions WHERE kind IN ('read', 'move')",
            [],
            |row| row.get(0),
        )?;
        if queued > 0 || self.triage_epoch() != epoch {
            return Ok(());
        }
        connection
            .prepare_cached("UPDATE folders SET unread = ?2 WHERE id = ?1")?
            .execute(params![folder_id, unread])?;
        Ok(())
    }

    /// Queued changes, oldest first.
    pub fn pending_actions(&self) -> Result<Vec<PendingAction>> {
        let connection = self.lock();
        let mut statement = connection.prepare_cached(
            "SELECT seq, message_id, kind, value, previous FROM pending_actions ORDER BY seq",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut pending = Vec::new();
        for row in rows {
            let (seq, message_id, kind, value, previous) = row?;
            if let (Some(action), Some(previous)) = (
                Triage::parse(&kind, &value),
                Triage::parse(&kind, &previous),
            ) {
                pending.push(PendingAction {
                    seq,
                    message_id,
                    action,
                    previous,
                });
            }
        }
        Ok(pending)
    }

    /// Outlook took `sent`. The user may have changed the message again meanwhile: then the
    /// row stays, against what Outlook now holds.
    pub fn complete_action(&self, sent: &PendingAction, now: DateTime<Utc>) -> Result<()> {
        self.bump_triage();
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let current: Option<String> = transaction
            .prepare_cached(
                "SELECT value FROM pending_actions WHERE message_id = ?1 AND kind = ?2",
            )?
            .query_row(params![sent.message_id, sent.action.kind()], |row| {
                row.get(0)
            })
            .optional()?;
        let sent_value = sent.action.value();
        match current {
            Some(value) if value == sent_value => {
                transaction.execute(
                    "DELETE FROM pending_actions WHERE message_id = ?1 AND kind = ?2",
                    params![sent.message_id, sent.action.kind()],
                )?;
            }
            Some(_) => {
                transaction.execute(
                    "UPDATE pending_actions SET previous = ?3 WHERE message_id = ?1 AND kind = ?2",
                    params![sent.message_id, sent.action.kind(), sent_value],
                )?;
            }
            // Undone while it was on its way: Outlook needs the old state again.
            None => {
                transaction.execute(
                    "INSERT INTO pending_actions (message_id, kind, value, previous, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        sent.message_id,
                        sent.action.kind(),
                        sent.previous.value(),
                        sent_value,
                        now.timestamp_millis()
                    ],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Outlook refused `refused`: the cache goes back to what Outlook holds, unless the user
    /// changed the message again since.
    pub fn reject_action(&self, refused: &PendingAction) -> Result<()> {
        self.bump_triage();
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let mut touched = BTreeSet::new();
        let current = current_value(&transaction, &refused.message_id, &refused.action)?;
        if current.as_ref() == Some(&refused.action) {
            set_local(
                &transaction,
                &refused.message_id,
                &refused.previous,
                &mut touched,
            )?;
        }
        transaction.execute(
            "DELETE FROM pending_actions WHERE message_id = ?1 AND kind = ?2",
            params![refused.message_id, refused.action.kind()],
        )?;
        refresh_conversations(&transaction, &touched)?;
        transaction.commit()?;
        Ok(())
    }

    /// The message is gone from Outlook: its queued changes go too.
    pub fn drop_actions(&self, message_id: &str) -> Result<()> {
        self.bump_triage();
        self.lock().execute(
            "DELETE FROM pending_actions WHERE message_id = ?1",
            [message_id],
        )?;
        Ok(())
    }

    pub fn pending_count(&self) -> Result<usize> {
        Ok(self
            .lock()
            .query_row("SELECT COUNT(*) FROM pending_actions", [], |row| {
                row.get::<_, i64>(0)
            })? as usize)
    }
}

/// The message's state of `action`'s kind in the cache.
fn current_value(
    transaction: &Transaction<'_>,
    message_id: &str,
    action: &Triage,
) -> Result<Option<Triage>> {
    let row: Option<(String, bool, bool)> = transaction
        .prepare_cached("SELECT folder_id, is_read, flagged FROM messages WHERE id = ?1")?
        .query_row([message_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(row.map(|(folder, read, flagged)| match action {
        Triage::Read(_) => Triage::Read(read),
        Triage::Flag(_) => Triage::Flag(flagged),
        Triage::Move(_) => Triage::Move(folder),
    }))
}

/// Applies `action` to the cached message. Returns what it held before, or `None` when the
/// message is not cached or already in that state.
fn set_local(
    transaction: &Transaction<'_>,
    message_id: &str,
    action: &Triage,
    touched: &mut BTreeSet<(String, String)>,
) -> Result<Option<Triage>> {
    let Some(previous) = current_value(transaction, message_id, action)? else {
        return Ok(None);
    };
    if &previous == action {
        return Ok(None);
    }
    let before = unread_state(transaction, message_id)?;
    let conv_key: String = transaction
        .prepare_cached("SELECT conv_key FROM messages WHERE id = ?1")?
        .query_row([message_id], |row| row.get(0))?;
    match action {
        Triage::Read(read) => transaction
            .prepare_cached("UPDATE messages SET is_read = ?2 WHERE id = ?1")?
            .execute(params![message_id, read])?,
        Triage::Flag(flagged) => transaction
            .prepare_cached("UPDATE messages SET flagged = ?2 WHERE id = ?1")?
            .execute(params![message_id, flagged])?,
        Triage::Move(folder) => transaction
            .prepare_cached("UPDATE messages SET folder_id = ?2 WHERE id = ?1")?
            .execute(params![message_id, folder])?,
    };
    let after = unread_state(transaction, message_id)?;
    adjust_counts(transaction, before.clone(), after.clone())?;
    for (folder, _) in before.into_iter().chain(after) {
        touched.insert((folder, conv_key.clone()));
    }
    Ok(Some(previous))
}

fn queue(
    transaction: &Transaction<'_>,
    message_id: &str,
    action: &Triage,
    previous: &Triage,
    now: DateTime<Utc>,
) -> Result<()> {
    let queued: Option<String> = transaction
        .prepare_cached("SELECT previous FROM pending_actions WHERE message_id = ?1 AND kind = ?2")?
        .query_row(params![message_id, action.kind()], |row| row.get(0))
        .optional()?;
    match queued {
        // Back to what Outlook holds: nothing to send.
        Some(outlook) if outlook == action.value() => {
            transaction
                .prepare_cached("DELETE FROM pending_actions WHERE message_id = ?1 AND kind = ?2")?
                .execute(params![message_id, action.kind()])?;
        }
        Some(_) => {
            transaction
                .prepare_cached(
                    "UPDATE pending_actions SET value = ?3 WHERE message_id = ?1 AND kind = ?2",
                )?
                .execute(params![message_id, action.kind(), action.value()])?;
        }
        None => {
            transaction
                .prepare_cached(
                    "INSERT INTO pending_actions (message_id, kind, value, previous, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?
                .execute(params![
                    message_id,
                    action.kind(),
                    action.value(),
                    previous.value(),
                    now.timestamp_millis()
                ])?;
        }
    }
    Ok(())
}

/// Puts queued changes over a message as a sync page reports it.
pub(crate) fn overlay_pending(
    transaction: &Transaction<'_>,
    message: &mut MailMessage,
) -> Result<()> {
    let mut statement = transaction
        .prepare_cached("SELECT kind, value FROM pending_actions WHERE message_id = ?1")?;
    let rows = statement.query_map([&message.id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (kind, value) = row?;
        match Triage::parse(&kind, &value) {
            Some(Triage::Read(read)) => message.is_read = read,
            Some(Triage::Flag(flagged)) => message.flagged = flagged,
            Some(Triage::Move(folder)) => message.folder_id = folder,
            None => {}
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Replay {
    pub sent: usize,
    /// Refused by Outlook and rolled back in the cache.
    pub rejected: Vec<PendingAction>,
    /// Why the replay stopped early; the rest waits for the next one.
    pub stopped: Option<ApiError>,
}

/// Sends queued changes in order. Offline, throttled or signed out, it stops and leaves the rest
/// queued. A change Outlook refuses is rolled back; one for a message Outlook no longer has is
/// dropped.
pub async fn replay_actions<A: MailApi>(api: &A, store: &MailStore) -> Result<Replay> {
    let mut replay = Replay::default();
    for action in store.pending_actions()? {
        let sent = match &action.action {
            Triage::Read(read) => {
                api.update(&action.message_id, MailUpdate::Read(*read))
                    .await
            }
            Triage::Flag(flagged) => {
                api.update(&action.message_id, MailUpdate::Flagged(*flagged))
                    .await
            }
            Triage::Move(folder) => api.move_to(&action.message_id, folder).await,
        };
        match sent {
            Ok(()) => {
                store.complete_action(&action, Utc::now())?;
                replay.sent += 1;
            }
            Err(ApiError::Refused { status: 404 }) => store.drop_actions(&action.message_id)?,
            Err(ApiError::Refused { .. } | ApiError::Unexpected | ApiError::Gone) => {
                store.reject_action(&action)?;
                replay.rejected.push(action);
            }
            Err(error) => {
                replay.stopped = Some(error);
                break;
            }
        }
    }
    Ok(replay)
}

#[cfg(test)]
mod actions_tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use graph::{MailBody, MailChange, MailDeltaPage, MailFolder, WellKnownFolder};

    use super::*;
    use crate::api::ApiResult;
    use crate::mail_store::mail_store_tests::{at, message, store_with_inbox};

    /// Answers writes from a script and records them.
    #[derive(Default)]
    struct Writes {
        answers: Mutex<VecDeque<ApiResult<()>>>,
        sent: Mutex<Vec<String>>,
    }

    impl Writes {
        fn answering(answers: Vec<ApiResult<()>>) -> Self {
            Writes {
                answers: Mutex::new(answers.into()),
                sent: Mutex::default(),
            }
        }

        fn answer(&self, call: String) -> ApiResult<()> {
            self.sent.lock().unwrap().push(call);
            self.answers.lock().unwrap().pop_front().unwrap_or(Ok(()))
        }

        fn sent(&self) -> Vec<String> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl MailApi for Writes {
        async fn well_known_folders(&self) -> ApiResult<Vec<(WellKnownFolder, String)>> {
            Ok(Vec::new())
        }
        async fn folders(&self) -> ApiResult<Vec<MailFolder>> {
            Ok(Vec::new())
        }
        async fn delta_start(&self, _: &str, _: DateTime<Utc>) -> ApiResult<MailDeltaPage> {
            Err(ApiError::Unexpected)
        }
        async fn delta_at(&self, _: &str) -> ApiResult<MailDeltaPage> {
            Err(ApiError::Unexpected)
        }
        async fn older(&self, _: &str, _: DateTime<Utc>) -> ApiResult<Vec<MailMessage>> {
            Ok(Vec::new())
        }
        async fn body(&self, _: &str) -> ApiResult<MailBody> {
            Err(ApiError::Unexpected)
        }
        async fn update(&self, message_id: &str, update: MailUpdate) -> ApiResult<()> {
            self.answer(format!("{message_id} {update:?}"))
        }
        async fn move_to(&self, message_id: &str, folder_id: &str) -> ApiResult<()> {
            self.answer(format!("{message_id} move {folder_id}"))
        }
    }

    fn inbox_with(store: &MailStore, ids: &[&str]) {
        let changes: Vec<MailChange> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let mut message = message(id, "inbox", id, at(1, 8 + index as u32));
                message.is_read = false;
                MailChange::Upsert(message)
            })
            .collect();
        store.apply_changes("inbox", &changes, None).unwrap();
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn a_change_shows_at_once_and_toggling_back_sends_nothing() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1"]);
        let undo = store
            .triage(&["m1".into()], &Triage::Read(true), Utc::now())
            .unwrap();
        assert_eq!(undo, [("m1".to_owned(), Triage::Read(false))]);
        assert!(store.message("m1").unwrap().unwrap().is_read);
        assert_eq!(store.pending_count().unwrap(), 1);
        store
            .triage(&["m1".into()], &Triage::Read(false), Utc::now())
            .unwrap();
        assert_eq!(store.pending_count().unwrap(), 0, "back to Outlook's state");
        assert!(
            store
                .triage(&["m1".into()], &Triage::Read(false), Utc::now())
                .unwrap()
                .is_empty(),
            "already unread"
        );
    }

    /// Outlook's state read while a change of ours was made or answered may predate it: it is
    /// dropped, and Outlook's count does not replace ours while it lacks a queued change.
    #[test]
    fn outlook_state_older_than_a_change_of_ours_is_not_taken() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1", "m2"]);
        let unread = store.unread("inbox").unwrap();
        let state = |id: &str| graph::MessageState {
            id: id.into(),
            is_read: false,
            flagged: false,
        };
        let epoch = store.triage_epoch();
        let marked = store
            .triage(&["m1".into()], &Triage::Read(true), Utc::now())
            .unwrap();
        let sent = store.pending_actions().unwrap();
        store.complete_action(&sent[0], Utc::now()).unwrap();
        assert_eq!(store.apply_states(&[state("m1")], epoch).unwrap(), 0);
        assert!(
            store.message("m1").unwrap().unwrap().is_read,
            "our read stays"
        );
        assert_eq!(marked.len(), 1);

        let epoch = store.triage_epoch();
        store
            .triage(&["m2".into()], &Triage::Read(true), Utc::now())
            .unwrap();
        let epoch_after = store.triage_epoch();
        store.set_folder_unread("inbox", 9, epoch_after).unwrap();
        assert_eq!(
            store.unread("inbox").unwrap(),
            unread - 2,
            "m2 still queued"
        );
        store.set_folder_unread("inbox", 9, epoch).unwrap();
        assert_eq!(store.unread("inbox").unwrap(), unread - 2, "stale epoch");
    }

    #[test]
    fn moves_keep_counts_and_conversations_in_step() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1", "m2"]);
        let inbox_unread = store.unread("inbox").unwrap();
        store
            .triage(&["m1".into()], &Triage::Move("archive".into()), Utc::now())
            .unwrap();
        assert_eq!(store.unread("inbox").unwrap(), inbox_unread - 1);
        assert_eq!(store.unread("archive").unwrap(), 1);
        let inbox = store.list("inbox", None, 10, false, true).unwrap();
        assert!(inbox.iter().all(|row| row.key != "m1"));
        assert!(store.contains("m1").unwrap());
    }

    #[test]
    fn replay_sends_in_order_once_and_stops_offline() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1", "m2"]);
        let now = Utc::now();
        store
            .triage(&["m1".into()], &Triage::Read(true), now)
            .unwrap();
        store
            .triage(&["m2".into()], &Triage::Flag(true), now)
            .unwrap();
        store
            .triage(&["m1".into()], &Triage::Flag(true), now)
            .unwrap();
        let api = Writes::answering(vec![Ok(()), Err(ApiError::Offline { maybe_sent: false })]);
        let replay = block_on(replay_actions(&api, &store)).unwrap();
        assert_eq!(replay.sent, 1);
        assert_eq!(
            replay.stopped,
            Some(ApiError::Offline { maybe_sent: false })
        );
        assert_eq!(store.pending_count().unwrap(), 2, "the rest waits");
        let api = Writes::default();
        let replay = block_on(replay_actions(&api, &store)).unwrap();
        assert_eq!(replay.sent, 2);
        assert_eq!(api.sent(), ["m2 Flagged(true)", "m1 Flagged(true)"]);
        assert_eq!(store.pending_count().unwrap(), 0);
        assert!(
            block_on(replay_actions(&api, &store)).unwrap().sent == 0,
            "nothing is sent twice"
        );
    }

    #[test]
    fn a_refused_change_rolls_back_and_a_gone_message_is_dropped() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1", "m2"]);
        let now = Utc::now();
        store
            .triage(&["m1".into()], &Triage::Flag(true), now)
            .unwrap();
        store
            .triage(&["m2".into()], &Triage::Flag(true), now)
            .unwrap();
        let api = Writes::answering(vec![
            Err(ApiError::Refused { status: 403 }),
            Err(ApiError::Refused { status: 404 }),
        ]);
        let replay = block_on(replay_actions(&api, &store)).unwrap();
        assert_eq!(replay.rejected.len(), 1);
        assert!(
            !store.message("m1").unwrap().unwrap().flagged,
            "rolled back"
        );
        assert_eq!(store.pending_count().unwrap(), 0);
    }

    #[test]
    fn a_sync_page_keeps_a_change_not_yet_sent() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1"]);
        store
            .triage(&["m1".into()], &Triage::Read(true), Utc::now())
            .unwrap();
        // Outlook still reports it unread until the change arrives.
        let mut stale = message("m1", "inbox", "m1", at(1, 8));
        stale.is_read = false;
        store
            .apply_changes("inbox", &[MailChange::Upsert(stale)], None)
            .unwrap();
        assert!(store.message("m1").unwrap().unwrap().is_read);
    }

    #[test]
    fn a_change_undone_while_on_its_way_is_sent_back() {
        let store = store_with_inbox();
        inbox_with(&store, &["m1"]);
        let undo = store
            .triage(&["m1".into()], &Triage::Read(true), Utc::now())
            .unwrap();
        let in_flight = store.pending_actions().unwrap().remove(0);
        store.undo(&undo, Utc::now()).unwrap();
        assert_eq!(store.pending_count().unwrap(), 0);
        store.complete_action(&in_flight, Utc::now()).unwrap();
        let pending = store.pending_actions().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].action,
            Triage::Read(false),
            "Outlook gets the old state back"
        );
    }

    #[test]
    fn incremental_sync_keeps_folder_counts_in_step() {
        let store = store_with_inbox();
        let before = store.unread("inbox").unwrap();
        let mut fresh = message("new", "inbox", "new", at(2, 9));
        fresh.is_read = false;
        store
            .apply_changes("inbox", &[MailChange::Upsert(fresh.clone())], None)
            .unwrap();
        assert_eq!(store.unread("inbox").unwrap(), before + 1);
        fresh.is_read = true;
        store
            .apply_changes("inbox", &[MailChange::Upsert(fresh)], None)
            .unwrap();
        assert_eq!(store.unread("inbox").unwrap(), before);
    }
}
