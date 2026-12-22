//! The mail editor: recipients with suggestions, subject, formatted text on the composer's own
//! model (`teams_core::Draft`), spelling, files by button, paste and drag, and the questions
//! before sending. Every change goes to the Mail state at once; it saves on its own.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use app_mail_state::compose::OutlookCopy;
use app_mail_state::{MailState, PreparedBody, body};
use app_ui_kit::draft_style::draft_style;
use app_ui_kit::render::hooks::open_link;
use app_ui_kit::render::render_blocks;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Input, InputEvent, InputState, RangeDecorationCollection, TextDecoration,
    TextDecorationCollection, Textarea, TextareaMode, TextareaState,
};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use graph::MailAddress;
use mail::DraftState;
use mail::compose::{ComposeKind, SendWarning, parse_typed_recipients};
use teams_core::{Draft, DraftLine, LineKind, MarkKind, TypingStyle};

use crate::i18n::tr;
use crate::theme;

const SUGGEST_DELAY: Duration = Duration::from_millis(150);
const SPELL_DELAY: Duration = Duration::from_millis(250);
/// Outlook on the web keeps drafts here; Send is not offered without `Mail.Send`.
const OUTLOOK_DRAFTS: &str = "https://outlook.office.com/mail/drafts";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    To,
    Cc,
    Bcc,
}

struct RecipientField {
    input: Entity<InputState>,
    suggestions: Vec<MailAddress>,
    highlighted: usize,
    search: Option<Task<()>>,
}

