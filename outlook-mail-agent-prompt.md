# Task: add Outlook mail to my Rusty Teams fork

You are working in my fork of `danieldaeschle/rusty-teams`, a native Microsoft Teams client in Rust (GPUI, SQLite). Add a **Mail** entry to the left rail, directly under Calendar, that opens a native Outlook mail view in the main window. It must work like Outlook for daily mail, above all **replying** and **searching the whole mailbox**, and feel exactly as fast as the rest of the app.

Native means GPUI views, like Calendar. Do not embed Outlook on the web in a webview.

## 1. Read first

- ADRs in `docs/decisions/`: 0002 (calendars), 0003 (sign-in), 0022 and 0059 (parking and sleeping the browser), 0040 (sync intervals).
- The Calendar feature end to end. It is your template.

These notes were taken at upstream commit `015d88b` (22 Dec 2026). If my fork differs, trust the code and tell me what changed.

| Topic | Where |
|---|---|
| Rail button | `rail_items`, `display_label` in `crates/app-sidebar/src/views/rail.rs` |
| Tab enum, key, availability, open/enter/close | `SidebarTab` in `crates/app-sidebar/src/views/sidebar.rs` |
| Main window wiring | `covers_conversation`, `show_sidebar`, `sync_shown` and the `CalendarView` entity in `crates/app/src/views/shell.rs` |
| Views / state split | `crates/app-calendar` and `crates/app-calendar-state` |
| Graph client, paging, batching | `crates/graph/src/client.rs`, `page.rs`, `urls.rs`, `mailbox.rs` |
| Tokens and HTTP | `crates/session/src/scope.rs`, `native.rs`, `assets/fetch.js` |
| Cache | `crates/store/src/calendar_cache.rs`, `migrations.rs`, `migrations/` |
| Availability per account type | `crates/app-base/src/capabilities.rs`, `calendar_available` in `crates/app-state/src/org_actions.rs` |
| Shortcuts | `crates/app-widgets/src/views/shortcuts.rs` |
| Layer test, layout test | `crates/app/src/crate_layers.rs`, `crates/app/src/layout_guard.rs` |

## 2. Phase 0: prove mail access before building anything

The app has no app registration. It uses the tokens Microsoft grants to the Teams web client. The repo already uses `MailboxSettings.ReadWrite`, but nothing proves that `Mail.ReadWrite` and `Mail.Send` are granted. (`Mail.Send` appears only in a unit test with a fake transport.)

1. Write a small read-only check through the existing `Session` and `Graph` code: `GET /v1.0/me/mailFolders/inbox?$select=unreadItemCount` with `Scope::graph("Mail.ReadWrite")`.
2. Request exactly `Mail.ReadWrite`. `covers` in `fetch.js` matches scope names literally, so asking for `Mail.Read` fails even when `Mail.ReadWrite` is granted.
3. Check that a `Mail.Send` token can be obtained. Do not send anything.
4. I run the check on my own account. It prints only granted/not granted and the HTTP status: no token, address, subject or count.

**Stop here and give me the result.**

- Both granted: continue.
- Only `Mail.ReadWrite`: continue with reading and triage, and leave out every send control.
- Neither: do not build the feature. Do not borrow another Microsoft app's client id, scrape Outlook on the web or store tokens. Explain the options, including my own Entra app registration with admin consent, and wait.

## 3. Scope

**Version 1**

- Rail entry with the Inbox unread count, using the existing badge.
- Three panes: folders, message list, reading pane. On narrow windows, collapse to list, then message, following the app's existing responsive behaviour.
- Folders: Inbox, Drafts, Sent, Archive, Deleted, Junk, then the user's own folders with their hierarchy and unread counts.
- List row: sender, subject, preview, time, unread, flag, attachment and importance marks. Filters: All and Unread.
- Reading pane: headers, recipients, body, inline images, attachment list with download through the existing download code.
- Actions: mark read/unread, flag, archive, move, delete (to Deleted Items only), undo where the app already has the pattern.
- Conversations: messages grouped by `conversationId` as in Outlook, newest first, with my sent replies included. A setting turns grouping off.
- Compose, reply, reply all, forward, drafts and attachments, as specified under "Replying".
- Search across the whole mailbox, as specified under "Search".
- Full keyboard use: up/down, Enter, Esc, Delete, reply, and a free shortcut to open Mail. Check `SHORTCUTS` for conflicts.
- New-mail notifications through `app-notify`, with their own setting, respecting Do not disturb. They must not alert about mail that was already there on the first sync.

**Not in version 1:** shared mailboxes, rules, categories editing, rich signature editor, S/MIME, permanent delete. No placeholder buttons for them.

**Replying**

