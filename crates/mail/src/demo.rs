//! Invented mail for `--demo`: people, companies and addresses that do not exist
//! (`example.com`, `example.org`), so every Mail state can be shown without an account.

use chrono::{DateTime, Duration, Utc};
use graph::{
    Importance, MailAddress, MailAttachment, MailBody, MailChange, MailFolder, MailMessage,
    WellKnownFolder,
};

use crate::error::Result;
use crate::mail_store::MailStore;

const ME: (&str, &str) = ("Dana Demo", "dana@example.com");

const PEOPLE: [(&str, &str); 8] = [
    ("Mara Lindqvist", "mara@example.com"),
    ("Jonas Ortega", "jonas@example.com"),
    ("Priya Raman", "priya@example.com"),
    ("Theo Brandt", "theo@example.org"),
    ("Aiko Tanaka", "aiko@example.org"),
    ("Release Bot", "noreply@builds.example.com"),
    ("Northwind Travel", "bookings@travel.example.org"),
    ("Weekly Digest", "digest@news.example.org"),
];

fn person(index: usize) -> MailAddress {
    let (name, address) = PEOPLE[index % PEOPLE.len()];
    MailAddress {
        name: name.into(),
        address: address.into(),
    }
}

fn me() -> MailAddress {
    MailAddress {
        name: ME.0.into(),
        address: ME.1.into(),
    }
}

fn folder(id: &str, name: &str, parent: &str) -> MailFolder {
    MailFolder {
        id: id.into(),
        display_name: name.into(),
        parent_folder_id: Some(parent.to_owned()),
        child_folder_count: 0,
        unread_item_count: 0,
        total_item_count: 0,
    }
}

struct Seed {
    id: &'static str,
    folder: &'static str,
    conversation: &'static str,
    from: Option<usize>,
    subject: &'static str,
    preview: &'static str,
    minutes_ago: i64,
    read: bool,
    flagged: bool,
    attachments: bool,
    high: bool,
}

const SEEDS: &[Seed] = &[
    Seed {
        id: "d-rollout-1",
        folder: "inbox",
        conversation: "rollout",
        from: Some(0),
        subject: "Release 42 rollout plan",
        preview: "Here is the plan for Friday: freeze the branch at noon, tag at three.",
        minutes_ago: 12,
        read: false,
        flagged: true,
        attachments: true,
        high: true,
    },
    Seed {
        id: "d-rollout-2",
        folder: "sent",
        conversation: "rollout",
        from: None,
        subject: "RE: Release 42 rollout plan",
        preview: "Looks good. I will take the release notes.",
        minutes_ago: 30,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-rollout-3",
        folder: "inbox",
        conversation: "rollout",
        from: Some(1),
        subject: "RE: Release 42 rollout plan",
        preview: "Can we move the freeze to 11? QA needs the extra hour.",
        minutes_ago: 45,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-budget",
        folder: "inbox",
        conversation: "budget",
        from: Some(2),
        subject: "Q1 budget review",
        preview: "Attached are the numbers for the first quarter. Please check the travel line.",
        minutes_ago: 95,
        read: false,
        flagged: false,
        attachments: true,
        high: false,
    },
    Seed {
        id: "d-build",
        folder: "inbox",
        conversation: "build",
        from: Some(5),
        subject: "Build 1873 passed",
        preview: "All 412 tests passed on staging. Artifacts are ready.",
        minutes_ago: 160,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-digest",
        folder: "inbox",
        conversation: "digest",
        from: Some(7),
        subject: "This week in product design",
        preview: "Five essays on calm interfaces, a field guide to empty states, and more.",
        minutes_ago: 300,
        read: false,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-travel",
        folder: "inbox",
        conversation: "travel",
        from: Some(6),
        subject: "Your trip to Lisbon is confirmed",
        preview: "Booking NW-48213: flight on 14 January, hotel for three nights.",
        minutes_ago: 1500,
        read: true,
        flagged: true,
        attachments: true,
        high: false,
    },
    Seed {
        id: "d-offsite-1",
        folder: "inbox",
        conversation: "offsite",
        from: Some(3),
        subject: "Offsite agenda",
        preview: "Day one is strategy, day two is the hackathon. Ideas welcome.",
        minutes_ago: 2900,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-offsite-2",
        folder: "inbox",
        conversation: "offsite",
        from: Some(4),
        subject: "RE: Offsite agenda",
        preview: "Could we add a session on accessibility?",
        minutes_ago: 2800,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-review",
        folder: "inbox",
        conversation: "review",
        from: Some(2),
        subject: "Design review notes",
        preview: "Thanks everyone. Notes and next steps below.",
        minutes_ago: 4400,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-draft",
        folder: "drafts",
        conversation: "draft",
        from: None,
        subject: "Ideas for the offsite",
        preview: "A few thoughts before Thursday:",
        minutes_ago: 70,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-archived",
        folder: "archive",
        conversation: "archived",
        from: Some(1),
        subject: "Contract renewal signed",
        preview: "Both copies are signed and filed.",
        minutes_ago: 20000,
        read: true,
        flagged: false,
        attachments: true,
        high: false,
    },
    Seed {
        id: "d-deleted",
        folder: "deleted",
        conversation: "deleted",
        from: Some(7),
        subject: "Last chance: spring sale",
        preview: "Everything 20 % off until Sunday.",
        minutes_ago: 9000,
        read: true,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-junk",
        folder: "junk",
        conversation: "junk",
        from: None,
        subject: "You have won a prize",
        preview: "Click here to claim it.",
        minutes_ago: 600,
        read: false,
        flagged: false,
        attachments: false,
        high: false,
    },
    Seed {
        id: "d-atlas",
        folder: "atlas",
        conversation: "atlas",
        from: Some(3),
        subject: "Atlas milestone 3",
        preview: "Milestone 3 is done. Demo on Monday.",
        minutes_ago: 7000,
        read: false,
        flagged: false,
        attachments: false,
        high: false,
    },
];

