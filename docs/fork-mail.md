# Fork: Outlook mail

This fork adds Outlook mail to Rusty Teams. Upstream lists personal apps in the app bar as out of
scope, so the feature lives here only. New code goes in new files and crates. Upstream files get
only small connection edits, each in a block marked `// fork: mail` (`# fork: mail` in TOML).

## Upstream files touched

| File | Why |
|---|---|
| `crates/graph/src/lib.rs` | Declares the `mail` module and exports its scope names. |
| `crates/graph/src/urls.rs` | `mail_folder` URL, in one block above the tests. |
| `crates/cli/src/main.rs` | `teams-probe mail-access` subcommand (Phase 0 access check). |
| `crates/cli/Cargo.toml` | `serde_json` as a dev-dependency for the probe's tests. |

## New files

| File | What |
|---|---|
| `crates/graph/src/mail.rs` | Graph mail calls. Scopes `Mail.ReadWrite` and `Mail.Send`, named exactly. |
| `scripts/fork-mail-bench.py` | Startup, memory, CPU and scroll bench of `--demo` on Xvfb. |
| `crates/cli/src/mail_access.rs` | Read-only check: Inbox unread count with `Mail.ReadWrite`, a `Mail.Send` token without sending. Prints granted or not, HTTP status and Graph's error code only. |

## Syncing with upstream

`docs/*` is ignored upstream. This file was added with `git add -f` and stays tracked, so
`.gitignore` is not touched.

1. `git fetch upstream && git merge upstream/main`.
2. Conflicts in `Cargo.lock`: take upstream's, then let cargo regenerate it (`cargo metadata >/dev/null` or any build). Never edit it by hand.
3. Conflicts elsewhere: keep upstream's change and put the `// fork: mail` block back.
4. `cargo t mail`, `cargo t crate_layers`, `cargo t layout_guard`.
5. `cargo run -p app -- --demo` and open Mail.

## Performance baseline

Taken on 22 Dec 2026 at `fec2edeb` (upstream `015d88b` plus the access check, which adds no
code the app runs). Intel Core Ultra 7 165U, 14 threads, 30 GB, Ubuntu 24.04. Rust 1.100.1,
clang 21.1.8, mold.

Startup, memory, CPU and scrolling: `scripts/fork-mail-bench.py --bin target/release/teams
--runs 7 --idle 30` (release build, `--demo`, private Xvfb with software Vulkan, throwaway XDG
folders; one warm-up run discarded). Median and range of 7 runs, none failed. Raw runs in
`target/fork-mail-bench/baseline-fec2edeb.json`.

| Measure | Median | Range |
|---|---|---|
| First paint after process start | 416.5 ms | 402.6 to 438.8 ms |
| RSS after 45 s, Mail never opened | 362.6 MB | 360.8 to 364.2 MB |
| PSS after 45 s | 308.6 MB | 306.8 to 310.0 MB |
| CPU over 30 s of the demo scene | 149.3 % | 141.9 to 153.0 % |
| Frames drawn in those 30 s | 375 | 358 to 388 |
| Scroll (conversation, then chat list): longest prepaint to paint | 11.62 ms | 10.47 to 13.84 ms |
| Scroll: longest gap between frames | 129.7 ms | 128.2 to 131.8 ms |

Caveats:

- The demo is never idle: a meeting timer, typing dots and a build spinner draw about 12 frames
  a second, and software rendering makes each frame cost CPU. "Idle CPU" is that scene's cost.
  It varies by about 5 % between runs, so smaller changes do not show.
- Times are software rendering. Scrolling the existing chat list already takes 10.5 to 13.8 ms
  of UI-thread layout and paint, so the 8 ms limit has to be checked on a real GPU.
- The first paint is warm-cache (the page cache is not dropped: that needs root).

Incremental `cargo build -p app` after a one-line edit, `scripts/time-rebuild.sh --runs 3`,
fastest of 3:

| Edit in | App build |
|---|---|
| `crates/app/src/views/shell.rs` | 4.9 s (CPU 1.8 s) |
| `crates/app-sidebar/src/views/rail.rs` | 5.3 s (CPU 2.0 s) |
| `crates/app-calendar/src/views/mod.rs` | 4.8 s (CPU 1.9 s) |
| `crates/graph/src/mail.rs` | 13.2 s (CPU 19.4 s) |

## Findings

- **Phase 0 access check, 22 Dec 2026, on the owner's work account** (`teams-probe mail-access`):
  `Mail.ReadWrite` granted (HTTP 200), `Mail.Send` not granted (the token Microsoft gives the
  Teams web client does not carry it). Mail is therefore read and triage only: no send,
  reply, reply all, forward or compose controls.

- **Trouter carries no mail event** (code reading at `015d88b`, not a live capture). The socket
  registers as `TeamsCDLWebWorker` (chat) and `SkypeSpacesWeb` (calls)
  (`registration_body` in `crates/chatsvc/src/realtime/native.rs`). `notification_payload`
  handles the chat service's `messaging` path and `unifiedPresenceService`; every other path
  becomes `eventKind: "other"`. Nothing subscribes to an Exchange or Outlook source, so new mail
  is found by polling the Inbox delta.
- **Graph `$search` on mail** (from the docs, not yet tested on a mailbox):
  - Source: <https://learn.microsoft.com/en-us/graph/search-query-parameter>
  - A bare term searches only `from`, `subject` and `body`. Recipients and attachment names need
    their KQL prefixes (`participants:`, `recipients:`, `to:`, `cc:`, `bcc:`, `attachment:`), so
    a typed term has to be sent as an OR over those as well to cover "everything".
  - At most 1,000 results per search, sorted by sent date. Paging is by `@odata.nextLink`; never
    build `$skip` by hand. The docs say nothing about combining `$filter` or `$orderby` with
    `$search` on messages, so filters such as unread and flagged are applied locally to the
    server hits.
  - `/me/messages` includes Deleted Items
    (<https://learn.microsoft.com/en-us/graph/api/user-list-messages?view=graph-rest-1.0>).
    Archive, Junk and Sent are not named, and the search page's example speaks of the Inbox
    only. To check on a live mailbox, read-only, before Phase 6.
  - The attachment prefix is spelled `hasAttachment` in the table and `hasAttachments` in the
    example: test both. `ConsistencyLevel` is documented for directory objects only.
