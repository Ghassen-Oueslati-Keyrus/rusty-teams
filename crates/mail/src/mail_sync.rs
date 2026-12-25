//! Delta sync of one folder, older pages, and the folder list.
//!
//! A folder syncs in rounds. The first round (and one after an expired delta link) starts from
//! scratch over a window of recent mail, newest first, and marks what it sees: when it ends,
//! messages of the window it did not see are dropped. The list stays filled meanwhile. Later
//! rounds follow the stored delta link and only carry changes. A round that stops halfway
//! (offline, throttled) keeps its next link and resumes there.

use chrono::{DateTime, Duration, Utc};

use crate::api::{ApiError, MailApi};
use crate::error::Result;
use crate::mail_store::{Applied, MailStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncConfig {
    /// How far back a round from scratch reaches. Older mail loads when the list scrolls.
    pub window: Duration,
    /// How many of the newest messages each round compares read and flag state of, after
    /// the delta: one request, about a screen and a half of the list.
    pub state_check: usize,
}

impl Default for SyncConfig {
    fn default() -> Self {
        SyncConfig {
            window: Duration::days(30),
            state_check: 100,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderOutcome {
    pub pages: usize,
    pub upserts: usize,
    pub removals: usize,
    /// Messages of the window a round from scratch did not see, now dropped.
    pub swept: usize,
    /// The delta link had expired, so this sync started from scratch.
    pub restarted: bool,
    /// Unread messages that arrived since the last sync. Empty for a round from scratch: mail
    /// that was already there when the folder first synced is not new.
    pub new_unread: Vec<String>,
}

/// The folder list and the ids of the well-known folders.
pub async fn refresh_folders<A: MailApi>(api: &A, store: &MailStore) -> Result<()> {
    let well_known = api.well_known_folders().await?;
    let folders = api.folders().await?;
    store.replace_folders(&well_known, &folders)?;
    Ok(())
}

/// Syncs one folder until its delta link, calling `on_page` after each page is stored so the
/// list can show the newest page before the rest arrives.
pub async fn sync_folder<A: MailApi>(
    api: &A,
    store: &MailStore,
    folder_id: &str,
    config: SyncConfig,
    now: DateTime<Utc>,
    mut on_page: impl FnMut(&Applied),
) -> Result<FolderOutcome> {
    let mut outcome = FolderOutcome::default();
    let mut state = store.folder_sync(folder_id)?;
    let mut since = now - config.window;
    loop {
        let from_scratch = state.next_link.is_none() && state.delta_link.is_none();
        if from_scratch {
            store.begin_round(folder_id, now, since)?;
            state = store.folder_sync(folder_id)?;
        }
        let round = state.round;
        if let Some(round_since) = state.round_since {
            since = crate::mail_store::from_millis(round_since);
        }
        let mut link = state.next_link.clone().or(state.delta_link.clone());
        loop {
            let page = match &link {
                Some(link) => api.delta_at(link).await,
                None => api.delta_start(folder_id, since).await,
            };
            let page = match page {
                Ok(page) => page,
                Err(ApiError::Gone) if !outcome.restarted => {
                    // The list keeps its messages; the new round sweeps what is gone.
                    outcome.restarted = true;
                    state = Default::default();
                    since = now - config.window;
                    break;
                }
                Err(error) => return Err(error.into()),
            };
            let applied = store.apply_changes(folder_id, &page.changes, round)?;
            outcome.pages += 1;
            outcome.upserts += applied.upserts;
            outcome.removals += applied.removals;
            if round.is_none() {
                outcome
                    .new_unread
                    .extend(applied.new_unread.iter().cloned());
            }
            on_page(&applied);
            if let Some(next) = page.next_link {
                store.set_next_link(folder_id, &next)?;
                link = Some(next);
                continue;
            }
            match page.delta_link {
                Some(delta) => {
                    outcome.swept = store.finish_round(folder_id, &delta, now)?;
                    if round.is_none() {
                        // Delta misses read and flag changes made in Outlook.
                        let epoch = store.triage_epoch();
                        match api.states(folder_id, config.state_check).await {
                            Ok(states) => {
                                let changed = store.apply_states(&states, epoch)?;
                                outcome.upserts += changed;
                                // The folder count may hold these already: Outlook's wins.
                                if changed > 0
                                    && let Ok(Some(unread)) = api.folder_unread(folder_id).await
                                {
                                    store.set_folder_unread(folder_id, unread, epoch)?;
                                }
                            }
                            Err(error) => log::info!("mail: states not read: {error}"),
                        }
                    }
                    return Ok(outcome);
                }
                // Neither link: Graph broke the protocol. Start over next time.
                None => {
                    store.begin_round(folder_id, now, since)?;
                    return Err(ApiError::Unexpected.into());
                }
            }
        }
    }
}

/// Loads the page of mail older than what the folder holds. Returns how many messages came;
/// none means the start of the folder is reached.
pub async fn load_older<A: MailApi>(
    api: &A,
    store: &MailStore,
    folder_id: &str,
    now: DateTime<Utc>,
) -> Result<usize> {
    let before = store.oldest_received(folder_id)?.unwrap_or(now);
    let mut messages = api.older(folder_id, before).await?;
    for message in &mut messages {
        if message.folder_id.is_empty() {
            message.folder_id = folder_id.to_owned();
        }
    }
    if messages.is_empty() {
        store.set_history_complete(folder_id)?;
        return Ok(0);
    }
    store.insert_older(&messages)
}

#[cfg(test)]
mod mail_sync_tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use graph::{
        MailBody, MailChange, MailDeltaPage, MailFolder, MailMessage, MailUpdate, WellKnownFolder,
    };

    use super::*;
    use crate::api::ApiResult;
    use crate::mail_store::mail_store_tests::{at, message, store_with_inbox};

    /// Answers delta requests from a script, and records what was asked.
    #[derive(Default)]
    struct Scripted {
        answers: Mutex<VecDeque<ApiResult<MailDeltaPage>>>,
        asked: Mutex<Vec<String>>,
        older: Mutex<VecDeque<Vec<MailMessage>>>,
        states: Mutex<Vec<graph::MessageState>>,
    }

    impl Scripted {
        fn new(answers: Vec<ApiResult<MailDeltaPage>>) -> Self {
            Scripted {
                answers: Mutex::new(answers.into()),
                ..Default::default()
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        fn next(&self, asked: String) -> ApiResult<MailDeltaPage> {
            self.asked.lock().unwrap().push(asked);
            self.answers
                .lock()
                .unwrap()
                .pop_front()
                .expect("an unscripted delta request")
        }
    }

    impl MailApi for Scripted {
        async fn well_known_folders(&self) -> ApiResult<Vec<(WellKnownFolder, String)>> {
            Ok(vec![(WellKnownFolder::Inbox, "inbox".into())])
        }

        async fn folders(&self) -> ApiResult<Vec<MailFolder>> {
            Ok(vec![MailFolder {
                id: "inbox".into(),
                display_name: "Inbox".into(),
                parent_folder_id: None,
                child_folder_count: 0,
                unread_item_count: 3,
                total_item_count: 9,
            }])
        }

        async fn delta_start(
            &self,
            folder_id: &str,
            since: DateTime<Utc>,
        ) -> ApiResult<MailDeltaPage> {
            self.next(format!("start {folder_id} {}", since.format("%d")))
        }

        async fn delta_at(&self, link: &str) -> ApiResult<MailDeltaPage> {
            self.next(link.to_owned())
        }

        async fn older(
            &self,
            _folder_id: &str,
            _before: DateTime<Utc>,
        ) -> ApiResult<Vec<MailMessage>> {
            Ok(self.older.lock().unwrap().pop_front().unwrap_or_default())
        }

        async fn body(&self, _message_id: &str) -> ApiResult<MailBody> {
            Err(ApiError::Unexpected)
        }

        async fn states(
            &self,
            _folder_id: &str,
            _top: usize,
        ) -> ApiResult<Vec<graph::MessageState>> {
            Ok(self.states.lock().unwrap().clone())
        }

        async fn folder_unread(&self, _folder_id: &str) -> ApiResult<Option<u32>> {
            Ok(Some(7))
        }

        async fn update(&self, _message_id: &str, _update: MailUpdate) -> ApiResult<()> {
            Ok(())
        }

        async fn move_to(&self, _message_id: &str, _folder_id: &str) -> ApiResult<()> {
            Ok(())
        }
    }

    fn page(
        changes: Vec<MailChange>,
        next: Option<&str>,
        delta: Option<&str>,
    ) -> ApiResult<MailDeltaPage> {
        Ok(MailDeltaPage {
            changes,
            next_link: next.map(str::to_owned),
            delta_link: delta.map(str::to_owned),
        })
    }

    fn upsert(id: &str, day: u32) -> MailChange {
        MailChange::Upsert(message(id, "inbox", &format!("c-{id}"), at(day, 9)))
    }

    fn now() -> DateTime<Utc> {
        at(22, 12)
    }

    fn keys(store: &MailStore) -> Vec<String> {
        store
            .list("inbox", None, 100, false, false)
            .unwrap()
            .into_iter()
            .map(|row| row.key)
            .collect()
    }

    async fn sync(api: &Scripted, store: &MailStore) -> Result<FolderOutcome> {
        sync_folder(api, store, "inbox", SyncConfig::default(), now(), |_| {}).await
    }

    #[tokio::test]
    async fn a_first_sync_shows_the_newest_page_then_pages_to_the_delta_link() {
        let api = Scripted::new(vec![
            page(
                vec![upsert("m3", 21), upsert("m2", 20)],
                Some("next-1"),
                None,
            ),
            page(vec![upsert("m1", 19)], None, Some("delta-1")),
        ]);
        let store = store_with_inbox();
        let mut after_pages = Vec::new();
        let outcome = sync_folder(&api, &store, "inbox", SyncConfig::default(), now(), |_| {
            after_pages.push(keys(&store));
        })
        .await
        .unwrap();
        assert_eq!(
            after_pages[0],
            ["m3", "m2"],
            "the newest page shows before the rest"
        );
        assert_eq!(keys(&store), ["m3", "m2", "m1"]);
        assert_eq!(api.asked(), ["start inbox 22", "next-1"].map(String::from));
        assert!(
            outcome.new_unread.is_empty(),
            "mail already there is not new"
        );
        assert_eq!(
            store.folder_sync("inbox").unwrap().delta_link.as_deref(),
            Some("delta-1")
        );
    }

    /// Outlook's delta link does not report a read state changed in Outlook (measured on a
    /// real mailbox): a later round compares the newest messages' state instead. A change of
    /// ours still on its way keeps its value.
    #[tokio::test]
    async fn a_later_round_takes_read_and_flag_changed_in_outlook() {
        let api = Scripted::new(vec![
            page(
                vec![upsert("m1", 19), upsert("m2", 20), upsert("m3", 21)],
                None,
                Some("delta-1"),
            ),
            page(Vec::new(), None, Some("delta-2")),
        ]);
        let store = store_with_inbox();
        sync(&api, &store).await.unwrap();
        // Ours, not yet in Outlook: m3 flagged here.
        store
            .triage(&["m3".to_owned()], &crate::Triage::Flag(true), now())
            .unwrap();
        let state = |id: &str, is_read, flagged| graph::MessageState {
            id: id.into(),
            is_read,
            flagged,
        };
        *api.states.lock().unwrap() = vec![
            state("m1", true, false),
            state("m2", false, true),
            state("m3", false, false),
        ];
        let outcome = sync(&api, &store).await.unwrap();
        assert_eq!(outcome.upserts, 2, "m1 read, m2 flagged");
        let rows = store.list("inbox", None, 10, false, false).unwrap();
        let row = |key: &str| rows.iter().find(|row| row.key == key).unwrap();
        assert_eq!(row("m1").unread, 0);
        assert!(row("m2").flagged);
        assert!(row("m3").flagged, "our flag waits for Outlook and stays");
        let inbox = store.folders().unwrap();
        let inbox = inbox.iter().find(|folder| folder.id == "inbox").unwrap();
        assert_eq!(inbox.unread, 7, "Outlook's count, not ours adjusted twice");
    }

    #[tokio::test]
    async fn a_later_round_follows_the_delta_link_and_reports_new_mail_and_deletes() {
        let api = Scripted::new(vec![
            page(
                vec![upsert("m1", 19), upsert("m2", 20)],
                None,
                Some("delta-1"),
            ),
            page(
                vec![upsert("m3", 21), MailChange::Removed("m1".into())],
                None,
                Some("delta-2"),
            ),
        ]);
        let store = store_with_inbox();
        sync(&api, &store).await.unwrap();
        let outcome = sync(&api, &store).await.unwrap();
        assert_eq!(api.asked()[1], "delta-1");
        assert_eq!(outcome.new_unread, ["m3"]);
        assert_eq!(outcome.removals, 1);
        assert_eq!(keys(&store), ["m3", "m2"]);
    }

    #[tokio::test]
    async fn an_expired_delta_link_restarts_without_emptying_the_list() {
        let api = Scripted::new(vec![
            page(
                vec![upsert("m1", 19), upsert("m2", 20)],
                None,
                Some("delta-1"),
            ),
            Err(ApiError::Gone),
            page(vec![upsert("m2", 20)], Some("next-2"), None),
            page(vec![upsert("m3", 21)], None, Some("delta-2")),
        ]);
        let store = store_with_inbox();
        sync(&api, &store).await.unwrap();
        let mut during = Vec::new();
        let outcome = sync_folder(&api, &store, "inbox", SyncConfig::default(), now(), |_| {
            during.push(keys(&store));
        })
        .await
        .unwrap();
        assert!(outcome.restarted);
        assert_eq!(
            during[0],
            ["m2", "m1"],
            "the list stays filled while the new round runs"
        );
        assert_eq!(
            outcome.swept, 1,
            "m1 was deleted while the link was expired"
        );
        assert_eq!(keys(&store), ["m3", "m2"]);
        assert!(outcome.new_unread.is_empty());
        assert_eq!(
            store.folder_sync("inbox").unwrap().delta_link.as_deref(),
            Some("delta-2")
        );
    }

    #[tokio::test]
    async fn a_second_expiry_in_one_sync_is_an_error() {
        let api = Scripted::new(vec![Err(ApiError::Gone), Err(ApiError::Gone)]);
        let store = store_with_inbox();
        store.finish_round("inbox", "delta-old", now()).unwrap();
        let error = sync(&api, &store).await.unwrap_err();
        assert!(matches!(error, crate::Error::Api(ApiError::Gone)));
    }

    #[tokio::test]
    async fn throttled_or_offline_halfway_resumes_at_the_same_page() {
        for failure in [
            ApiError::Throttled { retry_after: None },
            ApiError::Offline { maybe_sent: false },
        ] {
            let api = Scripted::new(vec![
                page(vec![upsert("m3", 21)], Some("next-1"), None),
                Err(failure.clone()),
                page(vec![upsert("m2", 20)], None, Some("delta-1")),
            ]);
            let store = store_with_inbox();
            let error = sync(&api, &store).await.unwrap_err();
            assert!(error.transient(), "{failure:?}");
            assert_eq!(keys(&store), ["m3"], "what arrived stays");
            assert_eq!(
                store.folder_sync("inbox").unwrap().next_link.as_deref(),
                Some("next-1")
            );
            let outcome = sync(&api, &store).await.unwrap();
            assert_eq!(
                api.asked(),
                ["start inbox 22", "next-1", "next-1"].map(String::from)
            );
            assert_eq!(
                outcome.swept, 0,
                "the resumed round keeps what the first half saw"
            );
            assert_eq!(keys(&store), ["m3", "m2"]);
        }
    }

    #[tokio::test]
    async fn a_refused_request_is_not_transient() {
        let api = Scripted::new(vec![Err(ApiError::Refused { status: 400 })]);
        let store = store_with_inbox();
        assert!(!sync(&api, &store).await.unwrap_err().transient());
    }

    #[tokio::test]
    async fn older_pages_extend_the_list_until_the_start() {
        let api = Scripted::new(vec![page(vec![upsert("m3", 21)], None, Some("delta-1"))]);
        api.older
            .lock()
            .unwrap()
            .push_back(vec![message("old1", "", "c-old", at(1, 9))]);
        let store = store_with_inbox();
        sync(&api, &store).await.unwrap();
        assert_eq!(load_older(&api, &store, "inbox", now()).await.unwrap(), 1);
        assert_eq!(keys(&store), ["m3", "old1"]);
        assert!(!store.history_complete("inbox").unwrap());
        assert_eq!(load_older(&api, &store, "inbox", now()).await.unwrap(), 0);
        assert!(store.history_complete("inbox").unwrap());
    }

    #[tokio::test]
    async fn older_mail_survives_a_restarted_round() {
        let api = Scripted::new(vec![
            page(vec![upsert("m3", 21)], None, Some("delta-1")),
            Err(ApiError::Gone),
            page(vec![upsert("m3", 21)], None, Some("delta-2")),
        ]);
        api.older.lock().unwrap().push_back(vec![message(
            "old1",
            "inbox",
            "c-old",
            at(1, 9) - Duration::days(40),
        )]);
        let store = store_with_inbox();
        sync(&api, &store).await.unwrap();
        load_older(&api, &store, "inbox", now()).await.unwrap();
        sync(&api, &store).await.unwrap();
        assert_eq!(keys(&store), ["m3", "old1"]);
    }

    #[tokio::test]
    async fn the_folder_list_comes_from_graph() {
        let api = Scripted::new(Vec::new());
        let store = crate::MailStore::open_in_memory().unwrap();
        refresh_folders(&api, &store).await.unwrap();
        assert_eq!(
            store.folder_id(WellKnownFolder::Inbox).unwrap().as_deref(),
            Some("inbox")
        );
        assert_eq!(store.unread("inbox").unwrap(), 3);
    }

    #[tokio::test]
    async fn at_most_three_requests_run_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Counting {
            running: AtomicUsize,
            most: AtomicUsize,
        }
        impl MailApi for Counting {
            async fn well_known_folders(&self) -> ApiResult<Vec<(WellKnownFolder, String)>> {
                Ok(Vec::new())
            }
            async fn folders(&self) -> ApiResult<Vec<MailFolder>> {
                Ok(Vec::new())
            }
            async fn delta_start(&self, _: &str, _: DateTime<Utc>) -> ApiResult<MailDeltaPage> {
                Ok(MailDeltaPage::default())
            }
            async fn delta_at(&self, _: &str) -> ApiResult<MailDeltaPage> {
                Ok(MailDeltaPage::default())
            }
            async fn older(&self, _: &str, _: DateTime<Utc>) -> ApiResult<Vec<MailMessage>> {
                Ok(Vec::new())
            }
            async fn body(&self, _: &str) -> ApiResult<MailBody> {
                let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
                self.most.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                self.running.fetch_sub(1, Ordering::SeqCst);
                Ok(MailBody {
                    html: false,
                    content: String::new(),
                })
            }
            async fn update(&self, _: &str, _: MailUpdate) -> ApiResult<()> {
                Ok(())
            }
            async fn move_to(&self, _: &str, _: &str) -> ApiResult<()> {
                Ok(())
            }
        }
        let api = crate::Limited::new(Counting {
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
        });
        let calls: Vec<_> = (0..8)
            .map(|_| {
                let api = api.clone();
                tokio::spawn(async move { api.body("m").await })
            })
            .collect();
        for call in calls {
            call.await.unwrap().unwrap();
        }
        assert_eq!(
            api.inner().most.load(Ordering::SeqCst),
            crate::api::MAX_MAIL_REQUESTS
        );
    }
}
