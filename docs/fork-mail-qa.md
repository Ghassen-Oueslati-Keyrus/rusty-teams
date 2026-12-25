# Mail QA pass, 25 Dec 2026

I ran the app against the owner's real mailbox and compared it with Outlook on the web in Chrome. Screenshots of real mail stayed in the scratchpad and were deleted. Nothing in this file comes from real mail.

## Bugs found and fixed

| # | Bug | Cause | Fix | Test |
|---|---|---|---|---|
| 1 | The app started on Mail, the last view used, but Mail showed no folders or mail and never synced. | Mail was made before sign-in created the engine, so it had no Outlook connection, and nothing gave it one later. | `mail_api()` in `app-mail-state/src/lib.rs`. The AppState observer connects Mail once the engine arrives, checks the right to send, and syncs. `check_outlook_rights` is now `pub(crate)`. | `mail_shown_before_sign_in_connects_when_the_engine_arrives` |
| 2 | Mail kept its cache in memory in a normal run, so nothing was saved and every start downloaded everything again. | `AppState.database` is set only by `--database`. | New `AppState::mail_database()` in `app-state/src/mail_slot.rs` (fork file). Without the flag it uses the account's data folder, next to `cache.sqlite3`. Used by `MailState::new`, the rail unread count and the Ctrl+K hook (`app/src/mail_shell.rs`). Sign-out already removes the file. | `mail_is_kept_on_disk_without_the_database_flag` |
| 3 | A row whose preview had line breaks (for example a quarantine digest) printed on two lines and overlapped the next row. | Outlook's `bodyPreview` keeps line breaks. | `one_line()` in `mail/src/mail_store.rs`, on write and on read. Mail cached before the fix displays correctly too. | `a_preview_with_line_breaks_shows_on_one_line` |
| 4 | Row times did not match Outlook: "Thu" where Outlook shows "Thu 5:49 PM". | The list used upstream's Teams chat format. | `row_time()` in `app-mail/src/views/mail_list.rs`: the time today; weekday and time up to 3 days old; then weekday and date; the year for other years. Also used for collapsed messages in a conversation. | `mail_rows_date_as_outlook_does` |
| 5 | Closing a reply that nobody wrote in kept it as a draft and saved it to Outlook Drafts. Outlook throws it away. | `close_compose` always kept the draft. | `ComposeSession.untouched`: a new answer is untouched until an edit or a file, and closing an untouched one discards it. A draft reopened from the drafts is never discarded. Without Outlook, discarding only removes this device's copy. | `a_reply_closed_unwritten_leaves_no_draft` |
| 5b | A draft discarded while Outlook was still creating it left Outlook's copy in Drafts (`link_server_draft` found no row and the new draft was forgotten). | Race between discard and the first save. | `save_to_outlook` moves that copy to Deleted Items, as Discard does. | `a_draft_discarded_while_outlook_makes_it_is_thrown_away_there_too` |
| 6 | While an answer was open, the Reply row disappeared, so Mark as unread moved under the pointer that had just clicked Reply. | `reply_bar` returned nothing while answering. | The row stays, with Reply, Reply all and Forward disabled. | Checked in the demo |
| 7 | Search: Outlook's `hasattachments:yes` was taken as a word and found nothing. The spec names `hasattachments:`. | Only `has:attachment` was parsed. | `hasattachments:` / `hasattachment:` with `yes` or `true`. | `outlooks_attachment_form_is_a_filter_not_a_word` |
| 8 | Mail read or flagged in Outlook stayed unread or unflagged here (the Inbox had 6 unread where Outlook had 2). | Outlook's delta link never reported these changes: `teams-probe mail-sync --delta-watch` watched it for 5 minutes, with and without `$orderby`, after a mail was marked unread in Outlook. | Each regular round also reads id, read state and flag of the folder's newest 100 messages (`MailApi::states`) and takes Outlook's values. A change of ours still queued keeps its value. Checked live: a mail marked read in Outlook showed read here within a minute. | `a_later_round_takes_read_and_flag_changed_in_outlook`, `states_carry_read_and_flag_and_skip_what_lacks_them` |
| 8b | After bug 8's fix, the Inbox unread count fell to 0. | Those changes adjusted a folder count that Outlook had already counted them in. | After such changes, the folder's own count is read again from Outlook. | Same sync test |
| 9 | Marking read or unflagging changed a label's width, and the triage buttons jumped between the Reply row and a row of their own, under the pointer. | Both button groups shared one wrapping row. | Two fixed rows (`mail_view.rs`). | Checked in the demo |
| 10 | Enter in the search box opened the first hit, which marks its conversation read. Outlook only runs the search. | Built that way. | Enter moves to the results; Down opens the first. | Checked live |
| 11 | Search hits did not show unread mail as unread, and dated rows in the chat format ("Wed"). | The hit row had its own styling. | The list's accent bar, subject style and `row_time`. | Checked live |
| 12 | A hit in an older, read message of a conversation opened collapsed. Outlook opens the message the hit found. | Only the newest and unread messages opened. | `hit_message` in `MailState`, expanded with the newest. | `a_hit_in_an_older_message_opens_expanded` |

