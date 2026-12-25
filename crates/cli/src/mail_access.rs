//! `teams-probe mail-access`: whether the Teams web client's tokens reach Outlook mail.
//! Fork only: see `docs/fork-mail.md`.
//!
//! Read-only. It reads the Inbox unread count with `Mail.ReadWrite` and asks for a `Mail.Send`
//! token without sending anything. It prints only granted or not, the HTTP status and Graph's
//! error code: never a token, an address, a subject or the count.

use graph::{Graph, MAIL_SCOPE, MAIL_SEND_SCOPE};
use session::{App, Scope};

use crate::BoxedResult;

#[derive(Debug, PartialEq, Eq)]
enum Access {
    Granted,
    NotGranted,
    /// Neither proven nor refused: no browser, a sign-in, the network.
    Unknown(&'static str),
}

impl std::fmt::Display for Access {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Access::Granted => formatter.write_str("granted"),
            Access::NotGranted => formatter.write_str("not granted"),
            Access::Unknown(reason) => write!(formatter, "unknown ({reason})"),
        }
    }
}

pub async fn check(graph: &Graph) -> BoxedResult<()> {
    let read = graph.inbox_unread_count().await;
    let (access, status, code) = match &read {
        Ok(_count) => (Access::Granted, Some(200), None),
        Err(graph::Error::Session(error)) => classify(error),
        Err(_) => (Access::Unknown("unexpected answer"), Some(200), None),
    };
    report(
        MAIL_SCOPE,
        "GET inbox unreadItemCount",
        &access,
        status,
        code,
    );

    let send = graph
        .session()
        .access_token(App::Teams, &Scope::graph(MAIL_SEND_SCOPE), false)
        .await;
    let (access, status, code) = match &send {
        Ok(_token) => (Access::Granted, None, None),
        Err(error) => classify(error),
    };
    report(
        MAIL_SEND_SCOPE,
        "token only, nothing sent",
        &access,
        status,
        code,
    );
    Ok(())
}

fn report(
    scope: &str,
    how: &str,
    access: &Access,
    status: Option<u16>,
    code: Option<&'static str>,
) {
    let access = access.to_string();
    let status = status.map_or_else(|| "-".to_owned(), |status| status.to_string());
    let code = code.unwrap_or("-");
    println!("{scope:<15} {access:<12} HTTP {status:<4} code {code:<32} ({how})");
}

/// Graph error codes worth telling apart. Anything else prints as `other`, so the output never
/// carries text from the answer.
const KNOWN_CODES: [&str; 8] = [
    "ErrorAccessDenied",
    "Authorization_RequestDenied",
    "InvalidAuthenticationToken",
    "MailboxNotEnabledForRESTAPI",
    "MailboxNotSupportedForRESTAPI",
    "ResourceNotFound",
    "ErrorItemNotFound",
    "ErrorInvalidUser",
];

fn classify(error: &session::Error) -> (Access, Option<u16>, Option<&'static str>) {
    match error {
        session::Error::Api { status, body, .. } => {
            let code = body
                .pointer("/error/code")
                .and_then(|code| code.as_str())
                .map(|code| {
                    KNOWN_CODES
                        .iter()
                        .find(|known| known.eq_ignore_ascii_case(code))
                        .copied()
                        .unwrap_or("other")
                });
            let access = match *status {
                401 | 403 => Access::NotGranted,
                429 | 500..=599 => Access::Unknown("Graph busy or failing, run again"),
                _ => Access::Unknown("see HTTP status"),
            };
            (access, Some(*status), code)
        }
        // The page script reports a scope missing from the token as LoginRequired.
        session::Error::NoFreshToken { detail, .. } | session::Error::LoginRequired(detail)
            if detail.contains("is not granted") =>
        {
            (Access::NotGranted, None, Some("scope missing from token"))
        }
        session::Error::NoFreshToken { .. } => {
            (Access::Unknown("no token, sign in again"), None, None)
        }
        session::Error::LoginRequired(_) => (Access::Unknown("sign-in required"), None, None),
        session::Error::NoBrowser { .. } | session::Error::NoAppTab => (
            Access::Unknown("no signed-in Teams tab on the debug port"),
            None,
            None,
        ),
        session::Error::Cdp(_) | session::Error::WriteInterrupted(_) => {
            (Access::Unknown("browser connection failed"), None, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_refused_scope_is_not_granted_and_hides_the_answer_text() {
        let error = session::Error::api(
            403,
            "https://graph.microsoft.com/v1.0/me/mailFolders/inbox",
            json!({ "error": { "code": "ErrorAccessDenied", "message": "someone@example.com" } }),
        );
        assert_eq!(
            classify(&error),
            (Access::NotGranted, Some(403), Some("ErrorAccessDenied"))
        );
        let other = session::Error::api(404, "u", json!({ "error": { "code": "x@y" } }));
        assert_eq!(classify(&other).2, Some("other"));
    }

    #[test]
    fn a_token_without_the_scope_is_not_granted() {
        let error = session::Error::NoFreshToken {
            scope: "https://graph.microsoft.com/Mail.Send".into(),
            detail: ": the app is not granted Mail.Send".into(),
        };
        assert_eq!(classify(&error).0, Access::NotGranted);
        let from_page = session::Error::LoginRequired(
            "Teams app is not granted https://graph.microsoft.com/Mail.Send".into(),
        );
        assert_eq!(classify(&from_page).0, Access::NotGranted);
        let signed_out = session::Error::LoginRequired("sign in in the browser window".into());
        assert_eq!(classify(&signed_out).0, Access::Unknown("sign-in required"));
    }
}
