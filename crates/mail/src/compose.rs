//! Replying and writing mail without the network: who a reply goes to, its subject, the HTML
//! that goes out, and what to ask before sending. Outlook's own draft (`createReply`) replaces
//! the recipients and subject when it arrives, unless the user changed them already.

use graph::{MailAddress, ReplyKind};

use crate::mail_store::MessageDetail;

/// What a compose starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComposeKind {
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl ComposeKind {
    pub fn reply_kind(self) -> Option<ReplyKind> {
        match self {
            ComposeKind::New => None,
            ComposeKind::Reply => Some(ReplyKind::Reply),
            ComposeKind::ReplyAll => Some(ReplyKind::ReplyAll),
            ComposeKind::Forward => Some(ReplyKind::Forward),
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            ComposeKind::New => "new",
            ComposeKind::Reply => "reply",
            ComposeKind::ReplyAll => "reply_all",
            ComposeKind::Forward => "forward",
        }
    }

    pub(crate) fn from_key(key: &str) -> ComposeKind {
        match key {
            "reply" => ComposeKind::Reply,
            "reply_all" => ComposeKind::ReplyAll,
            "forward" => ComposeKind::Forward,
            _ => ComposeKind::New,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipients {
    pub to: Vec<MailAddress>,
    pub cc: Vec<MailAddress>,
}

fn same_address(first: &str, second: &str) -> bool {
    first.trim().eq_ignore_ascii_case(second.trim())
}

fn is_me(address: &MailAddress, me: &[String]) -> bool {
    me.iter().any(|mine| same_address(mine, &address.address))
}

/// Adds `address` unless it is empty, mine, or already in one of `taken`.
fn push_unique(
    list: &mut Vec<MailAddress>,
    address: &MailAddress,
    me: &[String],
    taken: &[&[MailAddress]],
) {
    if address.address.trim().is_empty() || is_me(address, me) {
        return;
    }
    let seen = list
        .iter()
        .chain(taken.iter().flat_map(|other| other.iter()))
        .any(|known| same_address(&known.address, &address.address));
    if !seen {
        list.push(address.clone());
    }
}

/// Who a reply goes to, as Outlook answers it. `me` holds my addresses.
///
/// - Reply: the sender. Replying to my own sent mail goes to its recipients instead.
/// - Reply all: the sender and everyone in To on To, everyone in Cc on Cc; never me, nobody
///   twice.
/// - Forward and new mail: nobody yet.
pub fn reply_recipients(kind: ComposeKind, original: &MessageDetail, me: &[String]) -> Recipients {
    let mut recipients = Recipients::default();
    let from_me = is_me(&original.from, me);
    match kind {
        ComposeKind::New | ComposeKind::Forward => {}
        ComposeKind::Reply => {
            if from_me {
                for address in &original.to {
                    push_unique(&mut recipients.to, address, me, &[]);
                }
            } else {
                for address in answer_to(original) {
                    push_unique(&mut recipients.to, address, me, &[]);
                }
            }
        }
        ComposeKind::ReplyAll => {
            for address in answer_to(original) {
                push_unique(&mut recipients.to, address, me, &[]);
            }
            for address in &original.to {
                push_unique(&mut recipients.to, address, me, &[]);
            }
            for address in &original.cc {
                let to = recipients.to.clone();
                push_unique(&mut recipients.cc, address, me, &[&to]);
            }
        }
    }
    recipients
}

/// The sender's Reply-To when it names someone, else the sender, as Outlook answers.
fn answer_to(original: &MessageDetail) -> Vec<&MailAddress> {
    if original.reply_to.is_empty() {
        vec![&original.from]
    } else {
        original.reply_to.iter().collect()
    }
}

/// Prefixes Outlook and other mail apps put before a subject, compared without case.
const PREFIXES: [&str; 8] = ["re:", "fw:", "fwd:", "aw:", "wg:", "tr:", "sv:", "rv:"];

fn has_prefix(subject: &str, wanted: &[&str]) -> bool {
    let lower = subject.trim_start().to_lowercase();
    wanted.iter().any(|prefix| lower.starts_with(prefix))
}

/// The subject Outlook gives a reply (`RE:`) or forward (`FW:`), without stacking prefixes.
pub fn reply_subject(kind: ComposeKind, subject: &str) -> String {
    let subject = subject.trim();
    match kind {
        ComposeKind::New => subject.to_owned(),
        ComposeKind::Reply | ComposeKind::ReplyAll => {
            if has_prefix(subject, &PREFIXES[..1]) {
                subject.to_owned()
            } else {
                format!("RE: {subject}")
            }
        }
        ComposeKind::Forward => {
            if has_prefix(subject, &PREFIXES[1..3]) {
                subject.to_owned()
            } else {
                format!("FW: {subject}")
            }
        }
    }
}

/// The HTML that goes to Outlook: the user's text, the signature, then Outlook's quoted history
/// unchanged, even where the app shows it simplified.
pub fn outgoing_html(written: &str, signature: Option<&str>, quoted: Option<&str>) -> String {
    let mut html = String::from("<div>");
    html.push_str(written);
    if let Some(signature) = signature.map(str::trim).filter(|text| !text.is_empty()) {
        html.push_str("<p>-- <br>");
        html.push_str(&escape_lines(signature));
        html.push_str("</p>");
    }
    html.push_str("</div>");
    if let Some(quoted) = quoted {
        html.push_str(quoted);
    }
    html
}

/// Plain text as HTML: escaped, line breaks kept.
pub fn escape_lines(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            html.push_str("<br>");
        }
        for character in line.chars() {
            match character {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                '"' => html.push_str("&quot;"),
                _ => html.push(character),
            }
        }
    }
    html
}

/// What to ask before sending. `NoRecipient` stops the send; the others ask first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendWarning {
    NoRecipient,
    NoSubject,
    MissingAttachment,
}

