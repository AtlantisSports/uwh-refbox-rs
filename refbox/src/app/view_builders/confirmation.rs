use super::fit_text::fit_text;
use super::*;
use crate::tournament_manager::ConfirmOutcome;
use iced::{
    Alignment, Element, Length, Theme,
    alignment::Horizontal,
    widget::{
        Space,
        button::{Status, Style},
        column, container, horizontal_space, row, text, vertical_space,
    },
};
use uwh_common::color::Color as GameColor;

pub(in super::super) fn build_confirmation_page<'a>(
    data: ViewData<'_, '_>,
    kind: &ConfirmationKind,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        portal_indicator,
        ..
    } = data;

    let header_text: String = match kind {
        ConfirmationKind::GameConfigChangedFromApply(_) => {
            fl!("game-configuration-can-not-be-changed")
        }
        ConfirmationKind::GameNumberChangedFromApply => fl!("apply-this-game-number-change"),
        ConfirmationKind::Error(string) => string.clone(),
        ConfirmationKind::UwhPortalIncompleteFromApply => {
            fl!("portal-enabled", portal = portal_name_for_mode(mode))
        }
        ConfirmationKind::UwhPortalLinkFailed(PortalTokenResponse::InvalidCode) => {
            fl!("uwhportal-token-invalid-code")
        }
        ConfirmationKind::UwhPortalLinkFailed(PortalTokenResponse::NoPendingLink) => {
            fl!("uwhportal-token-no-pending-link")
        }
        ConfirmationKind::UwhPortalLinkFailed(PortalTokenResponse::Success(_)) => unreachable!(),
        ConfirmationKind::UwhPortalKeyUnusable => fl!("uwhportal-token-unusable-key"),
        ConfirmationKind::SwitchToManualFromApply => fl!("apply-switch-to-manual"),
        ConfirmationKind::PortalTenantSwitch {
            from_mode,
            to_mode,
            source,
        } => tenant_switch_text(*source, *from_mode, *to_mode),
        ConfirmationKind::SiteLockedByGame(_) => fl!("source-locked-game"),
        ConfirmationKind::ResultsWaiting(_) => fl!("results-waiting-switch"),
        ConfirmationKind::LinkLockedByGame => fl!("link-locked-game"),
        ConfirmationKind::SourceSwitchClearsSelection(target) => fl!(
            "source-switch-clears-selection",
            source = source_display_name(*target, mode)
        ),
        ConfirmationKind::RestartGame => fl!("restart-game-confirm"),
        ConfirmationKind::RestartLockedByGame(_) => fl!("restart-locked-game"),
    };

    type ButtonStyleFn = fn(&Theme, Status) -> Style;

    let buttons: Vec<(_, ButtonStyleFn, _)> = match kind {
        ConfirmationKind::GameConfigChangedFromApply(_) => vec![
            (
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            ),
            (
                fl!("discard-changes"),
                yellow_button,
                ConfirmationOption::DiscardChanges,
            ),
            (
                fl!("end-current-game-and-apply-changes"),
                red_button,
                ConfirmationOption::EndGameAndApply,
            ),
        ],
        ConfirmationKind::GameNumberChangedFromApply => vec![
            (
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            ),
            (
                fl!("discard-changes"),
                yellow_button,
                ConfirmationOption::DiscardChanges,
            ),
            (
                fl!("keep-current-game-and-apply-change"),
                orange_button,
                ConfirmationOption::KeepGameAndApply,
            ),
            (
                fl!("end-current-game-and-apply-change"),
                red_button,
                ConfirmationOption::EndGameAndApply,
            ),
        ],
        ConfirmationKind::Error(_) => {
            vec![(fl!("ok"), green_button, ConfirmationOption::DiscardChanges)]
        }
        ConfirmationKind::UwhPortalIncompleteFromApply => vec![
            (
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            ),
            (
                fl!("discard-changes"),
                yellow_button,
                ConfirmationOption::DiscardChanges,
            ),
        ],
        ConfirmationKind::UwhPortalLinkFailed(_) | ConfirmationKind::UwhPortalKeyUnusable => {
            vec![(fl!("ok"), green_button, ConfirmationOption::GoBack)]
        }
        ConfirmationKind::SwitchToManualFromApply => vec![
            (
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            ),
            (
                fl!("discard-changes"),
                yellow_button,
                ConfirmationOption::DiscardChanges,
            ),
            (
                fl!("keep-current-game-and-apply-change"),
                orange_button,
                ConfirmationOption::KeepGameAndApply,
            ),
            (
                fl!("end-current-game-and-apply-change"),
                red_button,
                ConfirmationOption::EndGameAndApply,
            ),
        ],
        ConfirmationKind::PortalTenantSwitch { .. } => vec![
            (
                fl!("cancel"),
                red_button,
                ConfirmationOption::DiscardChanges,
            ),
            (
                fl!("restart-to-apply"),
                blue_button,
                ConfirmationOption::RestartAndApply,
            ),
        ],
        // Colours and labels follow the other confirmations on this page rather
        // than a bare CANCEL/OK pair: green is always the way out that changes
        // nothing, and the destructive option always spells out what it does
        // (`END CURRENT GAME AND APPLY CHANGES` is the model). An OK coloured
        // green here would put the app's "safe" colour on the one button that
        // discards the operator's selection — the reverse of what every other
        // dialog trains them to expect, at the moment they are least able to
        // read carefully.
        ConfirmationKind::SourceSwitchClearsSelection(_) => vec![
            (
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            ),
            (
                fl!("switch-and-clear-selection"),
                red_button,
                ConfirmationOption::SwitchSource,
            ),
        ],
        // Same colour rule as the source switch above: green is the way out that
        // changes nothing, and red is the button that throws the game away.
        ConfirmationKind::RestartGame => vec![
            (fl!("go-back"), green_button, ConfirmationOption::GoBack),
            (
                fl!("restart-game"),
                red_button,
                ConfirmationOption::RestartGame,
            ),
        ],
        // Green goes back with nothing changed, yellow looks at the waiting
        // results without deciding, and red is the button that throws them
        // away.
        ConfirmationKind::ResultsWaiting(_) => vec![
            (fl!("go-back"), green_button, ConfirmationOption::GoBack),
            (
                fl!("see-queued-results"),
                yellow_button,
                ConfirmationOption::SeeQueuedResults,
            ),
            (
                fl!("switch-anyway"),
                red_button,
                ConfirmationOption::SwitchAnyway,
            ),
        ],
        // Nothing was committed and nothing is discarded: the single button
        // returns to the page the operator was on, edit still staged.
        ConfirmationKind::SiteLockedByGame(_) | ConfirmationKind::LinkLockedByGame => {
            vec![(
                fl!("go-back-to-editor"),
                green_button,
                ConfirmationOption::GoBack,
            )]
        }
        // A refusal: nothing was changed, so OK simply returns to the page the
        // operator was on.
        ConfirmationKind::RestartLockedByGame(_) => {
            vec![(fl!("ok"), green_button, ConfirmationOption::GoBack)]
        }
    };

    let buttons = buttons.into_iter().map(|(text, style, option)| {
        make_chrome_button(text)
            .style(style)
            .on_press(Message::ConfirmationSelected(option))
    });

    let mut button_col = column![].spacing(SPACING).width(Length::Fill);

    for button in buttons {
        button_col = button_col.push(button);
    }

    column![
        make_game_time_button(snapshot, false, true, mode, clock, portal_indicator, None),
        vertical_space(),
        row![
            horizontal_space(),
            container(
                column![text(header_text).align_x(Horizontal::Center), button_col]
                    .spacing(SPACING)
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            )
            .width(Length::FillPortion(3))
            .style(light_gray_container)
            .padding(PADDING),
            horizontal_space()
        ],
        vertical_space()
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .into()
}

