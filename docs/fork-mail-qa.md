# Mail QA pass, 25 Dec 2026 (paused)

I ran the app against the owner's real mailbox and compared it with Outlook on the web in Chrome. Screenshots of real mail stayed in the scratchpad and were deleted. Nothing in this file comes from real mail.

## Bugs found and fixed (not yet committed)

| # | Bug | Cause | Fix | Test |
|---|---|---|---|---|
| 1 | The app started on Mail, the last view used, but Mail showed no folders or mail and never synced. | Mail was made before sign-in created the engine, so it had no Outlook connection, and nothing gave it one later. | `mail_api()` in `app-mail-state/src/lib.rs`. The AppState observer connects Mail once the engine arrives, checks the right to send, and syncs. `check_outlook_rights` is now `pub(crate)`. | `mail_shown_before_sign_in_connects_when_the_engine_arrives` |
| 2 | Mail kept its cache in memory in a normal run, so nothing was saved and every start downloaded everything again. | `AppState.database` is set only by `--database`. | New `AppState::mail_database()` in `app-state/src/mail_slot.rs` (fork file). Without the flag it uses the account's data folder, next to `cache.sqlite3`. Used by `MailState::new`, the rail unread count and the Ctrl+K hook (`app/src/mail_shell.rs`). Sign-out already removes the file. | `mail_is_kept_on_disk_without_the_database_flag` |
| 3 | A row whose preview had line breaks (for example a quarantine digest) printed on two lines and overlapped the next row. | Outlook's `bodyPreview` keeps line breaks. | `one_line()` in `mail/src/mail_store.rs`, on write and on read. Mail cached before the fix displays correctly too. | `a_preview_with_line_breaks_shows_on_one_line` |
| 4 | Row times did not match Outlook: "Thu" where Outlook shows "Thu 5:49 PM". | The list used upstream's Teams chat format. | `row_time()` in `app-mail/src/views/mail_list.rs`: the time today; weekday and time up to 3 days old; then weekday and date; the year for other years. Also used for collapsed messages in a conversation. | `mail_rows_date_as_outlook_does` |

Checked live after the fixes: Mail connects at start, `mail.sqlite3` is created, folder unread counts match Outlook (Inbox, GOS-ALERTS, OTN-ALERTS, TEAMS_CHATS, ZAIN ALERTS), unread rows match Outlook's bold rows, the previews are on one line, and the times read like Outlook's.

Bug 4 uncertainty: the 3-day limit comes from what Outlook showed (Tuesday with a time, Monday with a date, on a Friday). It could be a 72-hour limit instead; a Tuesday mail before the current hour would tell the two apart.

## Differences from Outlook, not fixed (outside the spec, or open to choice)

- Pinned mail: Outlook shows pinned mail at the top of the Inbox. We don't. Graph v1 has no pin property.
- Focused/Other tabs and Today/Yesterday headings: not in the spec.
- Folders: Outlook shows Notes and hides Outbox; we show Outbox and hide Notes. Outlook also has Favorites and lets the owner reorder folders.
- Outlook shows attachment chips under a row; we show a paperclip only.

## Still to do

1. Run the whole affected test set (`cargo t -- mail mail_shell crate_layers layout_guard locale`), then commit the 4 fixes, one topic per commit.
2. Continue QA on the real account, comparing with Outlook in Chrome:
   - folders other than Inbox, paging to the end of a long folder;
   - reading: HTML mail, pictures (blocked, then shown), attachments, Open in Outlook;
   - search (local and Outlook) and the typed filters;
   - things that can be undone: mark read/unread, flag/unflag, checked in Outlook, then set back;
   - New mail, Reply, Forward to the test address, Done → in Outlook Drafts with the "Rusty Teams" category, then discard;
   - Mail settings; the Agents menu with the stand-in agent; the MCP tools with the setting on and off;
   - offline and back online; restart, where Mail should paint from disk with no spinner.
3. Run the same flows in `--demo`, for the writes that must not touch the real mailbox (move, delete, send).
4. Fix whatever comes up, add the results to `docs/fork-mail.md`, and get a fresh review of the fixes.