/// Words that say a file comes with the mail, in the app's languages. Matched as whole-word
/// prefixes of the written text, never in the quoted history.
const ATTACHMENT_WORDS: [&str; 16] = [
    "attach",
    "enclosed",
    "anbei",
    "anhang",
    "angehängt",
    "pièce jointe",
    "ci-joint",
    "adjunt",
    "allegat",
    "bijlage",
    "załącz",
    "anexo",
    "ekte",
    "вклад",
    "添付",
    "附件",
];

pub fn mentions_attachment(written_text: &str) -> bool {
    let lower = written_text.to_lowercase();
    ATTACHMENT_WORDS.iter().any(|word| {
        lower.match_indices(word).any(|(at, _)| {
            // Latin words start a word; CJK words stand anywhere.
            !word.is_ascii()
                || at == 0
                || !lower[..at]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
        })
    })
}

pub fn send_warnings(
    recipients: usize,
    subject: &str,
    written_text: &str,
    attachments: usize,
) -> Vec<SendWarning> {
    let mut warnings = Vec::new();
    if recipients == 0 {
        warnings.push(SendWarning::NoRecipient);
    }
    if subject.trim().is_empty() {
        warnings.push(SendWarning::NoSubject);
    }
    if attachments == 0 && mentions_attachment(written_text) {
        warnings.push(SendWarning::MissingAttachment);
    }
    warnings
}

/// Splits typed recipients ("Ada <ada@example.com>; grace@example.com") into addresses.
/// Returns what did not read as an address too.
pub fn parse_typed_recipients(typed: &str) -> (Vec<MailAddress>, Vec<String>) {
    let mut found = Vec::new();
    let mut invalid = Vec::new();
    for part in typed.split([';', ',', '\n']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, address) = match (part.rfind('<'), part.rfind('>')) {
            (Some(open), Some(close)) if open < close => (
                part[..open].trim().trim_matches('"').to_owned(),
                part[open + 1..close].trim().to_owned(),
            ),
            _ => (String::new(), part.to_owned()),
        };
        if looks_like_address(&address) {
            found.push(MailAddress { name, address });
        } else {
            invalid.push(part.to_owned());
        }
    }
    (found, invalid)
}

pub fn looks_like_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !address
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | ',' | ';'))
}

#[cfg(test)]
mod compose_tests {
    use super::*;

    fn person(name: &str) -> MailAddress {
        MailAddress {
            name: name.into(),
            address: format!("{}@example.com", name.to_lowercase()),
        }
    }

    fn original(from: &str, to: &[&str], cc: &[&str]) -> MessageDetail {
        MessageDetail {
            id: "m1".into(),
            folder_id: "inbox".into(),
            conv_key: "c1".into(),
            subject: "Plan".into(),
            preview: String::new(),
            from: person(from),
            to: to.iter().map(|name| person(name)).collect(),
            cc: cc.iter().map(|name| person(name)).collect(),
            received: 0,
            is_read: true,
            flagged: false,
            has_attachments: false,
            high_importance: false,
            is_draft: false,
            web_link: None,
            reply_to: Vec::new(),
        }
    }