pub struct MailCompose {
    mail: Entity<MailState>,
    local_id: String,
    generation: u64,
    to: RecipientField,
    cc: RecipientField,
    bcc: RecipientField,
    show_cc: bool,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    decorations: (
        TextDecorationCollection<TextareaMode>,
        RangeDecorationCollection<TextareaMode>,
    ),
    spelling: TextDecorationCollection<TextareaMode>,
    spell_task: Option<Task<()>>,
    draft: Draft,
    previous: String,
    pending_style: Option<TypingStyle>,
    quoted: Option<Arc<PreparedBody>>,
    quoted_open: bool,
    quoted_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl MailCompose {
    pub fn new(mail: Entity<MailState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field =
            |placeholder: String, window: &mut Window, cx: &mut Context<Self>| RecipientField {
                input: cx.new(|cx| InputState::new(window, cx).placeholder(placeholder)),
                suggestions: Vec::new(),
                highlighted: 0,
                search: None,
            };
        let to = field(tr("mail.compose.to_placeholder"), window, cx);
        let cc = field(String::new(), window, cx);
        let bcc = field(String::new(), window, cx);
        let subject =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("mail.compose.subject")));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 30)
                .placeholder(tr("mail.compose.body_placeholder"))
        });
        let decorations = body.update(cx, |state, cx| {
            (
                state.create_decorations_collection(Vec::new(), cx),
                state.create_range_decorations_collection(Vec::new(), cx),
            )
        });
        let spelling = body.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&body, window, Self::on_body_event),
            cx.subscribe_in(&subject, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    this.mail.update(cx, |mail, cx| {
                        mail.edit_compose(false, |draft| draft.subject = value, cx)
                    });
                }
            }),
            cx.observe_in(&mail, window, |this, _, window, cx| {
                this.follow_state(window, cx)
            }),
        ];
        for which in [Field::To, Field::Cc, Field::Bcc] {
            let input = match which {
                Field::To => to.input.clone(),
                Field::Cc => cc.input.clone(),
                Field::Bcc => bcc.input.clone(),
            };
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event, window, cx| this.on_recipient_event(which, event, window, cx),
            ));
        }
        let mut editor = MailCompose {
            mail,
            local_id: String::new(),
            generation: 0,
            to,
            cc,
            bcc,
            show_cc: false,
            subject,
            body,
            decorations,
            spelling,
            spell_task: None,
            draft: Draft::default(),
            previous: String::new(),
            pending_style: None,
            quoted: None,
            quoted_open: false,
            quoted_task: None,
            _subscriptions: subscriptions,
        };
        editor.load(window, cx);
        editor
    }

    /// Takes the open draft from the Mail state into the fields.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compose) = self.mail.read(cx).compose() else {
            return;
        };
        let draft = compose.draft.clone();
        self.local_id = draft.local_id.clone();
        self.generation = compose.generation;
        self.show_cc = !draft.cc.is_empty() || !draft.bcc.is_empty();
        let lines: Vec<DraftLine> = serde_json::from_str(&draft.body_lines).unwrap_or_default();
        self.draft = if lines.is_empty() {
            Draft::plain(&draft.body_text)
        } else {
            Draft::from_lines(&lines)
        };
        let text = self.draft.text().to_owned();
        self.previous = text.clone();
        self.body.update(cx, |state, cx| {
            state.set_value(text, window, cx);
        });
        self.subject.update(cx, |state, cx| {
            state.set_value(draft.subject.clone(), window, cx)
        });
        self.refresh_style(cx);
        self.schedule_spelling(cx);
    }

    /// The Mail state changed: Outlook's recipients and subject replace the fields' once.
    fn follow_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((local_id, generation, subject, copies, has_quote)) =
            self.mail.read(cx).compose().map(|compose| {
                let draft = &compose.draft;
                (
                    draft.local_id.clone(),
                    compose.generation,
                    draft.subject.clone(),
                    !draft.cc.is_empty() || !draft.bcc.is_empty(),
                    draft.quoted_html.is_some(),
                )
            })
        else {
            return;
        };
        if local_id != self.local_id {
            // Another draft opened: the view is made again by its owner.
            return;
        }
        if generation != self.generation {
            self.generation = generation;
            self.show_cc |= copies;
            self.subject
                .update(cx, |state, cx| state.set_value(subject, window, cx));
        }
        if has_quote && self.quoted.is_none() && self.quoted_open {
            self.prepare_quote(cx);
        }
        cx.notify();
    }

    pub fn focus_body(&self, window: &mut Window, cx: &mut Context<Self>) {
        let to_empty = self
            .mail
            .read(cx)
            .compose()
            .is_some_and(|compose| compose.draft.to.is_empty());
        if to_empty {
            self.to
                .input
                .update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.body.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    // ---- the body ----

    fn on_body_event(
        &mut self,
        _: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.body_changed(window, cx),
            // Ctrl+Enter: the text area has put a line break in first; it goes again.
            InputEvent::PressEnter {
                secondary: true, ..
            } => {
                let (value, cursor) = {
                    let state = self.body.read(cx);
                    (state.value().to_string(), state.cursor())
                };
                if cursor > 0 && value[..cursor].ends_with('\n') {
                    let mut value = value;
                    value.remove(cursor - 1);
                    self.body
                        .update(cx, |state, cx| state.set_value(value, window, cx));
                    self.body_changed(window, cx);
                }
                self.send(false, cx);
            }
            _ => {}
        }
    }

    fn body_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (value, cursor) = {
            let state = self.body.read(cx);
            (state.value().to_string(), state.cursor())
        };
        self.previous = value.clone();
        if value != self.draft.text() {
            let typing = self.pending_style.take();
            let cursor = self.draft.apply_edit(&value, cursor, typing.as_ref());
            let edits = self.draft.take_edits();
            if !edits.is_empty() {
                self.body.update(cx, |state, cx| {
                    state.apply_edits(&edits, window, cx);
                    state.set_selected_range(cursor..cursor, cx);
                });
            }
            // Markdown typed as in chats (`**bold**`, `- list`) and links.
            let before = self.draft.clone();
            let converted = self
                .draft
                .convert_typed(cursor)
                .map(|(at, _)| at)
                .or_else(|| {
                    self.draft.take_edits();
                    self.draft.autolink_typed(cursor).then_some(cursor)
                });
            if let Some(at) = converted {
                let edits = self.draft.take_edits();
                if !edits.is_empty() || before != self.draft {
                    self.body.update(cx, |state, cx| {
                        state.apply_edits(&edits, window, cx);
                        state.set_selected_range(at..at, cx);
                    });
                }
            }
        }
        self.refresh_style(cx);
        self.schedule_spelling(cx);
        self.store_body(cx);
    }

    fn store_body(&mut self, cx: &mut Context<Self>) {
        let lines = serde_json::to_string(&self.draft.to_lines()).unwrap_or_default();
        let html = self.draft.to_html();
        let text = self.draft.plain_text();
        self.mail.update(cx, |mail, cx| {
            mail.edit_compose(
                false,
                |draft| {
                    draft.body_lines = lines;
                    draft.body_html = html;
                    draft.body_text = text;
                },
                cx,
            )
        });
    }

    fn refresh_style(&mut self, cx: &mut Context<Self>) {
        let style = draft_style(&self.draft, cx.theme().mono_font_family.clone());
        let (text, ranges) = &self.decorations;
        text.set(style.text, cx);
        ranges.set(style.ranges, cx);
        self.body.update(cx, |state, cx| {
            state.set_line_indents(style.indents, cx);
            state.set_line_labels(style.labels, theme::text_faint(), cx);
            state.set_hanging_indents(style.markers, cx);
        });
    }

    fn selection(&self, cx: &App) -> Range<usize> {
        self.body.read(cx).selected_range()
    }

    fn toggle_mark(&mut self, kind: MarkKind, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection(cx);
        if selection.is_empty() {
            let at = selection.start;
            let mut pending = self
                .pending_style
                .take()
                .filter(|pending| pending.at == at)
                .unwrap_or(TypingStyle {
                    at,
                    ..TypingStyle::default()
                });
            pending.toggle(kind, &self.draft.style_at(at));
            self.pending_style = (!pending.is_empty()).then_some(pending);
        } else {
            self.draft.toggle(selection, kind);
            self.draft.take_edits();
            self.refresh_style(cx);
            self.store_body(cx);
        }
        self.body.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn toggle_list(&mut self, ordered: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection(cx);
        self.draft
            .toggle_lines(selection.clone(), LineKind::list_item(ordered, 0, false));
        let edits = self.draft.take_edits();
        let end = teams_core::map_offset(&edits, selection.end);
        self.body.update(cx, |state, cx| {
            state.apply_edits(&edits, window, cx);
            state.set_selected_range(end..end, cx);
            state.focus(window, cx);
        });
        self.previous = self.draft.text().to_owned();
        self.refresh_style(cx);
        self.store_body(cx);
    }

    fn schedule_spelling(&mut self, cx: &mut Context<Self>) {
        let (enabled, speller, own_words) = {
            let Some(app) = self.mail.read(cx).app() else {
                return;
            };
            let spellcheck = &app.read(cx).spellcheck;
            (
                spellcheck.enabled,
                spellcheck.speller.clone(),
                spellcheck.own_words.clone(),
            )
        };
        if !enabled {
            self.spelling.set(Vec::new(), cx);
            return;
        }
        let Some(speller) = speller else {
            if let Some(app) = self.mail.read(cx).app() {
                app.update(cx, |state, cx| state.ensure_speller(cx));
            }
            return;
        };
        let text = self.draft.text().to_owned();
        let skip: Vec<Range<usize>> = self
            .draft
            .marks()
            .iter()
            .filter(|mark| matches!(mark.kind, MarkKind::Code | MarkKind::Link(_)))
            .map(|mark| mark.range.clone())
            .collect();
        self.spell_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPELL_DELAY).await;
            let checked = text.clone();
            let found = cx
                .background_spawn(async move {
                    speller
                        .misspelled(&text, &own_words)
                        .into_iter()
                        .filter(|range| {
                            !skip
                                .iter()
                                .any(|other| range.start < other.end && other.start < range.end)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                if this.draft.text() != checked {
                    return;
                }
                let style = HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(theme::red()),
                        wavy: true,
                    }),
                    ..Default::default()
                };
                this.spelling.set(
                    found
                        .into_iter()
                        .map(|range| TextDecoration::new(range, style))
                        .collect(),
                    cx,
                );
            })
            .ok();
        }));
    }

    // ---- recipients ----

    fn field(&mut self, which: Field) -> &mut RecipientField {
        match which {
            Field::To => &mut self.to,
            Field::Cc => &mut self.cc,
            Field::Bcc => &mut self.bcc,
        }
    }

    fn on_recipient_event(
        &mut self,
        which: Field,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let value = self.field(which).input.read(cx).value().to_string();
                if value.contains([';', ',']) {
                    self.commit_typed(which, window, cx);
                    return;
                }
                self.suggest(which, value, cx);
            }
            InputEvent::PressEnter { .. } => {
                let field = self.field(which);
                if let Some(picked) = field.suggestions.get(field.highlighted).cloned() {
                    self.add_recipient(which, picked, window, cx);
                } else {
                    self.commit_typed(which, window, cx);
                }
            }
            InputEvent::Blur => {
                self.commit_typed(which, window, cx);
                self.field(which).suggestions.clear();
                cx.notify();
            }
            InputEvent::Focus => {}
        }
    }

    fn suggest(&mut self, which: Field, query: String, cx: &mut Context<Self>) {
        let field = self.field(which);
        field.highlighted = 0;
        if query.trim().is_empty() {
            field.suggestions.clear();
            field.search = None;
            cx.notify();
            return;
        }
        let mail = self.mail.clone();
        self.field(which).search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SUGGEST_DELAY).await;
            let found = mail
                .update(cx, |mail, cx| mail.suggest_recipients(query, cx))
                .await;
            this.update(cx, |this, cx| {
                let chosen = this.chosen(cx);
                let field = this.field(which);
                field.suggestions = found
                    .into_iter()
                    .filter(|person| {
                        !chosen
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(&person.address))
                    })
                    .collect();
                field.highlighted = 0;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Every address already on the draft.
    fn chosen(&self, cx: &App) -> Vec<String> {
        self.mail
            .read(cx)
            .compose()
            .map(|compose| {
                let draft = &compose.draft;
                draft
                    .to
                    .iter()
                    .chain(&draft.cc)
                    .chain(&draft.bcc)
                    .map(|address| address.address.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn commit_typed(&mut self, which: Field, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.field(which).input.read(cx).value().to_string();
        if value.trim().is_empty() {
            return;
        }
        let (found, invalid) = parse_typed_recipients(&value);
        let rest = invalid.join("; ");
        let input = self.field(which).input.clone();
        input.update(cx, |state, cx| state.set_value(rest, window, cx));
        for address in found {
            self.add_recipient(which, address, window, cx);
        }
    }

    fn add_recipient(
        &mut self,
        which: Field,
        address: MailAddress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.field(which);
        field.suggestions.clear();
        field.search = None;
        let input = field.input.clone();
        if !self
            .chosen(cx)
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&address.address))
        {
            self.mail.update(cx, |mail, cx| {
                mail.edit_compose(
                    true,
                    |draft| match which {
                        Field::To => draft.to.push(address),
                        Field::Cc => draft.cc.push(address),
                        Field::Bcc => draft.bcc.push(address),
                    },
                    cx,
                )
            });
        }
        input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn remove_recipient(&mut self, which: Field, index: usize, cx: &mut Context<Self>) {
        self.mail.update(cx, |mail, cx| {
            mail.edit_compose(
                true,
                |draft| {
                    let list = match which {
                        Field::To => &mut draft.to,
                        Field::Cc => &mut draft.cc,
                        Field::Bcc => &mut draft.bcc,
                    };
                    if index < list.len() {
                        list.remove(index);
                    }
                },
                cx,
            )
        });
    }

    // ---- files ----

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                this.update(cx, |this, cx| this.attach_paths(paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Reads files off the UI thread, then adds them to the draft.
    fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mail = self.mail.clone();
        let reading = cx.background_spawn(async move {
            paths
                .into_iter()
                .filter(|path| path.is_file())
                .filter_map(|path| {
                    let name = path.file_name()?.to_string_lossy().into_owned();
                    let bytes = std::fs::read(&path).ok()?;
                    Some((name.clone(), content_type(&name).to_owned(), bytes))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |_, cx| {
            let files = reading.await;
            mail.update(cx, |mail, cx| mail.attach_files(files, cx));
        })
        .detach();
    }

    /// Files and pictures pasted become attachments; text pastes as text.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut picture = None;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) if !paths.paths().is_empty() => {
                    self.attach_paths(paths.paths().to_vec(), cx);
                    return true;
                }
                ClipboardEntry::Image(image) if picture.is_none() => picture = Some(image.clone()),
                _ => {}
            }
        }
        let has_text = item.text().is_some_and(|text| !text.trim().is_empty());
        match picture.filter(|_| !has_text) {
            Some(image) => {
                let extension = match image.format {
                    ImageFormat::Jpeg => "jpg",
                    ImageFormat::Gif => "gif",
                    ImageFormat::Webp => "webp",
                    ImageFormat::Bmp => "bmp",
                    _ => "png",
                };
                let name = format!("{}.{extension}", tr("mail.compose.pasted_picture"));
                let kind = content_type(&name).to_owned();
                let bytes = image.bytes.clone();
                self.mail.update(cx, |mail, cx| {
                    mail.attach_files(vec![(name, kind, bytes)], cx)
                });
                true
            }
            None => false,
        }
    }

    // ---- the quote ----

    fn toggle_quote(&mut self, cx: &mut Context<Self>) {
        self.quoted_open = !self.quoted_open;
        if self.quoted_open && self.quoted.is_none() {
            self.prepare_quote(cx);
        }
        cx.notify();
    }

    fn prepare_quote(&mut self, cx: &mut Context<Self>) {
        let Some(html) = self
            .mail
            .read(cx)
            .compose()
            .and_then(|compose| compose.draft.quoted_html.clone())
        else {
            return;
        };
        let preparing = cx.background_spawn(async move {
            Arc::new(body::prepare(&graph::MailBody {
                html: true,
                content: html,
            }))
        });
        self.quoted_task = Some(cx.spawn(async move |this, cx| {
            let prepared = preparing.await;
            this.update(cx, |this, cx| {
                this.quoted = Some(prepared);
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- keys ----

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        let command = modifiers.control || modifiers.platform;
        match keystroke.key.as_str() {
            "enter" if command => {
                cx.stop_propagation();
                self.send(false, cx);
            }
            "b" if command && !modifiers.shift => {
                cx.stop_propagation();
                self.toggle_mark(MarkKind::Bold, window, cx);
            }
            "i" if command && !modifiers.shift => {
                cx.stop_propagation();
                self.toggle_mark(MarkKind::Italic, window, cx);
            }
            "u" if command && !modifiers.shift => {
                cx.stop_propagation();
                self.toggle_mark(MarkKind::Underline, window, cx);
            }
            "up" | "down" => {
                let down = keystroke.key == "down";
                for which in [Field::To, Field::Cc, Field::Bcc] {
                    let field = self.field(which);
                    if !field.suggestions.is_empty()
                        && field.input.focus_handle(cx).is_focused(window)
                    {
                        let count = field.suggestions.len();
                        field.highlighted = if down {
                            (field.highlighted + 1) % count
                        } else {
                            (field.highlighted + count - 1) % count
                        };
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }
            "backspace" => {
                for which in [Field::To, Field::Cc, Field::Bcc] {
                    let field = self.field(which);
                    if field.input.focus_handle(cx).is_focused(window)
                        && field.input.read(cx).value().is_empty()
                    {
                        let count = self
                            .mail
                            .read(cx)
                            .compose()
                            .map_or(0, |compose| match which {
                                Field::To => compose.draft.to.len(),
                                Field::Cc => compose.draft.cc.len(),
                                Field::Bcc => compose.draft.bcc.len(),
                            });
                        if count > 0 {
                            self.remove_recipient(which, count - 1, cx);
                            cx.stop_propagation();
                        }
                    }
                }
            }
            "escape" => {
                let open = [Field::To, Field::Cc, Field::Bcc]
                    .into_iter()
                    .find(|which| !self.field(*which).suggestions.is_empty());
                cx.stop_propagation();
                match open {
                    Some(which) => {
                        self.field(which).suggestions.clear();
                        cx.notify();
                    }
                    // Closes the editor; the draft stays.
                    None => self.mail.update(cx, |mail, cx| mail.close_compose(cx)),
                }
            }
            _ => {}
        }
    }

    fn send(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        self.store_body(cx);
        self.mail
            .update(cx, |mail, cx| mail.send_compose(confirmed, cx));
    }
}

/// The type a file goes to Outlook with, from its name.
fn content_type(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        "json" => "application/json",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

pub(crate) fn file_size(bytes: u64) -> String {
    match bytes {
        0..1_024 => format!("{bytes} B"),
        1_024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1_024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

fn warning_text(warning: SendWarning) -> String {
    match warning {
        SendWarning::NoRecipient => tr("mail.compose.no_recipient"),
        SendWarning::NoSubject => tr("mail.compose.no_subject"),
        SendWarning::MissingAttachment => tr("mail.compose.no_attachment"),
    }
}

impl Render for MailCompose {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mail = self.mail.clone();
        let state = self.mail.read(cx);
        let is_demo = state.is_demo();
        let Some(compose) = state.compose() else {
            return div().into_any_element();
        };
        let draft = &compose.draft;
        let can_send = state.can_send();
        let popped = compose.popped;
        let outlook = compose.outlook;
        let warnings = compose.warnings.clone();
        let refused = compose.refused_file.clone();
        let unknown = draft.state == DraftState::Unknown;
        let signature = state.signature().trim().to_owned();
        let has_quote = draft.quoted_html.is_some();
        let kind = draft.kind;
        let lists = [
            (Field::To, draft.to.clone()),
            (Field::Cc, draft.cc.clone()),
            (Field::Bcc, draft.bcc.clone()),
        ];
        let files = draft.files.clone();

        let title = match kind {
            ComposeKind::New => tr("mail.compose.new"),
            ComposeKind::Reply => tr("mail.compose.reply"),
            ComposeKind::ReplyAll => tr("mail.compose.reply_all"),
            ComposeKind::Forward => tr("mail.compose.forward"),
        };
        let status = match outlook {
            OutlookCopy::None => tr("mail.compose.saved_here"),
            OutlookCopy::Saving => tr("mail.compose.saving"),
            OutlookCopy::Saved => tr("mail.compose.saved_outlook"),
            OutlookCopy::Behind => tr("mail.compose.not_saved_outlook"),
        };

        let header = h_flex()
            .gap(px(6.))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_strong())
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(if outlook == OutlookCopy::Behind {
                        theme::amber()
                    } else {
                        theme::text_faint()
                    })
                    .child(status),
            )
            .child(
                Button::new("mail-compose-pop")
                    .small()
                    .ghost()
                    .icon(if popped {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    })
                    .tooltip(tr(if popped {
                        "mail.compose.pop_in"
                    } else {
                        "mail.compose.pop_out"
                    }))
                    .on_click({
                        let mail = mail.clone();
                        move |_, _, cx| {
                            mail.update(cx, |mail, cx| mail.set_compose_popped(!popped, cx))
                        }
                    }),
            )
            .child(
                Button::new("mail-compose-close")
                    .small()
                    .ghost()
                    .icon(IconName::X)
                    .tooltip(tr("mail.compose.close"))
                    .on_click({
                        let mail = mail.clone();
                        move |_, _, cx| mail.update(cx, |mail, cx| mail.close_compose(cx))
                    }),
            );

        let mut fields = v_flex().gap(px(2.));
        for (which, list) in lists {
            if which != Field::To && !self.show_cc {
                continue;
            }
            fields = fields.child(self.recipient_row(which, list, cx));
        }
        let cc_toggle = (!self.show_cc).then(|| {
            h_flex().child(
                Button::new("mail-compose-cc")
                    .small()
                    .ghost()
                    .label(tr("mail.compose.cc_bcc"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_cc = true;
                        cx.notify();
                    })),
            )
        });

        let subject_row = h_flex()
            .gap(px(8.))
            .items_center()
            .child(field_label(tr("mail.compose.subject")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.subject).appearance(false).small()),
            );

        let format_button = |id: &'static str, glyph: IconName, tip: &str| {
            Button::new(id).small().ghost().icon(glyph).tooltip(tr(tip))
        };
        let toolbar = h_flex()
            .gap(px(2.))
            .items_center()
            .child(
                format_button("mail-compose-bold", IconName::Bold, "mail.compose.bold").on_click(
                    cx.listener(|this, _, window, cx| this.toggle_mark(MarkKind::Bold, window, cx)),
                ),
            )
            .child(
                format_button(
                    "mail-compose-italic",
                    IconName::Italic,
                    "mail.compose.italic",
                )
                .on_click(
                    cx.listener(|this, _, window, cx| {
                        this.toggle_mark(MarkKind::Italic, window, cx)
                    }),
                ),
            )
            .child(
                format_button(
                    "mail-compose-underline",
                    IconName::Underline,
                    "mail.compose.underline",
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_mark(MarkKind::Underline, window, cx)
                })),
            )
            .child(
                format_button(
                    "mail-compose-bullets",
                    IconName::List,
                    "mail.compose.bullets",
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_list(false, window, cx))),
            )
            .child(
                format_button(
                    "mail-compose-numbers",
                    IconName::ListOrdered,
                    "mail.compose.numbers",
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_list(true, window, cx))),
            )
            .child(
                format_button(
                    "mail-compose-attach",
                    IconName::Paperclip,
                    "mail.compose.attach",
                )
                .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
            );

        let editor = cx.weak_entity();
        let body = div()
            .debug_selector(|| "mail/compose/body".into())
            .min_h(px(120.))
            .text_size(px(14.))
            .child(
                Textarea::new(&self.body)
                    .appearance(false)
                    .bordered(false)
                    .on_paste(move |item, _, cx| {
                        editor
                            .update(cx, |this, cx| this.paste(item, cx))
                            .unwrap_or(false)
                    }),
            );

        let files_row = (!files.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap(px(6.))
                .children(files.into_iter().map(|file| {
                    let mail = mail.clone();
                    let id = file.local_id.clone();
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(theme::surface())
                        .text_size(px(12.))
                        .child(icon(IconName::Paperclip, 12., theme::text_muted()))
                        .child(div().text_color(theme::text()).child(file.name.clone()))
                        .child(
                            div()
                                .text_color(theme::text_faint())
                                .child(file_size(file.size)),
                        )
                        .child(
                            Button::new(SharedString::from(format!("mail-file-{}", file.local_id)))
                                .xsmall()
                                .ghost()
                                .icon(IconName::X)
                                .tooltip(tr("mail.compose.remove_file"))
                                .on_click(move |_, _, cx| {
                                    mail.update(cx, |mail, cx| mail.remove_file(&id, cx))
                                }),
                        )
                }))
        });

        let quote = has_quote.then(|| {
            let mut column = v_flex().gap(px(6.)).child(
                Button::new("mail-compose-quote")
                    .small()
                    .ghost()
                    .icon(IconName::Ellipsis)
                    .label(tr(if self.quoted_open {
                        "mail.compose.hide_quote"
                    } else {
                        "mail.compose.show_quote"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_quote(cx))),
            );
            if self.quoted_open
                && let Some(quoted) = &self.quoted
            {
                let parts =
                    quoted
                        .parts
                        .iter()
                        .enumerate()
                        .filter_map(|(index, part)| match part {
                            app_mail_state::BodyPart::Blocks(blocks) => Some(render_blocks(
                                blocks,
                                &format!("mail-compose-quote-{index}"),
                                false,
                                cx,
                            )),
                            app_mail_state::BodyPart::Image(_) => None,
                        });
                column = column.child(
                    v_flex()
                        .pl(px(10.))
                        .gap(px(4.))
                        .text_size(px(13.))
                        .text_color(theme::text_muted())
                        .children(parts),
                );
            }
            column
        });

        let notices = v_flex()
            .gap(px(6.))
            .when(unknown, |column| {
                column.child(compose_notice(
                    IconName::CircleAlert,
                    tr("mail.send_unknown"),
                    theme::amber(),
                ))
            })
            .when_some(refused, |column, name| {
                column.child(compose_notice(
                    IconName::CircleAlert,
                    app_base::ui_locale::tr_args(
                        "mail.compose.file_too_large",
                        &std::collections::HashMap::from([("name".to_owned(), name)]),
                    ),
                    theme::red(),
                ))
            })
            .when(!warnings.is_empty(), |column| {
                let blocking = warnings.contains(&SendWarning::NoRecipient);
                let text = warnings
                    .iter()
                    .map(|warning| warning_text(*warning))
                    .collect::<Vec<_>>()
                    .join(" ");
                column.child(
                    compose_notice(
                        IconName::CircleAlert,
                        text,
                        if blocking {
                            theme::red()
                        } else {
                            theme::amber()
                        },
                    )
                    .when(!blocking, |bar| {
                        bar.child(
                            Button::new("mail-compose-send-anyway")
                                .small()
                                .outline()
                                .label(tr("mail.compose.send_anyway"))
                                .on_click(cx.listener(|this, _, _, cx| this.send(true, cx))),
                        )
                    }),
                )
            })
            .when(!can_send, |column| {
                column.child(
                    compose_notice(
                        IconName::Info,
                        tr("mail.compose.no_send"),
                        theme::text_muted(),
                    )
                    .when(!is_demo, |bar| {
                        bar.child(
                            Button::new("mail-compose-outlook")
                                .small()
                                .outline()
                                .icon(IconName::ExternalLink)
                                .label(tr("mail.open_in_outlook"))
                                .on_click(|_, _, cx| open_link(OUTLOOK_DRAFTS, cx)),
                        )
                    }),
                )
            });

        let footer = h_flex()
            .gap(px(8.))
            .items_center()
            .when(!can_send, |row| {
                row.child(
                    Button::new("mail-compose-ready")
                        .primary()
                        .small()
                        .icon(IconName::Check)
                        .label(tr("mail.compose.ready"))
                        .tooltip(tr("mail.compose.ready_hint"))
                        .on_click({
                            let mail = mail.clone();
                            move |_, _, cx| mail.update(cx, |mail, cx| mail.finish_draft(cx))
                        }),
                )
            })
            .when(can_send, |row| {
                row.child(
                    Button::new("mail-compose-send")
                        .primary()
                        .small()
                        .icon(IconName::Send)
                        .label(tr("mail.compose.send"))
                        .tooltip(tr("mail.compose.send_hint"))
                        .on_click(cx.listener(|this, _, _, cx| this.send(false, cx))),
                )
            })
            .child(
                Button::new("mail-compose-discard")
                    .small()
                    .ghost()
                    .icon(IconName::Trash)
                    .label(tr("mail.compose.discard"))
                    .on_click({
                        let mail = mail.clone();
                        move |_, _, cx| mail.update(cx, |mail, cx| mail.discard_compose(cx))
                    }),
            )
            .child(div().flex_1())
            .when(!signature.is_empty(), |row| {
                row.child(
                    div()
                        .max_w(px(240.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme::text_faint())
                        .child(format!(
                            "-- {}",
                            signature.lines().next().unwrap_or_default()
                        )),
                )
            });

        let editor_for_drop = cx.weak_entity();
        v_flex()
            .id("mail-compose")
            .debug_selector(|| "mail/compose".into())
            .w_full()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(theme::surface_raised())
            .capture_key_down(cx.listener(Self::on_key))
            .on_drop(move |paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                editor_for_drop
                    .update(cx, |this, cx| this.attach_paths(paths, cx))
                    .ok();
            })
            .child(header)
            .child(fields)
            .children(cc_toggle)
            .child(subject_row)
            .child(toolbar)
            .child(body)
            .children(files_row)
            .children(quote)
            .child(notices)
            .child(footer)
            .when(window.is_window_active(), |column| column)
            .into_any_element()
    }
}

impl MailCompose {
    fn recipient_row(&self, which: Field, list: Vec<MailAddress>, cx: &mut Context<Self>) -> Div {
        let label = match which {
            Field::To => tr("mail.to"),
            Field::Cc => tr("mail.cc"),
            Field::Bcc => tr("mail.compose.bcc"),
        };
        let field = match which {
            Field::To => &self.to,
            Field::Cc => &self.cc,
            Field::Bcc => &self.bcc,
        };
        let chips = list.into_iter().enumerate().map(|(index, address)| {
            let shown = if address.name.trim().is_empty() {
                address.address.clone()
            } else {
                address.name.clone()
            };
            h_flex()
                .gap(px(4.))
                .items_center()
                .pl(px(8.))
                .pr(px(2.))
                .py(px(1.))
                .rounded(px(10.))
                .bg(theme::surface())
                .text_size(px(12.))
                .text_color(theme::text_strong())
                .child(div().child(shown))
                .child(
                    Button::new(SharedString::from(format!(
                        "mail-recipient-{}-{index}",
                        field_key(which)
                    )))
                    .xsmall()
                    .ghost()
                    .icon(IconName::X)
                    .tooltip(address.address.clone())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.remove_recipient(which, index, cx)),
                    ),
                )
        });
        let suggestions =
            (!field.suggestions.is_empty()).then(|| {
                let highlighted = field.highlighted;
                v_flex()
                    .debug_selector(|| "mail/compose/suggestions".into())
                    .mt(px(2.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(theme::surface())
                    .children(field.suggestions.iter().cloned().enumerate().map(
                        |(index, person)| {
                            let picked = person.clone();
                            div()
                                .id(SharedString::from(format!(
                                    "mail-suggestion-{}-{index}",
                                    field_key(which)
                                )))
                                .px(px(10.))
                                .py(px(4.))
                                .cursor_pointer()
                                .when(index == highlighted, |row| row.bg(theme::row_hover()))
                                .hover(|row| row.bg(theme::row_hover()))
                                .child(div().text_size(px(13.)).text_color(theme::text()).child(
                                    if person.name.is_empty() {
                                        person.address.clone()
                                    } else {
                                        person.name.clone()
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme::text_faint())
                                        .child(person.address.clone()),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_recipient(which, picked.clone(), window, cx)
                                }))
                        },
                    ))
            });
        v_flex()
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(field_label(label))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(4.))
                            .items_center()
                            .children(chips)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .child(Input::new(&field.input).appearance(false).small()),
                            ),
                    ),
            )
            .children(suggestions)
    }
}

