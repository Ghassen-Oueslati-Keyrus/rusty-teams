//! Outlook mail through Graph (`/me/mailFolders`, `/me/messages`). Fork only: see
//! `docs/fork-mail.md`.
//!
//! The app asks for exactly `Mail.ReadWrite` and `Mail.Send`: `fetch.js` matches scope names
//! literally, so `Mail.Read` is refused even where `Mail.ReadWrite` is granted.

use serde_json::Value;
use session::Scope;

use crate::client::Graph;
use crate::error::{Error, Result};
use crate::urls;

pub const MAIL_SCOPE: &str = "Mail.ReadWrite";
pub const MAIL_SEND_SCOPE: &str = "Mail.Send";

impl Graph {
    /// Unread messages in the Inbox (`/me/mailFolders/inbox?$select=unreadItemCount`).
    pub async fn inbox_unread_count(&self) -> Result<u64> {
        let url = format!("{}?$select=unreadItemCount", urls::mail_folder("inbox"));
        let body = self.get(&url, &Scope::graph(MAIL_SCOPE)).await?;
        parse_unread_count(&body)
            .ok_or_else(|| Error::from(session::Error::api(200, &url, Value::Null)))
    }
}

fn parse_unread_count(body: &Value) -> Option<u64> {
    body.get("unreadItemCount")?.as_u64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_unread_count() {
        let body = serde_json::json!({ "unreadItemCount": 7 });
        assert_eq!(parse_unread_count(&body), Some(7));
        assert_eq!(parse_unread_count(&serde_json::json!({})), None);
    }

    #[test]
    fn the_inbox_folder_url_is_on_graph_v1() {
        assert_eq!(
            urls::mail_folder("inbox"),
            "https://graph.microsoft.com/v1.0/me/mailFolders/inbox"
        );
    }
}
