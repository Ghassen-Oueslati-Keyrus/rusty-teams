-- Fork: mail. The files attached to a message, as Outlook listed them, so the list shows
-- offline. The bytes are fetched when opened or saved.
CREATE TABLE message_files (
    message_id TEXT PRIMARY KEY,
    files TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);