    fn names(list: &[MailAddress]) -> Vec<&str> {
        list.iter().map(|address| address.name.as_str()).collect()
    }

    const ME: &str = "dana@example.com";

    #[test]
    fn reply_goes_to_the_sender_only() {
        let message = original("Ada", &["Dana", "Grace"], &["Lin"]);
        let recipients = reply_recipients(ComposeKind::Reply, &message, &[ME.into()]);
        assert_eq!(names(&recipients.to), ["Ada"]);
        assert!(recipients.cc.is_empty());
    }

    #[test]
    fn answers_go_to_the_reply_to_address_when_the_sender_names_one() {
        let mut message = original("Ada", &["Grace", "List"], &[]);
        message.reply_to = vec![person("List")];
        let reply = reply_recipients(ComposeKind::Reply, &message, &[ME.into()]);
        assert_eq!(names(&reply.to), ["List"]);
        let all = reply_recipients(ComposeKind::ReplyAll, &message, &[ME.into()]);
        assert_eq!(names(&all.to), ["List", "Grace"]);
    }

    #[test]
    fn reply_all_leaves_me_out_and_nobody_twice() {
        let mut message = original("Ada", &["Dana", "Grace", "Ada"], &["Lin", "Grace", "Dana"]);
        // My address in another case is still me.
        message.cc.push(MailAddress {
            name: "Me again".into(),
            address: "DANA@example.com".into(),
        });
        let recipients = reply_recipients(ComposeKind::ReplyAll, &message, &[ME.into()]);
        assert_eq!(names(&recipients.to), ["Ada", "Grace"]);
        assert_eq!(names(&recipients.cc), ["Lin"]);
    }

    #[test]
    fn replying_to_my_own_mail_goes_to_its_recipients() {
        let message = original("Dana", &["Grace", "Lin"], &[]);
        let reply = reply_recipients(ComposeKind::Reply, &message, &[ME.into()]);
        assert_eq!(names(&reply.to), ["Grace", "Lin"]);
        let all = reply_recipients(ComposeKind::ReplyAll, &message, &[ME.into()]);
        assert_eq!(names(&all.to), ["Grace", "Lin"]);
    }

    #[test]
    fn forward_starts_with_nobody() {
        let message = original("Ada", &["Dana"], &["Lin"]);
        assert_eq!(
            reply_recipients(ComposeKind::Forward, &message, &[ME.into()]),
            Recipients::default()
        );
    }

    #[test]
    fn subjects_get_one_prefix() {
        assert_eq!(reply_subject(ComposeKind::Reply, "Plan"), "RE: Plan");
        assert_eq!(reply_subject(ComposeKind::ReplyAll, "Re: Plan"), "Re: Plan");
        assert_eq!(reply_subject(ComposeKind::Forward, "Plan"), "FW: Plan");
        assert_eq!(
            reply_subject(ComposeKind::Forward, "Fwd: Plan"),
            "Fwd: Plan"
        );
        assert_eq!(
            reply_subject(ComposeKind::Forward, "RE: Plan"),
            "FW: RE: Plan"
        );
    }

    #[test]
    fn the_quote_goes_out_unchanged_after_the_signature() {
        let quoted = "<hr><div id=\"x\"><table><tr><td>From: Ada</td></tr></table></div>";
        let html = outgoing_html("<p>Thanks</p>", Some("Dana <Demo>\nTeam"), Some(quoted));
        assert!(html.ends_with(quoted));
        assert!(html.contains("Dana &lt;Demo&gt;<br>Team"));
        assert!(html.starts_with("<div><p>Thanks</p>"));
    }

    #[test]
    fn warnings_before_sending() {
        assert_eq!(
            send_warnings(0, "", "see attached", 0),
            [
                SendWarning::NoRecipient,
                SendWarning::NoSubject,
                SendWarning::MissingAttachment
            ]
        );
        assert!(send_warnings(1, "Plan", "see attached", 1).is_empty());
        assert!(send_warnings(1, "Plan", "the reattachment of parts", 0).is_empty());
        assert_eq!(
            send_warnings(1, "Plan", "Anbei die Zahlen", 0),
            [SendWarning::MissingAttachment]
        );
    }

    #[test]
    fn typed_recipients_are_read_or_refused() {
        let (found, invalid) =
            parse_typed_recipients("Ada Example <ada@example.com>; grace@example.com, nobody");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Ada Example");
        assert_eq!(found[1].address, "grace@example.com");
        assert_eq!(invalid, ["nobody"]);
    }
}
