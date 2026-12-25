//! Mail's own settings, kept in the mail database: conversation grouping, new-mail
//! notifications and whether the MCP mail tools may read mail (the signature and undo send are
//! in `compose.rs`). Also the announcement of new mail to the app's notifications.

use gpui_kit::*;
use graph::WellKnownFolder;
use state::mail_slot::{NewMail, announce_new_mail};

use crate::{MailState, error_kind};

const GROUPED_KEY: &str = "grouped";
const NOTIFY_KEY: &str = "notify_new_mail";
const AGENTS_KEY: &str = "agents_read_mail";
/// At most this many notifications for one sync; the rest are in the Inbox count.
const ANNOUNCED_AT_ONCE: usize = 3;

impl MailState {
    pub fn grouped(&self) -> bool {
        self.grouped
    }

    pub fn notifies_new_mail(&self) -> bool {
        self.notify_new_mail
    }

    /// Whether the MCP mail tools may read this mailbox. Off until the user turns it on.
    pub fn agents_read_mail(&self) -> bool {
        self.agents_read_mail
    }

    pub fn set_agents_read_mail(&mut self, allowed: bool, cx: &mut Context<Self>) {
        if self.agents_read_mail == allowed {
            return;
        }
        self.agents_read_mail = allowed;
        state::mail_share::set_mcp_allowed(allowed);
        self.save_setting(AGENTS_KEY, allowed, cx);
        cx.notify();
    }

    pub fn set_grouped(&mut self, grouped: bool, cx: &mut Context<Self>) {
        if self.grouped == grouped {
            return;
        }
        self.grouped = grouped;
        self.save_setting(GROUPED_KEY, grouped, cx);
        // Row keys change meaning: start the list again.
        self.clear_selection(cx);
        self.rows.clear();
        self.list_generation += 1;
        self.reload_list(cx);
        cx.notify();
    }

    pub fn set_notify_new_mail(&mut self, notify: bool, cx: &mut Context<Self>) {
        if self.notify_new_mail == notify {
            return;
        }
        self.notify_new_mail = notify;
        self.save_setting(NOTIFY_KEY, notify, cx);
        cx.notify();
    }

    fn save_setting(&self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        if self.mode.read_only {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        cx.background_spawn(async move {
            if let Err(error) = store.set_setting(key, if on { "1" } else { "0" }) {
                log::warn!("mail: saving a setting failed: {}", error_kind(&error));
            }
        })
        .detach();
    }

    /// Reads the settings when the database opens.
    pub(crate) fn load_settings(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let reading = cx.background_spawn(async move {
            let flag = |key| -> Option<bool> {
                store.setting(key).ok().flatten().map(|value| value == "1")
            };
            (flag(GROUPED_KEY), flag(NOTIFY_KEY), flag(AGENTS_KEY))
        });
        cx.spawn(async move |this, cx| {
            let (grouped, notify, agents) = reading.await;
            this.update(cx, |this, cx| {
                this.notify_new_mail = notify.unwrap_or(true);
                this.agents_read_mail = agents.unwrap_or(false);
                if let Some(store) = this.store.clone() {
                    state::mail_share::share(store, this.agents_read_mail);
                }
                if let Some(grouped) = grouped
                    && grouped != this.grouped
                {
                    this.grouped = grouped;
                    this.rows.clear();
                    this.list_generation += 1;
                    this.reload_list(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// New unread Inbox mail from a sync: to the app's notifications, unless they are off
    /// here or the conversation is open on screen. Mail present at the first sync never comes
    /// here (see `FolderOutcome::new_unread`).
    pub(crate) fn announce_new_mail(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if !self.notify_new_mail || ids.is_empty() {
            return;
        }
        let (Some(store), Some(app)) = (self.store.clone(), self.app()) else {
            return;
        };
        let app_id = app.entity_id();
        let reading = cx.background_spawn(async move {
            let mut found: Vec<_> = ids
                .iter()
                .filter_map(|id| store.message(id).ok().flatten())
                .filter(|message| !message.is_read && !message.is_draft)
                .collect();
            found.sort_by(|a, b| b.received.cmp(&a.received));
            found.truncate(ANNOUNCED_AT_ONCE);
            found
        });
        cx.spawn(async move |this, cx| {
            let found = reading.await;
            this.update(cx, |this, cx| {
                let inbox = this.well_known_id(WellKnownFolder::Inbox);
                let open_here =
                    |conv_key: &str| this.visible && this.selected.as_deref() == Some(conv_key);
                let news: Vec<NewMail> = found
                    .into_iter()
                    .filter(|message| inbox.as_deref() == Some(message.folder_id.as_str()))
                    .filter(|message| !open_here(&message.conv_key))
                    .map(|message| NewMail {
                        conv_key: message.conv_key,
                        sender: if message.from.name.is_empty() {
                            message.from.address
                        } else {
                            message.from.name
                        },
                        subject: message.subject,
                        preview: message.preview,
                    })
                    .collect();
                if !news.is_empty() {
                    log::info!("mail: {} new messages to announce", news.len());
                    announce_new_mail(app_id, news, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}