Checked live after the fixes: Mail connects at start, `mail.sqlite3` is created, folder unread counts match Outlook (Inbox, GOS-ALERTS, OTN-ALERTS, TEAMS_CHATS, ZAIN ALERTS), unread rows match Outlook's bold rows, the previews are on one line, and the times read like Outlook's.

Bug 4 uncertainty: the 3-day limit comes from what Outlook showed (Tuesday with a time, Monday with a date, on a Friday). It could be a 72-hour limit instead; a Tuesday mail before the current hour would tell the two apart.

How bug 5 was found: on the real account, a click meant for Mark as unread hit Reply (the "Connecting…" banner had moved the toolbar), and another flagged the mail. Nothing reached Outlook, because DNS had failed by then. The stray draft was discarded and the mail unflagged in the app, so the local queue is empty and Outlook's Drafts are empty.

Checked in the demo with no problems: search with highlights and filter chips, the draft-only Done flow, Archive with Undo (the notice and its Undo last 6 s, like every app notice), Mail settings, the ungrouped list, and Mail painting from disk at start with no spinner.

Not a bug: Undo looked broken twice, but both times the click came after the 6 s notice had gone.

Review of the fixes since `aa946f48` (a fresh subagent): 4 findings. Fixed: a states answer older than a change of ours turned it back, and Outlook's unread count replaced ours while a change was queued (`outlook_state_older_than_a_change_of_ours_is_not_taken`). Not fixed: closing a brand-new reply within the instant its first save runs can leave a stray draft (narrow race, low). Answered: an untouched reply is discarded on close, as Outlook does; checked live that one leaves no draft.

## Differences from Outlook, not fixed (outside the spec, or open to choice)

- Pinned mail: Outlook shows pinned mail at the top of the Inbox. We don't. Graph v1 has no pin property.
- Focused/Other tabs and Today/Yesterday headings: not in the spec.
- Folders: Outlook shows Notes and hides Outbox; we show Outbox and hide Notes. Outlook also has Favorites and lets the owner reorder folders.
- Outlook shows attachment chips under a row; we show a paperclip only. In a message, Outlook shows attachments above the text; we show them below.
- In search results, every hit of the open conversation is highlighted; Outlook highlights only the hit you clicked.

## Still to do

DNS failed from about 11:00 to 13:00 UTC on 25 Dec and is back. Checked live since, all fine: paging through GOS-ALERTS (350 mail) with its count matching Outlook; mark unread and flag from the app reached Outlook (Inbox count matched), then set back; a new mail to the test address with Done landed in Outlook Drafts with the "Rusty Teams" category, then deleted there.

Then checked live, fine: `hasattachments:yes` search (every hit has an attachment and its folder), HTML mail with inline pictures, a PDF attachment matching Outlook's name and size, and the Agents menu (Answer this, Build this, Manage actions; not run on real mail, the demo covers running one).

Not checked, and why:
- Open in Outlook: not clicked, it opens a browser on the user's desktop. The button uses Outlook's own `webLink` for the message, as Graph gives it; no test checks it.
- Offline from the start: upstream stops at its sign-in screen before Mail loads. Offline mid-session was met during the DNS outage: the "Connecting…" banner showed and changes stayed queued; replay is covered by `replay_sends_in_order_once_and_stops_offline`.
- The MCP tools live: they need an MCP client; `mail_tools_need_the_app_and_a_mail_is_never_written` covers them.

During this pass the Inbox's two unread conversations turned read between two runs of the app. The app had opened only one of them, so they were most likely read elsewhere by the owner; they were left as they are.
