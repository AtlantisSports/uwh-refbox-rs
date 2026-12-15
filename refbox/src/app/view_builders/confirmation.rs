use super::*;
use crate::portal_manager::{HealthState, PortalIndicatorState};
use iced::{
    Alignment, Element, Length, Theme,
    alignment::Horizontal,
    widget::{
        button::{Status, Style},
        column, container, horizontal_space, row, text, vertical_space,
    },
};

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

/// Whether the score-confirmation page shows the connection advisory. Its text
/// promises the score "will still be queued", so it appears only when this
/// game's result will actually be queued and the connection is Red. On MANUAL
/// the tile can be showing (results from earlier games waiting) while this
/// game's result goes nowhere.
fn game_end_advisory_shown(
    indicator: Option<PortalIndicatorState>,
    result_will_be_queued: bool,
) -> bool {
    result_will_be_queued && indicator.is_some_and(|s| s.health == HealthState::Red)
}

pub(in super::super) fn build_score_confirmation_page<'a>(
    data: ViewData<'_, '_>,
    scores: BlackWhiteBundle<u8>,
    confirmation_time: Option<u32>,
    result_will_be_queued: bool,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        portal_indicator,
        ..
    } = data;

    let time = time_string(Duration::from_secs(confirmation_time.unwrap_or(0) as u64));

    let header = text(fl!(
        "confirm-score",
        score_black = scores.black,
        score_white = scores.white,
        countdown = time
    ))
    .align_x(Horizontal::Center);

    let options = row![
        make_chrome_button(fl!("yes"))
            .style(green_button)
            .on_press(Message::ScoreConfirmation { correct: true }),
        make_chrome_button(fl!("no"))
            .style(red_button)
            .on_press(Message::ScoreConfirmation { correct: false }),
    ]
    .spacing(SPACING)
    .width(Length::Fill);

    let mut body = column![].spacing(SPACING).width(Length::Fill);
    // The advisory shows only when this game's result will be queued (a remote
    // source with a linked event) and the connection is Red. On MANUAL the
    // tile may be showing for results still waiting from earlier games, but
    // this game's result is not queued, so the advisory is suppressed.
    if game_end_advisory_shown(portal_indicator, result_will_be_queued) {
        body = body.push(
            container(
                text(fl!("portal-advisory-at-game-end"))
                    .style(white_text)
                    .size(SMALL_TEXT),
            )
            .width(Length::Fill)
            .padding(PADDING)
            .style(red_container),
        );
    }
    body = body.push(header);
    body = body.push(options);

    column![
        make_game_time_button(snapshot, false, true, mode, clock, portal_indicator, None),
        vertical_space(),
        row![
            horizontal_space(),
            container(body.align_x(Alignment::Center))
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

/// The header text for a mode switch that crosses portals. Beep Test has no
/// portal, so a switch into or out of it names only the side that has one.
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
        _ if from_mode == Mode::BeepTest => fl!(
            "mode-switch-out-of-beep-test",
            portal = portal_name_for_mode(to_mode)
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
    fn beep_test_to_hockey_uses_out_of_text() {
        assert_eq!(
            tenant_switch_text(GameSource::Portal, Mode::BeepTest, Mode::Hockey3V3),
            fl!("mode-switch-out-of-beep-test", portal = "UWH")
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

    fn indicator(health: HealthState) -> Option<PortalIndicatorState> {
        Some(PortalIndicatorState {
            health,
            ..Default::default()
        })
    }

    /// `(indicator, result_will_be_queued)` → advisory shown.
    #[test]
    fn game_end_advisory_table() {
        assert!(game_end_advisory_shown(indicator(HealthState::Red), true));
        // MANUAL with earlier results waiting: the tile shows, but this game's
        // result is not queued, so the advisory's promise would be false.
        assert!(!game_end_advisory_shown(indicator(HealthState::Red), false));
        for health in [HealthState::Green, HealthState::Yellow] {
            assert!(!game_end_advisory_shown(indicator(health), true));
        }
        assert!(!game_end_advisory_shown(None, true));
    }
}
