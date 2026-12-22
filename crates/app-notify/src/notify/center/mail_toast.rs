//! Fork only (docs/fork-mail.md): new mail as a toast. It follows the app's own rules (Do not
//! disturb, paused, the system's quiet hours) like any notification the app makes itself;
//! Mail's own setting decides before it gets here. A click opens Mail on the conversation.

use std::time::Instant;

use gpui_kit::*;

use super::NotificationCenter;
use state::mail_slot::{
    MAIL_TOAST_PREFIX, MailSwitchHit, NewMail, open_mail_from_switcher, take_new_mail,
};

impl NotificationCenter {
    pub(super) fn present_new_mail(&mut self, cx: &mut Context<Self>) {
        let arrivals = take_new_mail(cx);
        if arrivals.is_empty() {
            return;
        }
        let decision = self.own_feature_decision(cx);
        if !decision.toast {
            return;
        }
        let now = Instant::now();
        let mut sound = false;
        for (app, mail) in arrivals {
            let conversation = format!("{MAIL_TOAST_PREFIX}{}:{}", app.as_u64(), mail.conv_key);
            let id = self.stack.push_status_change(
                "",
                &mail.sender,
                &toast_text(&mail),
                &conversation,
                now,
            );
            if let Some(model) = self.stack.get_mut(id) {
                model.sender_id = None;
                model.time = crate::format::clock_label(&chrono::Local::now());
            }
            sound |= decision.sound && self.throttle.allow(&conversation, now);
        }
        if sound {
            self.play_notification_sound(cx);
        }
        self.sync_windows(cx);
    }

    /// A click on a mail toast opens Mail. `false` for any other toast.
    pub(super) fn activate_mail(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(target) = self
            .stack
            .get(id)
            .and_then(|toast| toast.conversation_id.strip_prefix(MAIL_TOAST_PREFIX))
            .map(str::to_owned)
        else {
            return false;
        };
        self.drop_toast(id, cx);
        let Some((app, conv_key)) = target.split_once(':') else {
            return true;
        };
        let Ok(app) = app.parse::<u64>() else {
            return true;
        };
        self.raise_main_window(cx);
        open_mail_from_switcher(
            EntityId::from(app),
            MailSwitchHit {
                conv_key: conv_key.to_owned(),
                sender: String::new(),
                subject: String::new(),
                snippet: String::new(),
                date: String::new(),
                folder: String::new(),
            },
            cx,
        );
        true
    }
}

fn toast_text(mail: &NewMail) -> String {
    match (mail.subject.trim(), mail.preview.trim()) {
        ("", preview) => preview.to_owned(),
        (subject, "") => subject.to_owned(),
        (subject, preview) => format!("{subject}\n{preview}"),
    }
}