fn body_for(id: &str) -> MailBody {
    let html = match id {
        "d-rollout-1" => "<p>Hi all,</p><p>Here is the plan for <b>Friday</b>:</p><ol><li>Freeze the branch at noon</li><li>Tag the release at three</li><li>Publish the notes</li></ol><p>The checklist is attached. The dashboard is at <a href=\"https://status.example.com/release/42\">status.example.com</a>.</p><p>Thanks,<br>Mara</p>".to_owned(),
        "d-digest" => "<table width=\"600\"><tr><td><h1>This week in product design</h1><img src=\"https://news.example.org/banner.png\" alt=\"Banner\" width=\"600\" height=\"200\"><p>Five essays on <i>calm interfaces</i>, a field guide to empty states, and more.</p><ul><li><a href=\"https://news.example.org/calm\">Calm interfaces</a></li><li><a href=\"https://news.example.org/empty\">Empty states</a></li></ul><p style=\"color:#888\">You get this because you subscribed. <a href=\"https://news.example.org/unsubscribe\">Unsubscribe</a></p></td></tr></table>".to_owned(),
        "d-travel" => "<p><img src=\"cid:northwind-logo@example\" alt=\"Northwind Travel\" width=\"168\" height=\"48\"></p><p>Dear Dana,</p><p>Your booking <b>NW-48213</b> is confirmed: flight on 14 January, hotel for three nights. Your tickets are attached.</p><p>Northwind Travel</p>".to_owned(),
        "d-budget" => "<p>Hi Dana,</p><p>Attached are the numbers for the first quarter. Please check the <b>travel</b> line, it is 12 % over plan.</p><blockquote>Last quarter we agreed to keep travel flat.</blockquote><p>Priya</p>".to_owned(),
        _ => {
            let seed = SEEDS.iter().find(|seed| seed.id == id);
            format!("<p>{}</p>", seed.map(|seed| seed.preview).unwrap_or_default())
        }
    };
    MailBody {
        html: true,
        content: html,
    }
}

/// Invented files of the demo messages that have some.
fn files_for(id: &str) -> Vec<MailAttachment> {
    let file = |name: &str, content_type: &str, size: usize| MailAttachment {
        id: format!("{id}/{name}"),
        name: name.to_owned(),
        content_type: content_type.to_owned(),
        size: size as u64,
        is_inline: false,
        content_id: None,
    };
    match id {
        "d-rollout-1" => vec![file("Release checklist.txt", "text/plain", CHECKLIST.len())],
        "d-budget" => vec![file("Q1 budget.csv", "text/csv", BUDGET.len())],
        "d-travel" => vec![
            MailAttachment {
                is_inline: true,
                content_id: Some("<northwind-logo@example>".into()),
                ..file("logo.png", "image/png", LOGO.len())
            },
            file("Tickets NW-48213.txt", "text/plain", TICKETS.len()),
        ],
        _ => vec![file("Notes.txt", "text/plain", NOTES.len())],
    }
}