/// Width of the score on the confirmation page. Fixed, and wide enough for two digits at
/// `LARGE_TEXT`, so `-` and `+` stay where they are when a score goes from 9 to 10.
const CONFIRM_SCORE_WIDTH: f32 = 110.0;

/// Height of the countdown line, which is kept when there is no countdown to show.
const CONFIRM_COUNTDOWN_HEIGHT: f32 = 1.3 * SMALL_TEXT;

/// Space between the headings, ADD NEW GOAL and the two team rows on the confirmation page.
const CONFIRM_SECTION_SPACING: f32 = 2.5 * SPACING;

/// The page at the end of a game: the score as the engine holds it, changed here by one, by a
/// new goal, or confirmed. `names` holds `None` for a side with no known team, which shows its
/// colour instead. `outcome` says what confirming leads to; `show_countdown` is false when the
/// window will not close on its own.
///
/// An edit can make or break a tie at any moment, so nothing may move when the note, the
/// countdown or the button's label changes: the space of each is always kept.
pub(in super::super) fn build_score_confirmation_page<'a>(
    data: ViewData<'_, '_>,
    scores: BlackWhiteBundle<u8>,
    names: BlackWhiteBundle<Option<String>>,
    outcome: Option<ConfirmOutcome>,
    show_countdown: bool,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        portal_indicator,
        ..
    } = data;

    let countdown = match snapshot.conf_pause_time {
        Some(secs) if show_countdown => fl!(
            "confirm-final-score-countdown",
            countdown = time_string(Duration::from_secs(secs.into()))
        ),
        _ => String::new(),
    };
    let headings = column![
        fit_text(fl!("confirm-final-score"))
            .style(background_text)
            .height(Length::Shrink),
        fit_text(countdown)
            .style(background_text)
            .size(SMALL_TEXT)
            .height(Length::Fixed(CONFIRM_COUNTDOWN_HEIGHT)),
    ]
    .spacing(SPACING);

    let add_goal = row![
        horizontal_space(),
        make_chrome_button(fl!("add-new-goal"))
            .style(blue_button)
            .on_press(Message::AddGoalInConfirm),
        horizontal_space(),
    ]
    .spacing(SPACING);

    let teams = row![
        horizontal_space(),
        column![
            make_confirm_team_row(GameColor::Black, names.black, scores.black),
            make_confirm_team_row(GameColor::White, names.white, scores.white),
        ]
        .spacing(SPACING)
        .width(Length::FillPortion(8)),
        horizontal_space(),
    ];

    let tie = !scores.are_not_equal();
    let note = if outcome == Some(ConfirmOutcome::ExtraTime) {
        fl!("confirm-tie-extra-time")
    } else {
        String::new()
    };
    let footer = row![
        fit_text(note)
            .style(background_text)
            .size(SMALL_TEXT)
            .align_x(Horizontal::Right)
            .width(Length::FillPortion(2))
            .height(Length::Fixed(MIN_BUTTON_SIZE)),
        // Gives the row the two gaps of a three-button footer, so the button is as wide as
        // the buttons of one.
        Space::with_width(Length::Shrink),
        make_chrome_button(if tie {
            fl!("confirm-tie")
        } else {
            fl!("confirm")
        })
        .style(green_button)
        .on_press(Message::ConfirmFinalScore { tie }),
    ]
    .spacing(SPACING);

    column![
        make_game_time_button(snapshot, false, true, mode, clock, portal_indicator, None),
        vertical_space(),
        column![headings, add_goal, teams].spacing(CONFIRM_SECTION_SPACING),
        vertical_space(),
        footer,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// One team on the confirmation page: its name in a box of its colour, then `-`, the score, `+`.
fn make_confirm_team_row<'a>(
    color: GameColor,
    name: Option<String>,
    score: u8,
) -> Element<'a, Message> {
    let (color_word, style): (String, fn(&Theme) -> container::Style) = match color {
        GameColor::Black => (fl!("dark-team-name-caps"), black_container),
        GameColor::White => (fl!("light-team-name-caps"), white_container),
    };
    let change = |label: &'static str, increase: bool| {
        make_small_button(label, LARGE_TEXT)
            .style(blue_button)
            .on_press(Message::ChangeScore { color, increase })
    };

    row![
        // A team name has no length limit, so one too long even at the smallest size is cut
        // at the box rather than drawn over the buttons.
        container(fit_text(name.unwrap_or(color_word)).hard_clip())
            .style(style)
            .padding(PADDING)
            .width(Length::Fill)
            .height(Length::Fixed(MIN_BUTTON_SIZE)),
        change("-", false),
        fit_text(score.to_string())
            .style(background_text)
            .size(LARGE_TEXT)
            .no_wrap()
            .width(Length::Fixed(CONFIRM_SCORE_WIDTH))
            .height(Length::Fixed(MIN_BUTTON_SIZE)),
        change("+", true),
    ]
    .spacing(SPACING)
    .into()
}

