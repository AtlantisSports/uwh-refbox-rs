use super::*;
use crate::config::Mode;
use iced::{
    Length,
    widget::{column, row, vertical_space},
};

pub(super) fn make_portal_login_page<'a>(
    id: u32,
    requested: bool,
    code: u32,
    mode: Mode,
    source: GameSource,
) -> Element<'a, Message> {
    // A custom site gets generic wording. The Portal's own instructions name
    // its menus — Event Management, Referee Management, the + button — and
    // refbox knows only the address the operator typed, never what a
    // third-party site calls its admin screens. Manual never reaches this page.
    let instructions = if source == GameSource::Custom {
        fl!("custom-login-instructions", id = id)
    } else {
        fl!(
            "portal-login-instructions",
            id = id,
            portal = portal_name_for_mode(mode)
        )
    };

    // Always a new code, never an edit of one already held, so never DONE.
    let confirm = confirm_button(
        true,
        portal_login_can_commit(code).then_some(Message::ParameterEditComplete { canceled: false }),
        None,
    );

    column![
        text(instructions).width(Length::Fill),
        vertical_space(),
        row![
            make_chrome_button(fl!("cancel"))
                .style(red_button)
                .width(Length::Fill)
                .on_press(Message::ParameterEditComplete { canceled: true }),
            make_chrome_button(if !requested {
                confirm.label()
            } else {
                fl!("loading")
            })
            .style(green_button)
            .width(Length::Fill)
            .on_press_maybe(confirm.message()),
        ]
        .spacing(SPACING),
    ]
    .spacing(SPACING)
    .into()
}

/// Returns true once a code has been typed. `0` is how the page opens, and no
/// code is lost by refusing it: neither the Portal nor a custom site may issue a
/// code that begins with 0 ("No leading zeros", `docs/third-party-integration.md`).
fn portal_login_can_commit(code: u32) -> bool {
    code > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_needs_a_code() {
        assert!(!portal_login_can_commit(0));
        assert!(portal_login_can_commit(4));
        assert!(portal_login_can_commit(999_999));
    }
}