const CHECKLIST: &str =
    "Release 42\n- Freeze the branch at noon\n- Tag the release at three\n- Publish the notes\n";
const BUDGET: &str = "line,plan,actual\ntravel,10000,11200\nsoftware,24000,23100\n";
const TICKETS: &str = "Booking NW-48213\nFlight: 14 January\nHotel: three nights\n";
const NOTES: &str = "Notes from an invented demo mailbox.\n";
const LOGO: &[u8] = include_bytes!("demo_logo.png");

/// The bytes of a demo file, by its id.
pub fn file_bytes(file_id: &str) -> Vec<u8> {
    match file_id.rsplit_once('/').map(|(_, name)| name) {
        Some("Release checklist.txt") => CHECKLIST.as_bytes().to_vec(),
        Some("Q1 budget.csv") => BUDGET.as_bytes().to_vec(),
        Some("logo.png") => LOGO.to_vec(),
        Some("Tickets NW-48213.txt") => TICKETS.as_bytes().to_vec(),
        _ => NOTES.as_bytes().to_vec(),
    }
}

fn to_message(seed: &Seed, now: DateTime<Utc>) -> MailMessage {
    let from = seed.from.map(person).unwrap_or_else(me);
    let to = if seed.from.is_none() {
        vec![person(0), person(1)]
    } else {
        vec![me()]
    };
    MailMessage {
        id: seed.id.into(),
        conversation_id: Some(format!("demo-conv-{}", seed.conversation)),
        folder_id: seed.folder.into(),
        subject: seed.subject.into(),
        preview: seed.preview.into(),
        from: Some(from),
        to,
        cc: if seed.id == "d-rollout-1" {
            vec![person(2), person(3)]
        } else {
            Vec::new()
        },
        received: now - Duration::minutes(seed.minutes_ago),
        is_read: seed.read,
        flagged: seed.flagged,
        has_attachments: seed.attachments,
        importance: if seed.high {
            Importance::High
        } else {
            Importance::Normal
        },
        is_draft: seed.folder == "drafts",
        web_link: None,
        reply_to: Vec::new(),
    }
}

/// A state the demo shows instead of a working connection, for screenshots:
/// `RUSTY_TEAMS_MAIL_DEMO_STATUS=offline` or `failed`. Only read with `--demo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoStatus {
    Offline,
    Failed,
}

pub fn status_shown() -> Option<DemoStatus> {
    match std::env::var("RUSTY_TEAMS_MAIL_DEMO_STATUS").ok()?.as_str() {
        "offline" => Some(DemoStatus::Offline),
        "failed" => Some(DemoStatus::Failed),
        _ => None,
    }
}

/// The demo as an account without the right to send: `RUSTY_TEAMS_MAIL_DEMO_SEND=off`.
pub fn sending_off() -> bool {
    std::env::var("RUSTY_TEAMS_MAIL_DEMO_SEND").is_ok_and(|value| value == "off")
}

