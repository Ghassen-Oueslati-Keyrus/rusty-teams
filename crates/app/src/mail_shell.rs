//! Fork only (docs/fork-mail.md): the Mail page in the shell. Its view and its state are made
//! the first time the Mail tab shows, so a run that never opens Mail pays nothing for it.

use app_mail::views::MailView;
use gpui_kit::*;

use crate::app_state::AppState;
use crate::views::shell::AppShell;

#[derive(Default)]
pub(crate) struct MailSlot {
    view: Option<Entity<MailView>>,
    shown: bool,
    badge_read: bool,
    /// A conversation to open once the page and its database are there (from Ctrl+K).
    pending_open: Option<String>,
}

impl MailSlot {
    /// Shows or hides the page; the first show makes it.
    pub(crate) fn sync_shown(&mut self, shown: bool, state: &Entity<AppState>, cx: &mut App) {
        if !self.badge_read {
            self.badge_read = true;
            read_cached_badge(state, cx);
        }
        if shown && self.view.is_none() {
            let state = state.clone();
            self.view = Some(cx.new(|cx| MailView::new(state, cx)));
        }
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        if let Some(view) = self.view.clone() {
            let opening = self.pending_open.take();
            // Deferred: the shell is in its render, and the page notifies as it opens.
            cx.defer(move |cx| {
                view.update(cx, |view, cx| view.set_shown(shown, cx));
                if let Some(key) = opening
                    && let Some(mail) = view.read(cx).mail().cloned()
                {
                    mail.update(cx, |mail, cx| mail.open_conversation(key, cx));
                }
            });
        }
    }

    /// Opens a conversation, now or once Mail is made.
    pub(crate) fn open_conversation(&mut self, conv_key: String, cx: &mut App) {
        match self
            .view
            .as_ref()
            .and_then(|view| view.read(cx).mail().cloned())
        {
            Some(mail) if self.shown => {
                mail.update(cx, |mail, cx| mail.open_conversation(conv_key, cx))
            }
            _ => self.pending_open = Some(conv_key),
        }
    }

    pub(crate) fn mail_state(&self, cx: &App) -> Option<Entity<app_mail::MailState>> {
        self.view
            .as_ref()
            .and_then(|view| view.read(cx).mail().cloned())
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown && self.view.is_some()
    }

    /// The page for the main island while Mail shows.
    pub(crate) fn element(&self) -> Option<AnyElement> {
        let view = self.view.clone().filter(|_| self.shown)?;
        Some(
            view.cached(StyleRefinement::default().flex_1().min_w_0().h_full())
                .into_any_element(),
        )
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(view) = &self.view {
            let handle = view.read(cx).focus_handle().clone();
            window.focus(&handle, cx);
        }
    }
}

/// The rail shows the Inbox unread count before Mail opens: read from the mail database the
/// last run left, off the UI thread, without creating or migrating it. Mail never opened on
/// this account: no file, no badge.
fn read_cached_badge(state: &Entity<AppState>, cx: &mut App) {
    let app = state.read(cx);
    if !app.mail_available() {
        return;
    }
    let id = state.entity_id();
    if app.mode.demo {
        let count = mail::demo::inbox_unread(mail::demo::bulk());
        state::mail_slot::set_mail_unread(id, count, cx);
        return;
    }
    let Some(path) = app.database.as_deref().map(app_mail::mail_database_path) else {
        return;
    };
    let reading = cx.background_spawn(async move { mail::cached_inbox_unread(&path) });
    cx.spawn(async move |cx| {
        if let Ok(Some(count)) = reading.await {
            cx.update(|cx| {
                // Mail may have opened meanwhile and set a fresher count.
                if state::mail_slot::mail_unread(id, cx) == 0 {
                    state::mail_slot::set_mail_unread(id, count, cx);
                }
            });
        }
    })
    .detach();
}

/// Lets the Ctrl+K switcher search Mail and open a hit: the Mail state when it exists, else
/// the database the last run left, read-only and off the UI thread.
pub(crate) fn register_switch_hooks(state: &Entity<AppState>, cx: &mut Context<AppShell>) {
    let shell = cx.entity().downgrade();
    let app = state.downgrade();
    let opener = shell.clone();
    state::mail_slot::set_mail_switch_hooks(
        state.entity_id(),
        move |query, cx| {
            let app = app.upgrade()?;
            let (available, database) = {
                let app = app.read(cx);
                (
                    app.mail_available(),
                    app.database
                        .as_deref()
                        .filter(|_| !app.mode.demo)
                        .map(app_mail::mail_database_path),
                )
            };
            if !available {
                return None;
            }
            let mail = shell.upgrade()?.read(cx).mail_slot().mail_state(cx);
            app_mail::switcher_search(mail, database, query, cx)
        },
        move |hit, cx| {
            if let Some(shell) = opener.upgrade() {
                // After the switcher has closed and handed focus back.
                cx.defer(move |cx| {
                    shell.update(cx, |shell, cx| {
                        shell.open_mail_conversation(hit.conv_key, cx)
                    })
                });
            }
        },
        cx,
    );
}
