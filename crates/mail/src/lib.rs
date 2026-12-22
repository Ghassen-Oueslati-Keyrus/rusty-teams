//! Outlook mail without UI: the mail database, delta sync and the triage queue.
//! Fork only: see `docs/fork-mail.md`.
//!
//! Every call here does SQLite or network work: callers run it off the UI thread.

mod actions;
mod api;
pub mod demo;
mod error;
mod mail_store;
mod mail_sync;

pub use actions::{PendingAction, Replay, Triage, Undo, replay_actions};
pub use api::{ApiError, Limited, MailApi};
pub use error::{Error, Result};
pub use mail_store::{
    Cursor, FolderRow, FolderSync, HIGHLIGHT_END, HIGHLIGHT_START, ListRow, MAIL_DATABASE_FILE,
    MailStore, MessageDetail, SearchRow, cached_inbox_unread, from_millis, mail_database_files,
};
pub use mail_sync::{FolderOutcome, SyncConfig, load_older, refresh_folders, sync_folder};