/// The header text for a mode switch that crosses portals. Beep Test has no
/// portal, so a switch into it names only the portal being left. A switch out
/// of Beep Test never gets here: Beep Test has its own settings page, which
/// restarts without asking.
fn tenant_switch_text(source: GameSource, from_mode: Mode, to_mode: Mode) -> String {
    match source {
        // A custom site survives the restart with its address and token intact,
        // so it gets a message that says so rather than one promising a lost
        // link. Manual keeps the portal wording: a dormant link note is still
        // invalidated by the tenant change.
        GameSource::Custom => fl!("mode-switch-custom-site"),
        _ if to_mode == Mode::BeepTest => fl!(
            "mode-switch-into-beep-test",
            portal = portal_name_for_mode(from_mode)
        ),
        _ => fl!(
            "mode-switch-portal-tenant",
            from_portal = portal_name_for_mode(from_mode),
            to_portal = portal_name_for_mode(to_mode)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hockey_to_beep_test_uses_into_text() {
        assert_eq!(
            tenant_switch_text(GameSource::Portal, Mode::Hockey6V6, Mode::BeepTest),
            fl!("mode-switch-into-beep-test", portal = "UWH")
        );
    }

    #[test]
    fn rugby_to_beep_test_names_uwr() {
        assert_eq!(
            tenant_switch_text(GameSource::Portal, Mode::Rugby, Mode::BeepTest),
            fl!("mode-switch-into-beep-test", portal = "UWR")
        );
    }

    #[test]
    fn hockey_to_rugby_keeps_tenant_text() {
        assert_eq!(
            tenant_switch_text(GameSource::Portal, Mode::Hockey6V6, Mode::Rugby),
            fl!(
                "mode-switch-portal-tenant",
                from_portal = "UWH",
                to_portal = "UWR"
            )
        );
    }

    #[test]
    fn custom_source_keeps_custom_site_text() {
        assert_eq!(
            tenant_switch_text(GameSource::Custom, Mode::Hockey6V6, Mode::BeepTest),
            fl!("mode-switch-custom-site")
        );
    }
}
