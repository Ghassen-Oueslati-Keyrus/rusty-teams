//! Fork only (docs/fork-mail.md): Mail stays wired into the rail and the shell. A merge from
//! upstream that drops one of the `// fork: mail` hooks fails here.

use gpui_kit::{TestAppContext, VisualTestContext, px, size};

use crate::layout_guard::frames::{collect, mount};
use crate::views::shell::AppShell;
use crate::views::sidebar::SidebarTab;

const MAIL_PAGE: &str = "shell/islands/mail";

fn shell(visual: &mut VisualTestContext) -> gpui_kit::Entity<AppShell> {
    visual.update(|window, cx| {
        window
            .root::<gpui_kit::base::Root>()
            .flatten()
            .and_then(|root| root.read(cx).view().clone().downcast::<AppShell>().ok())
            .expect("app shell is the root view")
    })
}

#[gpui_kit::test]
fn mail_opens_from_the_rail_in_place_of_the_chat_list(cx: &mut TestAppContext) {
    let _locale = crate::i18n::locale_test_lock();
    app_base::ui_locale::apply_locale("en");
    let (handle, state) = mount(cx);
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.simulate_resize(size(px(1400.), px(900.)));
    collect(&mut visual, None);
    assert!(
        state.read_with(&visual, |state, _| state.mail.is_none()),
        "nothing of Mail exists before it opens"
    );
    assert!(
        visual.debug_bounds("shell/islands/rail").is_some(),
        "the rail renders"
    );
    let shell = shell(&mut visual);
    let sidebar = visual.update(|_, cx| shell.read(cx).sidebar_for_tests().clone());
    assert!(
        visual.update(|_, cx| sidebar.read(cx).tab_available(SidebarTab::Mail, cx)),
        "a work account has Mail"
    );
    // Through the rail, as the user does: its items are 52 px tall with 2 px between them.
    let rail = visual.debug_bounds("shell/islands/rail").expect("rail");
    let mut opened = None;
    for index in 0..8 {
        let center = gpui_kit::point(rail.center().x, rail.top() + px(index as f32 * 54. + 26.));
        visual.simulate_click(center, Default::default());
        collect(&mut visual, None);
        if visual.update(|_, cx| sidebar.read(cx).tab()) == SidebarTab::Mail {
            opened = Some(index);
            break;
        }
    }
    let opened = opened.expect("a rail item opens Mail");
    let calendar_index = {
        let mut index = None;
        for candidate in 0..opened {
            let center = gpui_kit::point(
                rail.center().x,
                rail.top() + px(candidate as f32 * 54. + 26.),
            );
            visual.simulate_click(center, Default::default());
            collect(&mut visual, None);
            if visual.update(|_, cx| sidebar.read(cx).tab()) == SidebarTab::Calendar {
                index = Some(candidate);
            }
        }
        index
    };
    assert_eq!(
        calendar_index,
        Some(opened - 1),
        "Mail sits right under Calendar"
    );
    visual.update(|_, cx| sidebar.update(cx, |sidebar, cx| sidebar.open_tab(SidebarTab::Mail, cx)));
    collect(&mut visual, Some("mail/list"));
    assert!(
        visual.debug_bounds(MAIL_PAGE).is_some(),
        "the shell shows the Mail page"
    );
    assert!(
        visual.debug_bounds("shell/islands/sidebar").is_none(),
        "Mail takes the place of the chat list"
    );
    for part in ["mail/folders", "mail/list", "mail/reading"] {
        assert!(
            visual.debug_bounds(part).is_some(),
            "{part} renders on a wide window"
        );
    }
    assert!(state.read_with(&visual, |state, _| state.mail.is_some()));
    // Back to chats: the conversation returns.
    visual.update(|_, cx| sidebar.update(cx, |sidebar, cx| sidebar.show_chats(cx)));
    collect(&mut visual, Some("shell/islands/sidebar"));
    assert!(visual.debug_bounds(MAIL_PAGE).is_none());
}

#[gpui_kit::test]
fn the_mail_page_keeps_its_parts_apart_at_every_width(cx: &mut TestAppContext) {
    let _locale = crate::i18n::locale_test_lock();
    app_base::ui_locale::apply_locale("en");
    let (handle, _) = mount(cx);
    let mut visual = VisualTestContext::from_window(handle, cx);
    let shell = shell(&mut visual);
    let sidebar = visual.update(|_, cx| shell.read(cx).sidebar_for_tests().clone());
    visual.update(|_, cx| sidebar.update(cx, |sidebar, cx| sidebar.open_tab(SidebarTab::Mail, cx)));
    for (width, height) in [(1600., 1000.), (1100., 760.), (820., 640.), (560., 640.)] {
        visual.simulate_resize(size(px(width), px(height)));
        collect(&mut visual, Some(MAIL_PAGE));
        let page = visual.debug_bounds(MAIL_PAGE).expect("mail page");
        let parts: Vec<_> = ["mail/folders", "mail/list", "mail/reading"]
            .into_iter()
            .filter_map(|part| visual.debug_bounds(part).map(|bounds| (part, bounds)))
            .collect();
        assert!(!parts.is_empty(), "@{width}: some part of Mail shows");
        for (part, bounds) in &parts {
            assert!(
                bounds.left() >= page.left() - px(0.5) && bounds.right() <= page.right() + px(0.5),
                "@{width}: {part} leaves the page"
            );
        }
        for (index, (first, a)) in parts.iter().enumerate() {
            for (second, b) in &parts[index + 1..] {
                let overlap = a.right().min(b.right()) - a.left().max(b.left());
                assert!(overlap <= px(0.5), "@{width}: {first} overlaps {second}");
            }
        }
    }
}
