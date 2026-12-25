//! Search in Mail: this device first, then Outlook, merged into one list. Each keystroke
//! starts again: the previous search stops, its Outlook request included.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{Days, Local};
use gpui_kit::*;
use graph::{MailMessage, WellKnownFolder};
use mail::{ApiError, HitSource, SearchHit, SearchQuery, merge_hits};

use crate::{AbortOnDrop, MailState, error_kind};

/// The local search waits for a short pause in typing; Outlook for a longer one.
pub const LOCAL_DELAY: Duration = Duration::from_millis(120);
pub const OUTLOOK_DELAY: Duration = Duration::from_millis(450);
/// Local hits asked for; the list shows at most [`HIT_LIMIT`] with Outlook's.
const LOCAL_LIMIT: usize = 200;
const HIT_LIMIT: usize = 250;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchScope {
    /// Every folder.
    #[default]
    All,
    /// The folder open in the list.
    Folder,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchSince {
    #[default]
    Any,
    Week,
    Month,
    Year,
}

impl SearchSince {
    fn days(self) -> Option<u64> {
        match self {
            SearchSince::Any => None,
            SearchSince::Week => Some(7),
            SearchSince::Month => Some(30),
            SearchSince::Year => Some(365),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchFilters {
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
    pub scope: SearchScope,
    pub since: SearchSince,
}

impl SearchFilters {
    fn narrows(&self) -> bool {
        self.unread || self.flagged || self.attachments || self.since != SearchSince::Any
    }
}

/// How far Outlook's part of the search got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlookSearch {
    /// Nothing asked (no search, the demo, or only filters and no word).
    Idle,
    Waiting,
    Done,
    /// Offline or signed out: only this device was searched.
    ThisDeviceOnly,
    /// Outlook answered with an error; the local hits stay.
    Failed,
}

pub(crate) struct SearchSlot {
    text: String,
    filters: SearchFilters,
    hits: Vec<SearchHit>,
    local_done: bool,
    outlook: OutlookSearch,
    found: HashMap<String, MailMessage>,
    generation: u64,
    task: Option<Task<()>>,
    request: Option<AbortOnDrop>,
}

impl Default for SearchSlot {
    fn default() -> Self {
        SearchSlot {
            text: String::new(),
            filters: SearchFilters::default(),
            hits: Vec::new(),
            local_done: false,
            outlook: OutlookSearch::Idle,
            found: HashMap::new(),
            generation: 0,
            task: None,
            request: None,
        }
    }
}

impl MailState {
    pub fn search_text(&self) -> &str {
        &self.search.text
    }

    pub fn search_filters(&self) -> SearchFilters {
        self.search.filters
    }

    /// A search shows in place of the folder's list.
    pub fn search_active(&self) -> bool {
        !self.search.text.trim().is_empty() || self.search.filters.narrows()
    }

    pub fn search_hits(&self) -> &[SearchHit] {
        &self.search.hits
    }

    /// Whether this device has answered, and how far Outlook got.
    pub fn search_progress(&self) -> (bool, OutlookSearch) {
        (self.search.local_done, self.search.outlook)
    }

    pub fn set_search_text(&mut self, text: String, cx: &mut Context<Self>) {
        if self.search.text == text {
            return;
        }
        self.search.text = text;
        self.run_search(cx);
    }

    pub fn set_search_filters(&mut self, filters: SearchFilters, cx: &mut Context<Self>) {
        if self.search.filters == filters {
            return;
        }
        self.search.filters = filters;
        self.run_search(cx);
    }

    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search.text.clear();
        self.search.filters = SearchFilters::default();
        self.run_search(cx);
    }

    /// The query: typed text, the filters on top, `in:` resolved to a folder.
    pub fn search_query(&self) -> SearchQuery {
        let filters = self.search.filters;
        let mut query = SearchQuery::parse(&self.search.text);
        query.unread |= filters.unread;
        query.flagged |= filters.flagged;
        query.attachments |= filters.attachments;
        if query.after.is_none()
            && let Some(days) = filters.since.days()
        {
            query.after = Local::now().date_naive().checked_sub_days(Days::new(days));
        }
        if let Some(name) = query.folder_name.clone() {
            // A folder that does not exist matches nothing, rather than everything.
            query.folder = Some(
                self.folder_named(&name)
                    .map_or_else(|| format!("\u{0}{name}"), str::to_owned),
            );
        } else if filters.scope == SearchScope::Folder {
            query.folder = self.folder.clone();
        }
        query
    }

    /// `in:` names a folder by its name, a well-known short name (`sent`, `deleted`) or the
    /// start of its name.
    fn folder_named(&self, name: &str) -> Option<&str> {
        let lower = name.to_lowercase();
        let short = match lower.as_str() {
            "inbox" => Some(WellKnownFolder::Inbox),
            "sent" => Some(WellKnownFolder::Sent),
            "drafts" => Some(WellKnownFolder::Drafts),
            "archive" => Some(WellKnownFolder::Archive),
            "deleted" | "trash" => Some(WellKnownFolder::Deleted),
            "junk" | "spam" => Some(WellKnownFolder::Junk),
            _ => None,
        };
        self.folders
            .iter()
            .find(|folder| folder.name.to_lowercase() == lower)
            .or_else(|| {
                short.and_then(|well_known| {
                    self.folders
                        .iter()
                        .find(|folder| folder.well_known == Some(well_known))
                })
            })
            .or_else(|| {
                self.folders
                    .iter()
                    .find(|folder| folder.name.to_lowercase().starts_with(&lower))
            })
            .map(|folder| folder.id.as_str())
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        self.search.generation += 1;
        self.search.task = None;
        self.search.request = None;
        self.search.local_done = false;
        self.search.outlook = OutlookSearch::Idle;
        let query = self.search_query();
        if !self.search_active() || query.is_empty() {
            self.search.hits.clear();
            self.search.found.clear();
            cx.notify();
            return;
        }
        let Some(store) = self.store.clone() else {
            cx.notify();
            return;
        };
        let generation = self.search.generation;
        let kql = query.kql();
        let api = self.api.clone().filter(|_| kql.is_some());
        let online = self.online;
        cx.notify();
        self.search.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOCAL_DELAY).await;
            let local = cx
                .background_spawn({
                    let query = query.clone();
                    async move { store.search_mail(&query, LOCAL_LIMIT) }
                })
                .await;
            let local = match local {
                Ok(rows) => rows,
                Err(error) => {
                    log::warn!("mail: local search failed: {}", error_kind(&error));
                    Vec::new()
                }
            };
            let asks_outlook = this
                .update(cx, |this, cx| {
                    if this.search.generation != generation {
                        return false;
                    }
                    this.search.hits = merge_hits(local.clone(), Vec::new(), &query, HIT_LIMIT);
                    this.search.found.clear();
                    this.search.local_done = true;
                    this.search.outlook = match (&api, online) {
                        (None, _) => OutlookSearch::Idle,
                        (Some(_), false) => OutlookSearch::ThisDeviceOnly,
                        (Some(_), true) => OutlookSearch::Waiting,
                    };
                    cx.notify();
                    this.search.outlook == OutlookSearch::Waiting
                })
                .unwrap_or(false);
            let (true, Some(api), Some(kql)) = (asks_outlook, api, kql) else {
                return;
            };
            cx.background_executor()
                .timer(OUTLOOK_DELAY.saturating_sub(LOCAL_DELAY))
                .await;
            let folder = query.folder.clone();
            let (receiver, abort) = app_base::runtime::spawn_abortable(async move {
                mail::MailApi::search(&*api, folder.as_deref(), &kql).await
            });
            let still_wanted = this
                .update(cx, |this, _| {
                    let wanted = this.search.generation == generation;
                    if wanted {
                        this.search.request = Some(AbortOnDrop(abort.clone()));
                    }
                    wanted
                })
                .unwrap_or(false);
            if !still_wanted {
                abort.abort();
                return;
            }
            let answer = receiver.await;
            this.update(cx, |this, cx| {
                if this.search.generation != generation {
                    return;
                }
                this.search.request = None;
                match answer {
                    Ok(Ok(found)) => {
                        this.search.found = found
                            .iter()
                            .map(|message| (message.id.clone(), message.clone()))
                            .collect();
                        this.search.hits = merge_hits(local, found, &query, HIT_LIMIT);
                        this.search.outlook = OutlookSearch::Done;
                    }
                    Ok(Err(ApiError::Offline { .. })) | Ok(Err(ApiError::SignIn)) => {
                        this.search.outlook = OutlookSearch::ThisDeviceOnly;
                    }
                    Ok(Err(error)) => {
                        log::warn!("mail: Outlook search failed: {error}");
                        this.search.outlook = OutlookSearch::Failed;
                    }
                    Err(_) => this.search.outlook = OutlookSearch::Failed,
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Opens the conversation of a hit. One only Outlook found is kept on this device first.
    pub fn open_hit(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.search.hits.get(index).cloned() else {
            return;
        };
        let key = hit.row.conv_key.clone();
        let found = (hit.source == HitSource::Outlook)
            .then(|| self.search.found.get(&hit.row.message_id).cloned())
            .flatten();
        match (found, self.store.clone()) {
            (Some(message), Some(store)) => {
                let keeping = cx.background_spawn(async move { store.keep_found(&message) });
                cx.spawn(async move |this, cx| {
                    if let Err(error) = keeping.await {
                        log::warn!(
                            "mail: keeping a found message failed: {}",
                            error_kind(&error)
                        );
                    }
                    this.update(cx, |this, cx| this.open_at(key, hit.row.message_id, cx))
                        .ok();
                })
                .detach();
            }
            _ => self.open_at(key, hit.row.message_id, cx),
        }
    }

    /// Opens a conversation with `message_id` expanded too, as Outlook opens a search hit.
    fn open_at(&mut self, key: String, message_id: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(key.as_str()) && !self.thread.is_empty() {
            if self.expanded.insert(message_id.clone()) {
                self.load_body(message_id, cx);
                cx.notify();
            }
            return;
        }
        self.select(key, cx);
        self.hit_message = Some(message_id);
    }
}

/// Hits for the Ctrl+K switcher: the open Mail's database, or the one a run left. At most
/// [`SWITCHER_LIMIT`], from this device only, so the switcher stays instant.
pub fn switcher_search(
    mail: Option<Entity<MailState>>,
    database: Option<std::path::PathBuf>,
    query: String,
    cx: &mut App,
) -> Option<Task<Vec<state::mail_slot::MailSwitchHit>>> {
    let query = SearchQuery::parse(&query);
    if !query.has_terms() {
        return None;
    }
    let (store, folders) = match mail.as_ref().map(|mail| mail.read(cx)) {
        Some(mail) if mail.store.is_some() => (
            mail.store.clone(),
            Some(
                mail.folders
                    .iter()
                    .map(|folder| (folder.id.clone(), folder.name.clone()))
                    .collect::<HashMap<_, _>>(),
            ),
        ),
        _ => (None, None),
    };
    if store.is_none() && database.is_none() {
        return None;
    }
    let today = Local::now().date_naive();
    Some(cx.background_spawn(async move {
        let store = match store {
            Some(store) => store,
            None => match database.as_deref().map(mail::MailStore::open_read_only) {
                Some(Ok(Some(store))) => std::sync::Arc::new(store),
                _ => return Vec::new(),
            },
        };
        let folders = match folders {
            Some(folders) => folders,
            None => store
                .folders()
                .unwrap_or_default()
                .into_iter()
                .map(|folder| (folder.id, folder.name))
                .collect(),
        };
        store
            .search_mail(&query, SWITCHER_LIMIT)
            .unwrap_or_default()
            .into_iter()
            .map(|row| state::mail_slot::MailSwitchHit {
                folder: folders.get(&row.folder_id).cloned().unwrap_or_default(),
                date: app_base::format::list_time_label(
                    mail::from_millis(row.received),
                    today,
                    app_base::format::Zone::Local,
                ),
                conv_key: row.conv_key,
                sender: row.sender,
                subject: row.subject,
                snippet: row.snippet,
            })
            .collect()
    }))
}

/// Mail hits the switcher shows.
pub const SWITCHER_LIMIT: usize = 5;
