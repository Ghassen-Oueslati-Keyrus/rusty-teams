//! Fork only (docs/fork-mail.md): whether this org has Mail. The state itself lives in
//! `app-mail-state` and only uses the `mail` slot of [`AppState`].

use crate::app_state::AppState;

impl AppState {
    /// The home org of a work account: a guest org has no mailbox for the account, and a
    /// personal account none that this app reaches.
    pub fn mail_available(&self) -> bool {
        self.orgs.active_guest().is_none() && self.mode.capabilities().mail()
    }
}
