//! Fork only (docs/fork-mail.md): whether this org has Mail, and its Inbox unread count for the
//! rail. The Mail state itself lives in `app-mail-state` and only uses the `mail` slot of
//! [`AppState`].

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

use crate::app_state::AppState;

impl AppState {
    /// The home org of a work account: a guest org has no mailbox for the account, and a
    /// personal account none that this app reaches.
    pub fn mail_available(&self) -> bool {
        self.orgs.active_guest().is_none() && self.mode.capabilities().mail()
    }

    /// The account's mail database: next to the chat cache `--database` names, else in the
    /// account's data folder, where the default chat cache lives too. `database` is only set
    /// by the flag, so a normal run would otherwise keep Mail in memory. None in demo.
    pub fn mail_database(&self) -> Option<std::path::PathBuf> {
        if self.mode.demo {
            return None;
        }
        match self.database.as_deref() {
            Some(cache) => Some(cache.parent().map_or_else(
                || std::path::PathBuf::from(mail::MAIL_DATABASE_FILE),
                |folder| folder.join(mail::MAIL_DATABASE_FILE),
            )),
            None => self
                .account
                .data_local_dir()
                .map(|folder| folder.join(mail::MAIL_DATABASE_FILE)),
        }
    }
}

/// The Inbox unread count of each org's Mail. A global of its own, so a change redraws only
/// what observes it (the rail), never the chats or the shell.
#[derive(Default)]
pub struct MailUnread(HashMap<EntityId, u32>);

impl Global for MailUnread {}

pub fn set_mail_unread(app: EntityId, count: u32, cx: &mut App) {
    if cx
        .try_global::<MailUnread>()
        .is_some_and(|counts| counts.0.get(&app) == Some(&count))
    {
        return;
    }
    cx.default_global::<MailUnread>().0.insert(app, count);
}

pub fn mail_unread(app: EntityId, cx: &App) -> u32 {
    cx.try_global::<MailUnread>()
        .and_then(|counts| counts.0.get(&app).copied())
        .unwrap_or(0)
}

/// A mail hit in the Ctrl+K switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSwitchHit {
    pub conv_key: String,
    pub sender: String,
    pub subject: String,
    /// Matches marked with `\u{1}` and `\u{2}`, as chat snippets are.
    pub snippet: String,
    pub date: String,
    pub folder: String,
}

type SearchHook = Rc<dyn Fn(String, &mut App) -> Option<Task<Vec<MailSwitchHit>>>>;
type OpenHook = Rc<dyn Fn(MailSwitchHit, &mut App)>;

/// How the switcher reaches Mail, set by the shell of each org: the switcher's crate cannot
/// use the Mail crates.
#[derive(Default)]
pub struct MailSwitchHooks(HashMap<EntityId, (SearchHook, OpenHook)>);

impl Global for MailSwitchHooks {}

pub fn set_mail_switch_hooks(
    app: EntityId,
    search: impl Fn(String, &mut App) -> Option<Task<Vec<MailSwitchHit>>> + 'static,
    open: impl Fn(MailSwitchHit, &mut App) + 'static,
    cx: &mut App,
) {
    cx.default_global::<MailSwitchHooks>()
        .0
        .insert(app, (Rc::new(search), Rc::new(open)));
}

/// Mail matching `query`, when this org has Mail.
pub fn search_mail_for_switcher(
    app: EntityId,
    query: String,
    cx: &mut App,
) -> Option<Task<Vec<MailSwitchHit>>> {
    let search = cx.try_global::<MailSwitchHooks>()?.0.get(&app)?.0.clone();
    search(query, cx)
}

pub fn open_mail_from_switcher(app: EntityId, hit: MailSwitchHit, cx: &mut App) {
    if let Some(open) = cx
        .try_global::<MailSwitchHooks>()
        .and_then(|hooks| hooks.0.get(&app))
        .map(|hooks| hooks.1.clone())
    {
        open(hit, cx);
    }
}

/// New mail to notify about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMail {
    pub conv_key: String,
    pub sender: String,
    pub subject: String,
    pub preview: String,
}

/// New mail waiting for the notification center, by org.
#[derive(Default)]
pub struct MailArrivals(Vec<(EntityId, NewMail)>);

impl Global for MailArrivals {}

pub fn announce_new_mail(app: EntityId, mail: Vec<NewMail>, cx: &mut App) {
    cx.default_global::<MailArrivals>()
        .0
        .extend(mail.into_iter().map(|mail| (app, mail)));
}

/// Takes what waits; the notification center calls this when the global changes.
pub fn take_new_mail(cx: &mut App) -> Vec<(EntityId, NewMail)> {
    if cx
        .try_global::<MailArrivals>()
        .is_none_or(|arrivals| arrivals.0.is_empty())
    {
        return Vec::new();
    }
    std::mem::take(&mut cx.global_mut::<MailArrivals>().0)
}

/// Mail toasts carry the conversation under this prefix, so a click opens Mail.
pub const MAIL_TOAST_PREFIX: &str = "fork-mail:";
