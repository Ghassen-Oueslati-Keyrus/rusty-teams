-- Mail database, version 1. Its own file and migration list, apart from the Teams cache
-- (docs/fork-mail.md), so upstream migrations can never collide with these.

CREATE TABLE folders (
    id TEXT PRIMARY KEY,
    parent_id TEXT,
    name TEXT NOT NULL,
    -- Graph well-known name (inbox, sentitems, ...) or NULL for the user's own folders.
    well_known TEXT,
    unread INTEGER NOT NULL DEFAULT 0,
    total INTEGER NOT NULL DEFAULT 0,
    child_count INTEGER NOT NULL DEFAULT 0,
    -- Delta state: the next page of a round in progress, or the link of the next round.
    next_link TEXT,
    delta_link TEXT,
    -- A round that started from scratch marks what it saw; the rest of its window is swept.
    round INTEGER,
    round_since INTEGER,
    synced_at INTEGER,
    -- Older pages reached the start of the folder.
    history_complete INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE messages (
    rowid INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    folder_id TEXT NOT NULL,
    -- conversationId, or the message id when Graph gives none.
    conv_key TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT '',
    preview TEXT NOT NULL DEFAULT '',
    sender_name TEXT NOT NULL DEFAULT '',
    sender_address TEXT NOT NULL DEFAULT '',
    -- Display names and addresses, one per line: "name\taddress".
    to_list TEXT NOT NULL DEFAULT '',
    cc_list TEXT NOT NULL DEFAULT '',
    received INTEGER NOT NULL,
    is_read INTEGER NOT NULL DEFAULT 1,
    flagged INTEGER NOT NULL DEFAULT 0,
    has_attachments INTEGER NOT NULL DEFAULT 0,
    -- 0 low, 1 normal, 2 high
    importance INTEGER NOT NULL DEFAULT 1,
    is_draft INTEGER NOT NULL DEFAULT 0,
    web_link TEXT,
    seen_round INTEGER
);

CREATE INDEX messages_by_folder ON messages (folder_id, received DESC, id DESC);
CREATE INDEX messages_by_conversation ON messages (conv_key, received DESC);

-- One row per conversation and folder, kept up to date as messages change, so the list never
-- groups while it renders.
CREATE TABLE conversations (
    folder_id TEXT NOT NULL,
    conv_key TEXT NOT NULL,
    latest_id TEXT NOT NULL,
    latest_received INTEGER NOT NULL,
    message_count INTEGER NOT NULL,
    unread_count INTEGER NOT NULL,
    flagged INTEGER NOT NULL,
    has_attachments INTEGER NOT NULL,
    high_importance INTEGER NOT NULL,
    subject TEXT NOT NULL,
    senders TEXT NOT NULL,
    preview TEXT NOT NULL,
    PRIMARY KEY (folder_id, conv_key)
);

CREATE INDEX conversations_by_folder ON conversations (folder_id, latest_received DESC, conv_key DESC);

CREATE TABLE bodies (
    message_id TEXT PRIMARY KEY,
    html INTEGER NOT NULL,
    content TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);

-- Triage done locally and not yet confirmed by Graph, replayed in order. One row per message
-- and kind: a later change of the same kind replaces the earlier one.
CREATE TABLE pending_actions (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    message_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    -- What the message held before, to roll back a refused change.
    previous TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (message_id, kind)
);

-- rowid = messages.rowid
CREATE VIRTUAL TABLE message_search USING fts5(
    subject, sender, recipients, preview, body,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '2 3'
);
