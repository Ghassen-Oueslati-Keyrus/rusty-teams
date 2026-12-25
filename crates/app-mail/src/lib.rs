//! Fork only (docs/fork-mail.md): the Mail page. Folders, the message list and the reading
//! pane, drawn natively from the state in `app-mail-state`.

pub mod views;

use app_base::theme;
use app_widgets::i18n;
use state::{app_state, data};

/// For the shell: where an account's mail database lives, to read the rail badge early.
pub use app_mail_state::{MailState, mail_database_path, switcher_search};
