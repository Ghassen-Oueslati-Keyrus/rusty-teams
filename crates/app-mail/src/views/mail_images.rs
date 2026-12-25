//! Pictures in a mail body. Web pictures stay blocked until the reader asks for them, and then
//! load only over https from a public host. The rest shows as a placeholder with its alt text.

use std::sync::Arc;

use app_mail_state::{BodyImage, ImageKind};
use app_ui_kit::render::hooks::open_link;
use app_ui_kit::widgets::icon;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;
use app_widgets::views::image_memory::bounded;

const MAX_WIDTH: f32 = 600.;
const PLACEHOLDER_WIDTH: f32 = 160.;
const PLACEHOLDER_HEIGHT: f32 = 90.;

/// `inline` is the `cid:` picture once fetched: part of the message, it shows without asking.
pub(crate) fn body_image(
    image: &BodyImage,
    allowed: bool,
    id: String,
    inline: Option<Arc<Image>>,
) -> AnyElement {
    let (width, height) = image_size(image.width, image.height);
    let source = match image.kind {
        ImageKind::Remote if allowed => safe_remote_image_source(&image.url),
        ImageKind::Inline => inline.map(ImageSource::Image),
        _ => None,
    };
    let frame = div()
        .id(ElementId::Name(id.into()))
        .w(px(width))
        .h(px(height))
        .max_w(relative(1.))
        .flex_none()
        .rounded(px(4.))
        .overflow_hidden();
    let frame = match source {
        Some(source) => {
            let alt = image.alt.clone();
            let loading_alt = alt.clone();
            frame.child(
                img(bounded(source))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .with_loading(move || placeholder(loading_alt.as_deref()).into_any_element())
                    .with_fallback(move || placeholder(alt.as_deref()).into_any_element()),
            )
        }
        None => frame.child(placeholder(image.alt.as_deref())),
    };
    match image.link.clone() {
        Some(link) => frame
            .cursor_pointer()
            .on_click(move |_, _, cx| open_link(&link, cx))
            .into_any_element(),
        None => frame.into_any_element(),
    }
}

fn placeholder(alt: Option<&str>) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .p(px(6.))
        .bg(theme::code_surface())
        .rounded(px(4.))
        .child(icon(IconName::ImageOff, 18., theme::text_faint()))
        .when_some(alt, |frame, alt| {
            frame.child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(theme::text_muted())
                    .child(alt.to_owned()),
            )
        })
}

/// The declared size, at most as wide as a mail column; a placeholder size when none is given.
fn image_size(width: Option<u32>, height: Option<u32>) -> (f32, f32) {
    match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => {
            let (width, height) = (width as f32, height as f32);
            let scale = (MAX_WIDTH / width).min(1.);
            (width * scale, height * scale)
        }
        (Some(width), None) if width > 0 => {
            let width = (width as f32).min(MAX_WIDTH);
            (width, width * PLACEHOLDER_HEIGHT / PLACEHOLDER_WIDTH)
        }
        _ => (PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT),
    }
}

/// https only, no credentials, and never a local or private host: a mail must not reach into
/// the reader's network.
pub(crate) fn safe_remote_image_source(raw: &str) -> Option<ImageSource> {
    let url = url::Url::parse(raw).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.starts_with("localhost.")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return None;
    }
    match url.host()? {
        url::Host::Ipv4(ip)
            if ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_unspecified() =>
        {
            return None;
        }
        url::Host::Ipv6(ip)
            if ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local() =>
        {
            return None;
        }
        _ => {}
    }
    Some(ImageSource::from(url.to_string()))
}

#[cfg(test)]
mod image_tests {
    use super::{PLACEHOLDER_HEIGHT, PLACEHOLDER_WIDTH, image_size, safe_remote_image_source};

    #[test]
    fn only_public_https_pictures_load() {
        assert!(safe_remote_image_source("https://news.example.org/a.png").is_some());
        for refused in [
            "http://news.example.org/a.png",
            "https://localhost/a.png",
            "https://192.168.1.2/a.png",
            "https://10.0.0.1/a.png",
            "https://[::1]/a.png",
            "https://user:pw@news.example.org/a.png",
            "https://printer.local/a.png",
            "file:///etc/passwd",
        ] {
            assert!(safe_remote_image_source(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn wide_pictures_fit_the_column() {
        assert_eq!(image_size(Some(1200), Some(400)), (600., 200.));
        assert_eq!(image_size(Some(300), Some(100)), (300., 100.));
        assert_eq!(
            image_size(None, None),
            (PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT)
        );
    }
}
