-- Mail database, version 2: drafts written here, kept until Outlook has them and they are sent
-- or discarded. A draft outlives a crash or a restart.

CREATE TABLE drafts (
    local_id TEXT PRIMARY KEY,
    -- new, reply, reply_all, forward
    kind TEXT NOT NULL,
    -- The message answered or forwarded, and its conversation.
    source_id TEXT,
    conv_key TEXT,
    -- Outlook's draft, once made.
    server_id TEXT,
    subject TEXT NOT NULL DEFAULT '',
    -- "name\taddress" per line, as in messages.
    to_list TEXT NOT NULL DEFAULT '',
    cc_list TEXT NOT NULL DEFAULT '',
    bcc_list TEXT NOT NULL DEFAULT '',
    -- The user changed the recipients: Outlook's own reply recipients no longer replace them.
    recipients_edited INTEGER NOT NULL DEFAULT 0,
    -- The editor's text in its own format, and as HTML for Outlook.
    body_lines TEXT NOT NULL DEFAULT '',
    body_html TEXT NOT NULL DEFAULT '',
    body_text TEXT NOT NULL DEFAULT '',
    -- Outlook's quoted history of a reply or forward, sent as Outlook made it.
    quoted_html TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    -- updated_at of the content Outlook last saved.
    saved_version INTEGER,
    -- editing, sending, unknown, failed, held
    state TEXT NOT NULL DEFAULT 'editing',
    send_at INTEGER
);

CREATE INDEX drafts_by_conversation ON drafts (conv_key);

CREATE TABLE draft_files (
    local_id TEXT PRIMARY KEY,
    draft_id TEXT NOT NULL REFERENCES drafts (local_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    content_type TEXT NOT NULL,
    -- A picture the body shows (cid:), else a plain attachment.
    content_id TEXT,
    bytes BLOB NOT NULL,
    -- The attachment on Outlook's draft, once uploaded.
    server_id TEXT
);

CREATE INDEX draft_files_by_draft ON draft_files (draft_id, position);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
