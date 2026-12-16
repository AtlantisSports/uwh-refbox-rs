use super::*;
use iced::{
    Alignment, Element, Length,
    widget::{column, container, horizontal_space, row, text, vertical_space},
};
use uwh_common::color::Color as GameColor;

pub(in super::super) fn build_score_edit_view<'a>(
    data: ViewData<'_, '_>,
    scores: BlackWhiteBundle<u8>,
    old_scores: BlackWhiteBundle<u8>,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        portal_indicator,
        ..
    } = data;

    let black_edit = container(
        row![
            column![
                make_small_button("+", LARGE_TEXT)
                    .style(blue_button)
                    .on_press(Message::ChangeScore {
                        color: GameColor::Black,
                        increase: true,
                    }),
                make_small_button("-", LARGE_TEXT)
                    .style(blue_button)
                    .on_press(Message::ChangeScore {
                        color: GameColor::Black,
                        increase: false,
                    }),
            ]
            .spacing(SPACING),
            column![
                text(fl!("dark-team-name-caps")),
                text(scores.black.to_string()).size(LARGE_TEXT)
            ]
            .spacing(SPACING)
            .width(Length::Fill)
            .align_x(Alignment::Center),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center),
    )
    .padding(PADDING)
    .width(Length::FillPortion(2))
    .style(black_container);

    let white_edit = container(
        row![
            column![
                text(fl!("light-team-name-caps")),
                text(scores.white.to_string()).size(LARGE_TEXT)
            ]
            .spacing(SPACING)
            .width(Length::Fill)
            .align_x(Alignment::Center),
            column![
                make_small_button("+", LARGE_TEXT)
                    .style(blue_button)
                    .on_press(Message::ChangeScore {
                        color: GameColor::White,
                        increase: true,
                    }),
                make_small_button("-", LARGE_TEXT)
                    .style(blue_button)
                    .on_press(Message::ChangeScore {
                        color: GameColor::White,
                        increase: false,
                    }),
            ]
            .spacing(SPACING),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center),
    )
    .padding(PADDING)
    .width(Length::FillPortion(2))
    .style(white_container);

    // The button shows "Apply" once the scores differ from what was shown on open, and until
    // then a "Done" that only closes the page. "Cancel" reads "Back" in the same way.
    let has_changes = score_edit_has_changes(scores, old_scores);
    let confirm = confirm_button(
        has_changes,
        Some(Message::ScoreEditComplete { canceled: false }),
        Some(Message::ScoreEditComplete { canceled: true }),
    );

    column![
        make_game_time_button(snapshot, false, false, mode, clock, portal_indicator, None),
        vertical_space(),
        row![
            horizontal_space(),
            black_edit,
            horizontal_space(),
            white_edit,
            horizontal_space()
        ]
        .spacing(SPACING),
        vertical_space(),
        row![
            make_chrome_button(cancel_or_back_label(has_changes))
                .on_press(Message::ScoreEditComplete { canceled: true })
                .style(red_button),
            horizontal_space(),
            make_chrome_button(confirm.label())
                .style(green_button)
                .on_press_maybe(confirm.message()),
        ]
        .spacing(SPACING),
    ]
    .spacing(SPACING)
    .height(Length::Fill)
    .into()
}

/// Returns true when the edited scores differ from the scores shown when the
/// Score EDIT screen was opened (the tournament-manager scores, which are not
/// changed until Apply).
fn score_edit_has_changes(scores: BlackWhiteBundle<u8>, old: BlackWhiteBundle<u8>) -> bool {
    scores != old
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_no_change_is_false() {
        let s = BlackWhiteBundle { black: 3, white: 5 };
        assert!(!score_edit_has_changes(s, s));
    }

    #[test]
    fn score_change_is_true() {
        assert!(score_edit_has_changes(
            BlackWhiteBundle { black: 4, white: 5 },
            BlackWhiteBundle { black: 3, white: 5 }
        ));
    }

    #[test]
    fn score_round_trip_is_false() {
        // +1 then -1 returns to the original bundle.
        let original = BlackWhiteBundle { black: 2, white: 2 };
        let after = BlackWhiteBundle {
            black: original.black + 1 - 1,
            white: original.white,
        };
        assert!(!score_edit_has_changes(after, original));
    }
}
