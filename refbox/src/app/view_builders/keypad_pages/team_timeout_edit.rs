use super::*;
use iced::{
    Length, Theme,
    widget::{
        button::{Status, Style},
        column, horizontal_space, row, text, vertical_space,
    },
};
use std::time::Duration;

type StyleFn = fn(&Theme, Status) -> Style;

/// Length presets shown on the team-timeout edit page: (label, seconds).
const LENGTH_PRESETS: [(&str, u64); 3] = [("0:30", 30), ("1:00", 60), ("1:30", 90)];

pub(super) fn make_team_timeout_edit_page<'a>(
    duration: Duration,
    timeouts_counted_per_half: bool,
    count: u32,
    original: Option<(Duration, bool, u32)>,
) -> Element<'a, Message> {
    let has_changes =
        team_timeouts_have_changes(duration, timeouts_counted_per_half, count, original);

    // Count 0 means "no team timeouts": the period and length controls are
    // meaningless, so they render disabled (greyed, non-pressable). The count
    // buttons themselves stay active. Any non-zero count shows "1" selected.
    let zero_selected = count == 0;
    let count_enabled = !zero_selected;

    let (zero_style, zero_msg): (StyleFn, _) = if zero_selected {
        (blue_selected_button, Message::NoAction)
    } else {
        (light_gray_button, Message::SetTeamTimeoutCount(0))
    };
    let (one_style, one_msg): (StyleFn, _) = if zero_selected {
        (light_gray_button, Message::SetTeamTimeoutCount(1))
    } else {
        (blue_selected_button, Message::NoAction)
    };

    let count_row = row![
        text(fl!("team-timeout-count"))
            .size(SMALL_PLUS_TEXT)
            .width(Length::Fill)
            .height(Length::Fixed(MIN_BUTTON_SIZE))
            .align_y(Vertical::Center),
        make_chrome_button("0")
            .style(zero_style)
            .width(Length::Fill)
            .on_press(zero_msg),
        make_chrome_button("1")
            .style(one_style)
            .width(Length::Fill)
            .on_press(one_msg),
    ]
    .spacing(SPACING);

    // HALF/GAME toggle. Styles always reflect the current selection so the
    // operator can still see the chosen period while disabled; on_press is
    // only attached when the count is non-zero.
    let half_style: StyleFn = if timeouts_counted_per_half {
        blue_selected_button
    } else {
        light_gray_button
    };
    let game_style: StyleFn = if timeouts_counted_per_half {
        light_gray_button
    } else {
        blue_selected_button
    };
    let (half_msg, game_msg) = if timeouts_counted_per_half {
        (
            Message::NoAction,
            Message::ToggleBoolParameter(BoolGameParameter::TimeoutsCountedPerHalf),
        )
    } else {
        (
            Message::ToggleBoolParameter(BoolGameParameter::TimeoutsCountedPerHalf),
            Message::NoAction,
        )
    };
    let mut half_button = make_chrome_button(fl!("half"))
        .style(half_style)
        .width(Length::Fill);
    let mut game_button = make_chrome_button(fl!("game"))
        .style(game_style)
        .width(Length::Fill);
    if count_enabled {
        half_button = half_button.on_press(half_msg);
        game_button = game_button.on_press(game_msg);
    }

    let counted_per_row = row![
        text(fl!("timeouts-counted-per"))
            .size(SMALL_PLUS_TEXT)
            .width(Length::Fill)
            .height(Length::Fixed(MIN_BUTTON_SIZE))
            .align_y(Vertical::Center),
        half_button,
        game_button,
    ]
    .spacing(SPACING);

    // Length presets. Selected = the preset matching the current duration.
    let make_preset = |label: &'a str, secs: u64| -> Element<'a, Message> {
        let preset_dur = Duration::from_secs(secs);
        let selected = duration == preset_dur;
        let style: StyleFn = if selected {
            blue_selected_button
        } else {
            light_gray_button
        };
        let mut b = make_chrome_button(label)
            .style(style)
            .width(Length::FillPortion(2));
        if count_enabled {
            b = b.on_press(if selected {
                Message::NoAction
            } else {
                Message::SetTeamTimeoutLength(preset_dur)
            });
        }
        b.into()
    };

    // Length label + the three presets share one row: the label takes 1/3
    // (matching the labels above) and the three presets share the other 2/3.
    let length_row = row![
        text(fl!("timeout-length"))
            .size(SMALL_PLUS_TEXT)
            .width(Length::FillPortion(3))
            .height(Length::Fixed(MIN_BUTTON_SIZE))
            .align_y(Vertical::Center),
        make_preset(LENGTH_PRESETS[0].0, LENGTH_PRESETS[0].1),
        make_preset(LENGTH_PRESETS[1].0, LENGTH_PRESETS[1].1),
        make_preset(LENGTH_PRESETS[2].0, LENGTH_PRESETS[2].1),
    ]
    .spacing(SPACING);

    // With nothing changed this reads DONE but sends the same message: it returns
    // to Game Options, whose own edits may not be applied yet. `ConfigEditComplete`
    // would leave Settings and drop them.
    let confirm = confirm_button(
        has_changes,
        Some(Message::ParameterEditComplete { canceled: false }),
        Some(Message::ParameterEditComplete { canceled: false }),
    );

    column![
        count_row,
        counted_per_row,
        length_row,
        vertical_space(),
        row![
            make_chrome_button(cancel_or_back_label(has_changes))
                .style(red_button)
                .width(Length::Fill)
                .on_press(Message::ParameterEditComplete { canceled: true }),
            horizontal_space(),
            make_chrome_button(confirm.label())
                .style(green_button)
                .width(Length::Fill)
                .on_press_maybe(confirm.message()),
        ]
        .spacing(SPACING),
    ]
    .spacing(SPACING)
    .height(Length::Fill)
    .into()
}

/// Returns true when any of the three staged values differs from those stored
/// when the editor opened. An unknown original counts as a change, as it does in
/// `game_number_has_changes`.
fn team_timeouts_have_changes(
    duration: Duration,
    per_half: bool,
    count: u32,
    original: Option<(Duration, bool, u32)>,
) -> bool {
    original != Some((duration, per_half, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn the_same_three_values_are_no_change() {
        let original = Some((ONE_MINUTE, true, 1));
        assert!(!team_timeouts_have_changes(ONE_MINUTE, true, 1, original));
    }

    #[test]
    fn each_value_differing_alone_is_a_change() {
        let original = Some((ONE_MINUTE, true, 1));
        let half_minute = Duration::from_secs(30);
        assert!(team_timeouts_have_changes(half_minute, true, 1, original));
        assert!(team_timeouts_have_changes(ONE_MINUTE, false, 1, original));
        assert!(team_timeouts_have_changes(ONE_MINUTE, true, 0, original));
    }

    #[test]
    fn a_stored_count_above_one_differs_from_one() {
        // Both show "1" highlighted, but applying would still change the count.
        let original = Some((ONE_MINUTE, true, 3));
        assert!(team_timeouts_have_changes(ONE_MINUTE, true, 1, original));
    }

    #[test]
    fn a_missing_original_is_a_change() {
        assert!(team_timeouts_have_changes(ONE_MINUTE, true, 1, None));
    }
}
