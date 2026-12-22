//! Fork only (docs/fork-mail.md): whether this org has Mail, and its Inbox unread count for the
//! rail. The Mail state itself lives in `app-mail-state` and only uses the `mail` slot of
//! [`AppState`].

use std::collections::HashMap;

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