/// Bulk demo mail, to measure Mail at scale: `RUSTY_TEAMS_MAIL_DEMO_BULK=10000`.
pub fn bulk() -> usize {
    std::env::var("RUSTY_TEAMS_MAIL_DEMO_BULK")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// The Inbox unread count of the demo mailbox with `bulk` more messages, for the rail badge
/// before Mail opens.
pub fn inbox_unread(bulk: usize) -> u32 {
    SEEDS
        .iter()
        .filter(|seed| seed.folder == "inbox" && !seed.read)
        .count() as u32
        + bulk.div_ceil(4) as u32
}

/// The demo mailbox: Outlook's folders, two of the user's own with a child, and mail in each.
/// `bulk` more messages go into the Inbox, for scrolling and search at scale.
pub fn seed(store: &MailStore, now: DateTime<Utc>, bulk: usize) -> Result<()> {
    let well_known = [
        (WellKnownFolder::Inbox, "inbox"),
        (WellKnownFolder::Drafts, "drafts"),
        (WellKnownFolder::Sent, "sent"),
        (WellKnownFolder::Archive, "archive"),
        (WellKnownFolder::Deleted, "deleted"),
        (WellKnownFolder::Junk, "junk"),
    ]
    .map(|(folder, id)| (folder, id.to_owned()));
    // The counts start at zero: adding the messages below counts them, as new mail does.
    let folders: Vec<MailFolder> = [
        ("inbox", "Inbox", "root"),
        ("drafts", "Drafts", "root"),
        ("sent", "Sent Items", "root"),
        ("archive", "Archive", "root"),
        ("deleted", "Deleted Items", "root"),
        ("junk", "Junk Email", "root"),
        ("projects", "Projects", "root"),
        ("receipts", "Receipts", "root"),
        ("atlas", "Atlas", "projects"),
    ]
    .iter()
    .map(|(id, name, parent)| folder(id, name, parent))
    .collect();
    store.replace_folders(&well_known, &folders)?;

    for folder in folders.iter().map(|folder| folder.id.as_str()) {
        let changes: Vec<MailChange> = SEEDS
            .iter()
            .filter(|seed| seed.folder == folder)
            .map(|seed| MailChange::Upsert(to_message(seed, now)))
            .collect();
        store.apply_changes(folder, &changes, None)?;
    }
    for seed in SEEDS {
        store.set_body(seed.id, &body_for(seed.id), now)?;
        if seed.attachments {
            store.set_message_files(seed.id, &files_for(seed.id), now)?;
        }
    }
    let bulk_messages: Vec<MailChange> = (0..bulk)
        .map(|index| {
            let sender = person(index);
            MailChange::Upsert(MailMessage {
                id: format!("d-bulk-{index:05}"),
                conversation_id: Some(format!("demo-bulk-{}", index / 3)),
                folder_id: "inbox".into(),
                subject: format!("Status update {}", index / 3),
                preview: format!("Numbers for week {} from {}.", index % 52 + 1, sender.name),
                from: Some(sender),
                to: vec![me()],
                cc: Vec::new(),
                received: now - Duration::minutes(10_000 + index as i64 * 7),
                is_read: index % 4 != 0,
                flagged: index % 17 == 0,
                has_attachments: index % 5 == 0,
                importance: Importance::Normal,
                is_draft: false,
                web_link: None,
                reply_to: Vec::new(),
            })
        })
        .collect();
    for chunk in bulk_messages.chunks(500) {
        store.apply_changes("inbox", chunk, None)?;
    }
    Ok(())
}

#[cfg(test)]
mod demo_tests {
    use super::*;

    #[test]
    fn the_demo_mailbox_fills_every_state() {
        let store = MailStore::open_in_memory().unwrap();
        let now = Utc::now();
        seed(&store, now, 0).unwrap();
        let folders = store.folders().unwrap();
        assert_eq!(folders.len(), 9);
        assert_eq!(
            folders
                .iter()
                .filter(|folder| folder.well_known.is_some())
                .count(),
            6
        );
        assert_eq!(
            folders
                .iter()
                .find(|folder| folder.name == "Atlas")
                .unwrap()
                .depth,
            1
        );
        let inbox = store.list("inbox", None, 50, false, true).unwrap();
        let rollout = inbox
            .iter()
            .find(|row| row.key == "demo-conv-rollout")
            .unwrap();
        assert_eq!(
            rollout.count, 2,
            "the Inbox lists its own messages of the thread"
        );
        assert!(rollout.flagged && rollout.has_attachments && rollout.high_importance);
        assert_eq!(
            store.conversation("demo-conv-rollout").unwrap().len(),
            3,
            "with the sent reply"
        );
        assert!(
            store
                .body("d-digest")
                .unwrap()
                .unwrap()
                .content
                .contains("<img")
        );
        assert!(
            store
                .list("receipts", None, 50, false, true)
                .unwrap()
                .is_empty(),
            "an empty folder"
        );
        assert_eq!(store.search("pineapple", 5).unwrap().len(), 0);
        assert_eq!(store.search("travel", 5).unwrap().len(), 2);
        assert_eq!(store.unread("inbox").unwrap(), inbox_unread(0));
    }

    #[test]
    fn the_badge_reads_a_saved_database_without_opening_it_for_writing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(crate::MAIL_DATABASE_FILE);
        assert_eq!(crate::cached_inbox_unread(&path).unwrap(), None);
        assert!(!path.exists(), "reading the count creates nothing");
        {
            let store = MailStore::open(&path).unwrap();
            seed(&store, Utc::now(), 0).unwrap();
        }
        assert_eq!(
            crate::cached_inbox_unread(&path).unwrap(),
            Some(inbox_unread(0))
        );
    }

    #[test]
    fn bulk_mail_lands_in_the_inbox() {
        let store = MailStore::open_in_memory().unwrap();
        seed(&store, Utc::now(), 1000).unwrap();
        assert_eq!(store.message_count("inbox").unwrap(), 1000 + 9);
    }
}