- Reply opens inline under the message, as in Outlook, with a button to pop it out. Focus is in the text at once.
- Create the draft with Graph `createReply`, `createReplyAll` or `createForward`, so quoting, recipients and threading match Outlook. Show the editor immediately and create the draft in the background; typing never waits for the network.
- To, Cc and Bcc with people suggestions from the existing people search. Reply all leaves out my own address.
- Formatting, lists, links, pasted images and spell check, reusing the existing composer parts. The quoted history is kept intact when sent, even where it can only be shown simplified.
- Attachments by button, paste and drag; use an upload session for files over 3 MB.
- Autosave locally on every pause and to the server draft every few seconds. A draft survives a restart and also appears in Outlook.
- Ctrl+Enter sends. Undo send for 10 seconds, adjustable or off. Closing the app inside that window keeps the draft and does not send it.
- Warn before sending with no recipient, no subject, or text that mentions an attachment when there is none.
- An optional plain-text signature, stored locally, since Graph does not offer Outlook's signatures.

**Search**

- "Everything" means every folder, including Archive, Sent, Deleted and mail never cached on this device. The default scope is all folders; the current folder is one click away.
- Results appear while typing: local FTS5 hits first, then server hits from `/me/messages?$search=` merged in without moving the selected row or showing duplicates. Debounce server requests and cancel outdated ones.
- Cover sender, recipients, subject, body and attachment names. Verify which of these Graph's `$search` covers, and whether it includes Deleted Items; close gaps and report any that remain.
- Filters as in Outlook: from, to, date range, folder, unread, flagged, has attachments. Accept typed forms too: `from:`, `to:`, `subject:`, `hasattachments:`.
- Show the folder of each hit, highlight the matches, load more on scroll. Open, reply and triage work directly from results.
- Offline, say clearly that only mail stored on this device was searched.
- Add mail hits to the existing Ctrl+K search as their own group, without slowing the chat and people results.

**Account**

- Mail always uses the account already signed in to Rusty Teams, through the existing `Session`. No second sign-in, account picker, password field or separate token store.
- When the Teams session expires, use the app's existing sign-in flow. Cached mail stays readable meanwhile.
- An instance started with `--account <name>` shows that account's mailbox only. Never mix cached mail, drafts or notifications between accounts; add a test for that.
- Signing out of Teams also signs out of Mail and removes its cached data.

Hide Mail for guest orgs and personal accounts, as Calendar does, through a capability of its own.

## 4. Architecture

- New crates `app-mail` (views) and `app-mail-state` (state entity above `AppState`), mirroring the two calendar crates. State updates `AppState` through methods; `AppState` answers with events only.
- Register both in `crate_layers.rs`, the workspace `Cargo.toml`, `[profile.release.package.<name>] opt-level = 1`, and the macOS check in `.github/workflows/test.yml`.
- Graph calls go in `crates/graph/src/mail.rs`, with URLs in `urls.rs`. Use `graph.microsoft.com/v1.0` only.
- **Mail gets its own SQLite file** per account and org, next to the main cache, with its own `user_version` and migration list. Never add to `crates/store/src/migrations/` or `MIGRATIONS`: upstream numbers migrations by list position, so a fork migration there would collide with the next upstream one and could leave my database without upstream's change.
- It holds folders, message headers, bodies, delta links, pending actions, and an FTS5 index over subject, sender, preview and cached body, following the existing message search. Open it on first use of Mail (or for the unread count, off the UI thread).
- Sign-out must delete this file and its `-wal`, `-shm` and `-journal` files. `account_paths` in `crates/app/src/sign_out.rs` matches fixed names, so extend it and add a test.
- Respect `mode.read_only` and `mode.demo`. Add demo mail with invented people so every state works with `--demo`.

**Sync**

- One delta query per folder: `/me/mailFolders/{id}/messages/delta`, with a tight `$select` (no body), `$orderby=receivedDateTime desc` and `Prefer: odata.maxpagesize=50`. Store the `deltaLink`.
- First sync: newest page of the Inbox first, show it, then backfill in the background up to a limit (default 30 days or 1,000 messages per folder). Load older mail when the user scrolls.
- Sync other folders only when opened.
- Graph push needs a public webhook, so poll the Inbox delta: every 60 s while Mail is visible, every 5 min otherwise, at once on opening Mail or coming back online. First check whether the existing Trouter socket already delivers a mail event that could trigger it. Report what you find; do not guess.
- An expired delta token (HTTP 410) restarts that folder's sync without clearing the visible list.
- At most 3 mail requests at a time, below Graph's limit of 4 per mailbox, which calendar calls share. Honour `Retry-After`. Mail must never delay chat requests.
- Use the native HTTP path, so polling never wakes the parked or sleeping browser except for token renewal.

**Writes**

- Apply to the UI and cache at once, then send. On failure, roll back and show the existing notice.
- Queue triage actions made offline. Replay them in order, without duplicates.
- Never retry a send automatically when the outcome is unknown (`WriteInterrupted`, timeout). Keep the draft and say so.

**HTML mail is untrusted input**

- Linux has no embedded webview here, so render natively. Start from the HTML support in `vendor/gpui-base/src/text/format/html.rs` and the existing message rendering. Parse and sanitize off the UI thread into a render model, and cache that model.
- No scripts, forms, iframes or external CSS. Links open through the app's existing link handling and show their real target.
- Block remote images by default, with "Show images" per message. Load `cid:` images from the attachments.
- Every mail opens readable: when the layout is too complex, show simplified text and an "Open in Outlook" link (`webLink`).

**Keeping the fork easy to sync**

