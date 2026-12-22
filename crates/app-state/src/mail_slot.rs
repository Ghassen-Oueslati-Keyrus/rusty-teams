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