fn field_key(which: Field) -> &'static str {
    match which {
        Field::To => "to",
        Field::Cc => "cc",
        Field::Bcc => "bcc",
    }
}

fn field_label(text: String) -> Div {
    div()
        .w(px(56.))
        .flex_none()
        .text_size(px(13.))
        .text_color(theme::text_muted())
        .child(text)
}

fn icon(glyph: IconName, size: f32, color: Hsla) -> impl IntoElement {
    app_ui_kit::widgets::icon(glyph, size, color)
}

fn compose_notice(glyph: IconName, text: String, color: Hsla) -> Div {
    h_flex()
        .gap(px(8.))
        .items_center()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(theme::surface())
        .text_size(px(13.))
        .text_color(theme::text())
        .child(icon(glyph, 14., color))
        .child(div().flex_1().min_w_0().child(text))
}

#[cfg(test)]
mod compose_view_tests {
    use super::{content_type, file_size};

    #[test]
    fn files_get_a_type_and_a_readable_size() {
        assert_eq!(content_type("Plan.PDF"), "application/pdf");
        assert_eq!(content_type("photo.jpeg"), "image/jpeg");
        assert_eq!(content_type("data"), "application/octet-stream");
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(4_096), "4 KB");
        assert_eq!(file_size(3 * 1_048_576), "3.0 MB");
    }
}
