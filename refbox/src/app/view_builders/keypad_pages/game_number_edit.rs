use super::*;
use iced::{
    Length, Theme,
    widget::{
        button::{Status, Style},
        column, row, vertical_space,
    },
};

type StyleFn = fn(&Theme, Status) -> Style;

/// The court grid draws exactly four buttons, in two rows of two. Two across is
/// the same cell CANCEL and APPLY use -- the widest this column can offer, and
/// wide enough for the longest translated label. Four across would be 149px
/// each, narrower than any four-across row in the app. Raising the cap
/// therefore means choosing a new layout, so the two are coupled here rather
/// than letting a fifth court silently fall off the page.
const _: () = assert!(
    crate::config::MAX_COURTS == 4,
    "the court grid draws two rows of two"
);

pub(super) fn make_game_number_edit_page<'a>(
    value: u32,
    courts: u8,
    original: Option<(String, u8)>,
) -> Element<'a, Message> {
    let court_button = |count: u8| -> Element<'a, Message> {
        let selected = count == courts;
        let style: StyleFn = if selected {
            blue_selected_button
        } else {
            light_gray_button
        };
        make_chrome_button(fl!("court-count", count = count))
            .style(style)
            .width(Length::Fill)
            // Pressing the lit button does nothing, exactly as pressing the
            // already-selected HALF does on the team-timeout page: one count is
            // always selected, so there is no "off" to toggle to.
            .on_press(if selected {
                Message::NoAction
            } else {
                Message::SetCourtCount(count)
            })
            .into()
    };

    let has_changes = game_number_has_changes(value, courts, original.as_ref());
    let apply_enabled = game_number_acceptable(value, original.as_ref());
    let confirm = confirm_button(
        has_changes,
        apply_enabled.then_some(Message::ParameterEditComplete { canceled: false }),
        Some(Message::ParameterEditComplete { canceled: true }),
    );

    column![
        row![court_button(1), court_button(2)].spacing(SPACING),
        row![court_button(3), court_button(4)].spacing(SPACING),
        vertical_space(),
        row![
            make_chrome_button(cancel_or_back_label(has_changes))
                .style(red_button)
                .width(Length::Fill)
                .on_press(Message::ParameterEditComplete { canceled: true }),
            make_chrome_button(confirm.label())
                .style(green_button)
                .width(Length::Fill)
                .on_press_maybe(confirm.message()),
        ]
        .spacing(SPACING),
    ]
    .spacing(SPACING)
    .into()
}

/// The number the page opens at for a stored game number. 0 means no number: the
/// stored one is blank (as it is after switching to MANUAL) or not a plain number.
fn opening_value(stored: &str) -> u32 {
    stored.parse().unwrap_or(0)
}

/// Returns true when the staged values differ from those the page opened with.
/// Both values count: a court-count change alone must offer Apply, or it could
/// only ever be committed alongside an edit to the number.
fn game_number_has_changes(value: u32, courts: u8, original: Option<&(String, u8)>) -> bool {
    match original {
        Some((number, original_courts)) => {
            value != opening_value(number) || courts != *original_courts
        }
        None => true,
    }
}

/// Whether Apply accepts the number on screen. Clearing a real number is
/// refused: in MANUAL a blank next-game number leaves no game to start. A number
/// that was already missing when the page opened may stay missing.
fn game_number_acceptable(value: u32, original: Option<&(String, u8)>) -> bool {
    let had_number = original.is_some_and(|(number, _)| opening_value(number) != 0);
    value != 0 || !had_number
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_number_is_no_change() {
        assert!(!game_number_has_changes(5, 1, Some(&("5".to_string(), 1))));
        assert!(!game_number_has_changes(
            12,
            1,
            Some(&("12".to_string(), 1))
        ));
    }

    #[test]
    fn different_number_is_change() {
        assert!(game_number_has_changes(5, 1, Some(&("6".to_string(), 1))));
        assert!(game_number_has_changes(0, 1, Some(&("5".to_string(), 1))));
    }

    #[test]
    fn a_changed_court_count_is_a_change() {
        // Without this, APPLY is never offered and the court count can only ever
        // be committed by also editing the game number.
        assert!(game_number_has_changes(5, 2, Some(&("5".to_string(), 1))));
        assert!(game_number_has_changes(0, 2, Some(&(String::new(), 1))));
    }

    #[test]
    fn a_missing_number_left_alone_is_no_change() {
        assert!(!game_number_has_changes(0, 1, Some(&(String::new(), 1))));
        assert!(!game_number_has_changes(
            0,
            1,
            Some(&("G27".to_string(), 1))
        ));
    }

    #[test]
    fn missing_original_enables_apply() {
        // Defensive: the GameNumber keypad is only reached with edited settings
        // present, but if the original is unknown, don't block committing.
        assert!(game_number_has_changes(5, 1, None));
        assert!(game_number_acceptable(5, None));
        assert!(game_number_acceptable(0, None));
    }

    #[test]
    fn clearing_a_real_number_is_not_acceptable() {
        assert!(!game_number_acceptable(0, Some(&("5".to_string(), 1))));
        assert!(game_number_acceptable(6, Some(&("5".to_string(), 1))));
    }

    #[test]
    fn a_number_already_missing_may_stay_missing() {
        // So a court-count change alone can still be applied.
        assert!(game_number_acceptable(0, Some(&(String::new(), 1))));
        assert!(game_number_acceptable(7, Some(&(String::new(), 1))));
    }
}
