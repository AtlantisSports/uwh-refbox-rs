use super::*;
use crate::app::theme::button::blue_selected_button_locked;
use iced::{
    Length, Theme,
    widget::{
        Space,
        button::{Status, Style},
        column, row, vertical_space,
    },
};
use uwh_common::color::Color as GameColor;

type StyleFn = fn(&Theme, Status) -> Style;

pub(super) fn make_warning_add_page<'a>(
    origin: Option<(GameColor, usize)>,
    color: GameColor,
    foul: Infraction,
    team_warning: bool,
    ret_to_overview: bool,
    player_num: u32,
    team_warning_toggle: bool,
) -> Element<'a, Message> {
    let (black_style, white_style): (StyleFn, StyleFn) = match color {
        GameColor::Black => (black_selected_button, white_button),
        GameColor::White => (black_button, white_selected_button),
    };

    // Locked on (cap numbers off) it still has to read as selected: a disabled
    // selected button otherwise looks just like a disabled unselected one.
    let team_warning_style: StyleFn = match (team_warning, team_warning_toggle) {
        (true, true) => blue_selected_button,
        (true, false) => blue_selected_button_locked,
        (false, _) => blue_button,
    };

    let mut exit_row = row![
        make_chrome_button(fl!("cancel"))
            .style(red_button)
            .width(Length::Fill)
            .on_press(Message::WarningEditComplete {
                canceled: true,
                deleted: false,
                ret_to_overview
            })
    ]
    .spacing(SPACING);

    if origin.is_some() {
        exit_row = exit_row.push(
            make_chrome_button(fl!("delete"))
                .style(orange_button)
                .width(Length::Fill)
                .on_press(Message::WarningEditComplete {
                    canceled: false,
                    deleted: true,
                    ret_to_overview,
                }),
        );
    }

    exit_row = exit_row.push(
        make_chrome_button(fl!("done"))
            .style(green_button)
            .width(Length::Fill)
            .on_press_maybe(
                warning_add_can_commit(foul, team_warning, player_num).then_some(
                    Message::WarningEditComplete {
                        canceled: false,
                        deleted: false,
                        ret_to_overview,
                    },
                ),
            ),
    );
    column![
        row![
            make_chrome_button(fl!("dark-team-name-caps"))
                .style(black_style)
                .on_press(Message::ChangeColor(Some(GameColor::Black))),
            // Between the two teams, matching the foul page's "=" button and the
            // goal page's TEAM SCORE. Order only — no behaviour change.
            make_multi_label_button((fl!("team-warning-line-1"), fl!("team-warning-line-2")))
                .on_press_maybe(
                    team_warning_toggle
                        .then_some(Message::ToggleBoolParameter(BoolGameParameter::TeamWarning))
                )
                .style(team_warning_style),
            make_chrome_button(fl!("light-team-name-caps"))
                .style(white_style)
                .on_press(Message::ChangeColor(Some(GameColor::White))),
        ]
        .spacing(SPACING),
        Space::with_height(SPACING),
        make_penalty_dropdown(foul, true),
        vertical_space(),
        exit_row,
    ]
    .into()
}

/// Returns true when the warning entry can be saved: an infraction must always
/// be selected, and an individual warning also needs a player number. A team
/// warning (`team_warning == true`) has no player, so it needs only the infraction.
fn warning_add_can_commit(infraction: Infraction, team_warning: bool, player_num: u32) -> bool {
    !matches!(infraction, Infraction::Unknown) && (team_warning || player_num > 0)
}

/// Whether TEAM WARNING can be tapped: only with cap numbers on. With them off
/// every new warning is a team warning, so there is nothing to switch.
pub(crate) fn team_warning_toggle_allowed(collect_scorer_cap_num: bool) -> bool {
    collect_scorer_cap_num
}

/// Whether the warning page opens with TEAM WARNING on. A new warning
/// (`is_new`) starts as a team warning when cap numbers are off; an existing
/// one keeps what it was saved as, number included.
pub(crate) fn initial_team_warning(
    team_warning: bool,
    is_new: bool,
    collect_scorer_cap_num: bool,
) -> bool {
    team_warning || (is_new && !collect_scorer_cap_num)
}

/// Whether the warning is a team warning after a team button is tapped. The
/// tap clears the player number; with cap numbers off no number can be entered
/// again, so the warning becomes a team warning or it could never be saved.
pub(crate) fn team_warning_after_team_tap(
    team_warning: bool,
    collect_scorer_cap_num: bool,
) -> bool {
    team_warning || !collect_scorer_cap_num
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_needs_infraction() {
        assert!(!warning_add_can_commit(Infraction::Unknown, true, 0));
    }

    #[test]
    fn warning_team_with_infraction_ok_without_number() {
        assert!(warning_add_can_commit(
            Infraction::StickInfringement,
            true,
            0
        ));
    }

    #[test]
    fn warning_individual_needs_number() {
        assert!(!warning_add_can_commit(
            Infraction::StickInfringement,
            false,
            0
        ));
        assert!(warning_add_can_commit(
            Infraction::StickInfringement,
            false,
            7
        ));
    }

    #[test]
    fn warning_individual_with_number_still_needs_infraction() {
        assert!(!warning_add_can_commit(Infraction::Unknown, false, 7));
    }

    #[test]
    fn team_warning_toggle_follows_cap_numbers() {
        assert!(team_warning_toggle_allowed(true));
        assert!(!team_warning_toggle_allowed(false));
    }

    #[test]
    fn new_warning_is_a_team_warning_when_cap_numbers_off() {
        assert!(initial_team_warning(false, true, false));
        assert!(!initial_team_warning(false, true, true));
    }

    #[test]
    fn team_tap_with_cap_numbers_off_leaves_a_savable_team_warning() {
        // An existing individual warning, cap numbers off: the team tap clears
        // the number to 0, and DONE must still work once an infraction is picked.
        let team_warning = team_warning_after_team_tap(false, false);
        assert!(team_warning);
        assert!(warning_add_can_commit(
            Infraction::StickInfringement,
            team_warning,
            0
        ));
    }

    #[test]
    fn team_tap_with_cap_numbers_on_keeps_the_warning_kind() {
        assert!(!team_warning_after_team_tap(false, true));
        assert!(team_warning_after_team_tap(true, true));
    }

    #[test]
    fn existing_warning_keeps_its_number_when_cap_numbers_off() {
        // An existing individual warning stays individual, so the number it was
        // saved with is kept; `warning_individual_needs_number` shows it can
        // still be saved with that number.
        assert!(!initial_team_warning(false, false, false));
        assert!(initial_team_warning(true, false, false));
    }
}