I merge upstream `main` regularly, and it moves fast.

- Put new code in new files and crates. In upstream files, add only the few lines that connect Mail. No refactors, renames, reordering or formatting there.
- Do not edit `vendor/`. If Mail seems to need it, ask me first.
- Keep each connection point in one small block marked `// fork: mail`.
- Add `docs/fork-mail.md`: every upstream file touched and why, plus the sync steps (merge, regenerate `Cargo.lock` with cargo rather than by hand, run the filtered mail tests, `crate_layers`, `layout_guard`, then the demo).
- Add one test that fails if the Mail tab is no longer wired into the rail and the shell, so a bad merge is caught.

## 5. Performance: a hard requirement

Before writing feature code, measure the current app in a **release** build on this machine and save the numbers. Use `RUSTY_TEAMS_FRAME_LOG` for frames and `scripts/time-rebuild.sh` for rebuilds. Measure again after each phase, with the same method.

| Measure | Limit |
|---|---|
| Cold start to first paint, Mail not opened | Within 3 % of baseline |
| Idle memory, Mail never opened | At most 5 MB over baseline |
| Idle CPU | No measurable increase |
| Click on Mail to cached list on screen | 50 ms |
| Open a cached message | 50 ms; first render of a heavy newsletter 150 ms |
| Scroll a folder of 10,000 cached messages | No frame drops compared with the chat list; no UI-thread work over 8 ms |
| Reply click to typing | 50 ms, network not needed |
| Typing in a reply | No slower than the chat composer |
| Local search over 10,000 messages | First results in 50 ms |
| Memory with Mail open on 10,000 messages | At most 60 MB over baseline |

How to get there:

- Create the mail state and view on first open, not at startup. Only the unread count may exist before that, read from the cache.
- Paint from SQLite first, always. No spinner when cached data exists.
- No network, SQLite, HTML parsing or image decoding on the UI thread.
- Keep conversation summaries in their own table, updated during sync. Do not group messages while rendering.
- Virtualize the list with fixed row heights (`uniform_list`, already used in `reaction_picker.rs`). Page headers from SQLite by keyset, not `OFFSET`.
- Keep row data small and prebuilt. Do not format dates or clone message lists in `render`.
- Notify only the entity that changed. A mail sync must not redraw chats or the whole shell.
- Prefetch the bodies of the next two messages only, and cancel when the selection moves.
- Bound every in-memory cache (bodies, images) with an LRU limit.
- Any new dependency needs a reason and must pass `deny.toml`.

If a limit fails, fix it before moving on. If you believe a limit is wrong, show me the measurement and ask. Report real numbers only; if you could not measure something, say so.

## 6. Safety

- Never send, move, flag or delete mail on my real account. Test writes with fakes and `--demo`. I will test live writes myself, with mail to my own address.
- No real mail data, addresses or tokens in code, tests, fixtures, logs, screenshots or commits. Log counts and status codes only.
- Tokens stay in memory, as today.
- Do not expose mail to the MCP server or the agents feature in this version.

## 7. Order of work

Stop after each phase with a short report: what works, the numbers, what is untested.

1. **Access check** (section 2) and the performance baseline.
2. **Data:** Graph module, mail database, store, delta sync, tests with invented fixtures (paging, deletes, moves, 410, 429, offline).
3. **Read:** rail entry, folders, list, reading pane, demo data.
4. **Triage:** actions, offline queue, undo, unread badge.
5. **Reply and compose:** everything under "Replying".
6. **Search:** everything under "Search".
7. **Notifications, settings, shortcuts.**
8. **Final check** against sections 5 and 8.

Work on a branch, one topic per commit, titles as in `CONTRIBUTING.md`. Do not push or open a pull request unless I ask. Upstream lists personal apps in the app bar as out of scope, so this stays in my fork: keep changes to existing files small, so I can keep merging upstream.

## 8. Done when

- [ ] Every item under "Version 1" works with `--demo`, or was dropped by the Phase 0 result.
- [ ] Tests cover reply, reply all and forward recipients, draft recovery after a crash, undo send, an unknown send outcome, and merged local and server search results.
- [ ] Every limit in section 5 has a before and after number.
- [ ] Filtered tests for changed modules pass (`cargo t <filter>`, never `cargo test -p`), plus `crate_layers` and `layout_guard`.
- [ ] `cargo fmt` is clean (never `--all`).
- [ ] New strings are in `en.yml` and every complete language file.
- [ ] Screenshots from `scripts/headless-shot.sh` show wide, narrow, light, dark, empty, offline and error states.
- [ ] An ADR records the main choices: native mail view, separate mail database, delta polling, blocked remote images. Name it `fork-mail.md`, without a number, so it cannot clash with upstream's.
- [ ] `git diff --stat` against upstream shows only small connection edits in upstream files, all listed in `docs/fork-mail.md`.
- [ ] A trial merge of the latest upstream `main` on a throwaway branch builds and passes the same tests.
- [ ] Calendar, chats and calls behave as before.
- [ ] A fresh reviewer (subagent or new session) has read the full diff, and each finding is fixed or answered.

Start with section 1, then Phase 1. If something here conflicts with the code, tell me before working around it.