use super::fit_text::fit_text;
use super::game_info_table::{game_info_rows, render_game_info_table};
use super::*;
use iced::{
    Alignment, Element, Length,
    alignment::{Horizontal, Vertical},
    widget::{Space, button, column, container, mouse_area, row, text},
};
use uwh_common::{
    bundles::BlackWhiteBundle,
    color::Color as GameColor,
    config::Game as GameConfig,
    game_snapshot::{GamePeriod, GameSnapshot, PenaltyTime, TimeoutSnapshot},
    uwhportal::schedule::Schedule,
};

/// The projected lateness at which the DELAY indicator appears. Below a minute the
/// next game is, for practical purposes, starting on time: a slip that small is within
/// the noise of a single stoppage and there is nothing to act on.
const DELAY_SHOW_AT: std::time::Duration = std::time::Duration::from_secs(60);

/// Once showing, the indicator stays up until the lateness falls below this. The gap
/// between this and [`DELAY_SHOW_AT`] keeps a figure hovering near one minute from
/// making the indicator flicker on and off.
const DELAY_HIDE_BELOW: std::time::Duration = std::time::Duration::from_secs(30);

/// The largest figure the indicator shows: 99:59. Anything later still reads 99:59,
/// with no "+", so the label never grows wider than the space it is given.
const DELAY_CAP: std::time::Duration = std::time::Duration::from_secs(5999);

/// Whether the DELAY indicator should be up, given whether it was up at the last
/// check. With no figure (no next scheduled start known) it is down, which also clears
/// the memory. Once up it stays up down to [`DELAY_HIDE_BELOW`]; while down it needs
/// [`DELAY_SHOW_AT`] to appear.
pub(in super::super) fn delay_visible(
    was_showing: bool,
    behind: Option<std::time::Duration>,
) -> bool {
    match behind {
        None => false,
        Some(behind) if was_showing => behind >= DELAY_HIDE_BELOW,
        Some(behind) => behind >= DELAY_SHOW_AT,
    }
}

/// The DELAY label for a projected lateness, or `None` when the indicator should stay
/// blank (see [`delay_visible`]). When shown it is the whole figure, not the part above
/// a threshold, capped at [`DELAY_CAP`].
fn delay_label(was_showing: bool, behind: Option<std::time::Duration>) -> Option<String> {
    let behind = behind?;
    if delay_visible(was_showing, Some(behind)) {
        Some(time_string(behind.min(DELAY_CAP)))
    } else {
        None
    }
}

// View builder takes app-state slices; grouping into a context struct is a separate refactor across all view_builders. Filed as a Findings-Backlog item in AUDIT-PLAN.md (Unit 3, 2026-05-13).
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn build_main_view<'a>(
    data: ViewData<'_, '_>,
    game_config: &GameConfig,
    next_game_block: std::time::Duration,
    uses_remote: bool,
    schedule: Option<&Schedule>,
    track_fouls_and_warnings: bool,
    manual_alarm_enabled: bool,
    alarm_held: bool,
    behind_schedule: Option<std::time::Duration>,
    delay_was_showing: bool,
    last_game: Option<(GameNumber, BlackWhiteBundle<u8>)>,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        teams,
        portal_indicator,
        ..
    } = data;

    let behind_label = delay_label(delay_was_showing, behind_schedule);
    let time_button = make_game_time_button(
        snapshot,
        true,
        false,
        mode,
        clock,
        portal_indicator,
        behind_label,
    );

    let mut center_col = column![time_button]
        .spacing(SPACING)
        .width(Length::Fill)
        .height(Length::Fill);

    let make_warn_button = || {
        make_chrome_button(fl!("add-warning"))
            .style(blue_button)
            .width(Length::Fill)
            .on_press(Message::KeypadPage(KeypadPage::WarningAdd {
                origin: None,
                color: GameColor::Black,
                infraction: Infraction::Unknown,
                team_warning: false,
                ret_to_overview: false,
            }))
    };

    let make_foul_button = || {
        make_chrome_button(fl!("add-foul"))
            .style(orange_button)
            .width(Length::Fill)
            .on_press(Message::KeypadPage(KeypadPage::FoulAdd {
                origin: None,
                color: None,
                infraction: Infraction::Unknown,
                ret_to_overview: false,
            }))
    };

    if snapshot.timeout.is_some() {
        if track_fouls_and_warnings {
            center_col =
                center_col.push(row![make_foul_button(), make_warn_button()].spacing(SPACING));
        } else {
            let cancel_btn = match snapshot.timeout {
                Some(TimeoutSnapshot::Black(remaining))
                | Some(TimeoutSnapshot::White(remaining)) => {
                    if team_timeout_in_grace(game_config.team_timeout_duration, remaining) {
                        make_chrome_button(fl!("cancel-timeout"))
                            .style(orange_button)
                            .on_press(Message::CancelTimeout)
                    } else {
                        make_chrome_button(fl!("end-timeout"))
                            .style(red_button)
                            .on_press(Message::EndTimeout)
                    }
                }
                Some(TimeoutSnapshot::Ref(_)) => make_chrome_button(fl!("cancel-ref-timeout"))
                    .style(orange_button)
                    .on_press(Message::EndTimeout),
                Some(TimeoutSnapshot::PenaltyShot(_)) => make_chrome_button(fl!("cancel-pen-shot"))
                    .style(orange_button)
                    .on_press(Message::EndTimeout),
                // Unreachable: this block is guarded by `snapshot.timeout.is_some()`.
                None => make_chrome_button(fl!("end-timeout"))
                    .style(red_button)
                    .on_press(Message::EndTimeout),
            };
            center_col = center_col.push(cancel_btn);
        }
    } else {
        match snapshot.current_period {
            GamePeriod::BetweenGames
            | GamePeriod::HalfTime
            | GamePeriod::PreOvertime
            | GamePeriod::OvertimeHalfTime
            | GamePeriod::PreSuddenDeath => {
                // A blank next-game number means the selected court has no further
                // games: there is nothing to start until the operator picks a game in
                // Settings, so the button goes inactive (no on_press renders greyed).
                let nothing_to_start = snapshot.court_schedule_finished();
                let start_btn = make_chrome_button(fl!("start-now"))
                    .style(green_button)
                    .width(Length::Fill);
                let start_btn = if nothing_to_start {
                    start_btn
                } else {
                    start_btn.on_press(Message::StartPlayNow)
                };
                let mut start_warning_row = row![start_btn].spacing(SPACING);

                if track_fouls_and_warnings {
                    start_warning_row = start_warning_row.push(make_warn_button())
                }

                center_col = center_col.push(start_warning_row)
            }
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => {
                if track_fouls_and_warnings {
                    center_col = center_col
                        .push(row![make_foul_button(), make_warn_button()].spacing(SPACING))
                }
            }
        };
    }

    let max_num_warns = snapshot
        .warnings
        .iter()
        .map(|(_, w)| w.len())
        .max()
        .unwrap();

    if manual_alarm_enabled {
        // Red + tap prompt during active play with no timeout; blue + hold prompt everywhere else.
        // The button is always interactive while the feature is enabled.
        let is_active_play = matches!(
            (snapshot.current_period, snapshot.timeout),
            (
                GamePeriod::FirstHalf
                    | GamePeriod::SecondHalf
                    | GamePeriod::OvertimeFirstHalf
                    | GamePeriod::OvertimeSecondHalf
                    | GamePeriod::SuddenDeath,
                None,
            )
        );
        let alarm_label = if is_active_play {
            fl!("alarm")
        } else {
            fl!("hold-to-test")
        };
        let spacebar_label = if is_active_play {
            fl!("or-press-spacebar")
        } else {
            fl!("or-hold-spacebar")
        };
        let alarm_face_container = container(
            column![
                // The two lines are deliberately different sizes, so each fits
                // on its own rather than sharing one size.
                fit_text(alarm_label)
                    .size(SMALL_PLUS_TEXT)
                    .height(Length::Shrink),
                fit_text(spacebar_label)
                    .size(SMALL_TEXT)
                    .height(Length::Shrink),
            ]
            .align_x(Alignment::Center)
            .width(Length::Fill),
        )
        .style(match (is_active_play, alarm_held) {
            (true, true) => red_pressed_container,
            (true, false) => red_container,
            (false, true) => blue_pressed_container,
            (false, false) => blue_container,
        })
        .padding(PADDING)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

        let alarm_face: Element<'a, Message> = mouse_area(alarm_face_container)
            .on_press(Message::AlarmPressed)
            .on_release(Message::AlarmReleased)
            .into();

        if track_fouls_and_warnings {
            // Game Info stays a fixed-height label bar on top; the lower area is
            // split between the alarm (left) and the warnings panel (right).
            center_col = center_col.push(
                make_chrome_button(fl!("game-info"))
                    .style(light_gray_button)
                    .on_press(Message::ShowGameDetails),
            );

            let warnings_zone = button(
                column![
                    fit_text(fl!("fouls-and-warnings")).height(Length::Shrink),
                    row(snapshot.warnings.iter().map(|(color, warns)| column(
                        warns
                            .iter()
                            .rev()
                            .take(10)
                            .map(
                                |warning| make_warning_container(warning, Some(color), false)
                                    .into()
                            )
                    )
                    .spacing(1)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()))
                    .spacing(SPACING),
                ]
                .spacing(0)
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(light_gray_button)
            .on_press(Message::ShowWarnings);

            center_col = center_col.push(
                row![alarm_face, warnings_zone]
                    .spacing(SPACING)
                    .height(Length::Fill),
            );
        } else {
            // No warnings to show: the game-info table and the alarm button each
            // fill ~half the space below the clock (roughly equal height). The table
            // reuses the same helpers as the alarm-disabled branch below.
            center_col = center_col.push(
                button(
                    container(render_game_info_table(game_info_rows(
                        snapshot,
                        game_config,
                        mode,
                        next_game_block,
                        uses_remote,
                        schedule,
                        teams,
                        last_game,
                    )))
                    .align_y(Vertical::Top)
                    .height(Length::Fill)
                    .width(Length::Fill),
                )
                .padding(PADDING)
                .style(light_gray_button)
                .height(Length::Fill)
                .width(Length::Fill)
                .on_press(Message::ShowGameDetails),
            );
            center_col = center_col.push(alarm_face);
        }
    } else {
        // Original behavior: game info area + optional warnings panel
        // Centering via container wrapper rather than text.align_y avoids
        // the iced 0.13 paragraph-cache stale-position bug; same fix
        // applied in commit 8a8d018 for make_multi_label_button.
        center_col = center_col.push(if max_num_warns < 4 {
            button(
                container(render_game_info_table(game_info_rows(
                    snapshot,
                    game_config,
                    mode,
                    next_game_block,
                    uses_remote,
                    schedule,
                    teams,
                    last_game,
                )))
                .align_y(Vertical::Top)
                .height(Length::Fill)
                .width(Length::Fill),
            )
            .padding(PADDING)
            .style(light_gray_button)
            .height(Length::FillPortion(2))
            .width(Length::Fill)
            .on_press(Message::ShowGameDetails)
        } else {
            button(
                container(
                    text(
                        config_string_game_num(snapshot, uses_remote, schedule.map(|s| &s.games)).0,
                    )
                    .size(SMALL_TEXT)
                    .align_x(Horizontal::Left)
                    .width(Length::Fill),
                )
                .center_y(Length::Fill)
                .width(Length::Fill),
            )
            .padding(PADDING)
            .style(light_gray_button)
            .width(Length::Fill)
            .on_press(Message::ShowGameDetails)
        });

        if track_fouls_and_warnings {
            center_col = center_col.push(
                button(
                    column![
                        text(fl!("fouls-and-warnings"))
                            .align_y(Vertical::Top)
                            .align_x(Horizontal::Center)
                            .width(Length::Fill),
                        row(snapshot.warnings.iter().map(|(color, warns)| column(
                            warns
                                .iter()
                                .rev()
                                .take(10)
                                .map(
                                    |warning| make_warning_container(warning, Some(color), false)
                                        .into()
                                )
                        )
                        .spacing(1)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into()))
                        .spacing(SPACING),
                    ]
                    .spacing(0)
                    .width(Length::Fill)
                    .height(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .style(light_gray_button)
                .on_press(Message::ShowWarnings),
            )
        }
    }

    let make_penalty_button = |snapshot: &GameSnapshot, color: GameColor| {
        let penalties = &snapshot.penalties[color];

        let time = penalties
            .iter()
            .filter_map(|penalty| match penalty.time {
                PenaltyTime::Seconds(s) if s != 0 => Some(s),
                PenaltyTime::Seconds(_) => None,
                PenaltyTime::TotalDismissal => None,
            })
            .min();

        let make_penalties_red = if snapshot.timeout.is_none() {
            if let Some(t) = time {
                t <= 10 && (t % 2 == 0) && (t != 0)
            } else {
                false
            }
        } else {
            false
        };

        let button_style = if make_penalties_red {
            red_button
        } else {
            match color {
                GameColor::Black => black_button,
                GameColor::White => white_button,
            }
        };

        button(
            column![
                text(fl!("penalties"))
                    .align_y(Vertical::Center)
                    .align_x(Horizontal::Center)
                    .width(Length::Fill),
                text(penalty_string(penalties))
                    .align_y(Vertical::Top)
                    .align_x(Horizontal::Left)
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(SPACING)
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .padding(PADDING)
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(Message::PenaltyOverview)
        .style(button_style)
    };

    let mut black_score_btn = button(
        column![
            text(fl!("dark-team-name-caps")),
            text(snapshot.scores.black.to_string()).size(LARGE_TEXT),
        ]
        .align_x(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(PADDING)
    .width(Length::Fill)
    .height(Length::Fixed(MIN_BUTTON_SIZE + SMALL_PLUS_TEXT + PADDING))
    .style(black_button);

    let mut black_new_score_btn =
        make_multi_label_button((fl!("dark-score-line-1"), fl!("dark-score-line-2")))
            .style(black_button);

    let mut white_score_btn = button(
        column![
            text(fl!("light-team-name-caps")),
            text(snapshot.scores.white.to_string()).size(LARGE_TEXT),
        ]
        .align_x(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(PADDING)
    .width(Length::Fill)
    .height(Length::Fixed(MIN_BUTTON_SIZE + SMALL_PLUS_TEXT + PADDING))
    .style(white_button);

    let mut white_new_score_btn =
        make_multi_label_button((fl!("light-score-line-1"), fl!("light-score-line-2")))
            .style(white_button);

    if snapshot.current_period != GamePeriod::BetweenGames {
        black_score_btn = black_score_btn.on_press(Message::EditScores);
        black_new_score_btn = black_new_score_btn.on_press(Message::AddNewScore(GameColor::Black));
        white_score_btn = white_score_btn.on_press(Message::EditScores);
        white_new_score_btn = white_new_score_btn.on_press(Message::AddNewScore(GameColor::White));
    }

    let black_col = column![
        black_score_btn,
        black_new_score_btn,
        make_penalty_button(snapshot, GameColor::Black),
    ]
    .spacing(SPACING)
    .align_x(Alignment::Center)
    .width(Length::Fill);

    let white_col = column![
        white_score_btn,
        white_new_score_btn,
        make_penalty_button(snapshot, GameColor::White),
    ]
    .spacing(SPACING)
    .align_x(Alignment::Center)
    .width(Length::Fill);

    row![
        row![
            black_col,
            Space::with_width(Length::Fixed(3.0 * SPACING / 4.0)),
        ]
        .width(Length::Fill)
        .spacing(0),
        row![
            Space::with_width(Length::Fixed(SPACING / 4.0)),
            center_col,
            Space::with_width(Length::Fixed(SPACING / 4.0)),
        ]
        .width(Length::FillPortion(2))
        .spacing(0),
        row![
            Space::with_width(Length::Fixed(3.0 * SPACING / 4.0)),
            white_col,
        ]
        .width(Length::Fill)
        .spacing(0),
    ]
    .spacing(0)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn delay_label_is_blank_when_not_behind() {
        assert_eq!(delay_label(false, Some(Duration::ZERO)), None);
        assert_eq!(delay_label(true, Some(Duration::ZERO)), None);
        // No next scheduled start known (last game, nothing scheduled): blank.
        assert_eq!(delay_label(false, None), None);
        assert_eq!(delay_label(true, None), None);
    }

    #[test]
    fn delay_hidden_below_one_minute_when_not_showing() {
        assert_eq!(delay_label(false, Some(Duration::from_secs(59))), None);
        // The sub-second case the engine's rounding used to guard against: without a
        // threshold this would light the indicator and print "0:00".
        assert_eq!(delay_label(false, Some(Duration::from_millis(500))), None);
    }

    #[test]
    fn delay_appears_at_one_minute() {
        assert_eq!(
            delay_label(false, Some(Duration::from_secs(60))),
            Some("1:00".to_string())
        );
    }

    #[test]
    fn delay_stays_down_to_thirty_seconds_once_showing() {
        assert_eq!(
            delay_label(true, Some(Duration::from_secs(30))),
            Some("0:30".to_string())
        );
        assert_eq!(
            delay_label(true, Some(Duration::from_secs(45))),
            Some("0:45".to_string())
        );
    }

    #[test]
    fn delay_hides_at_twenty_nine_seconds() {
        assert_eq!(delay_label(true, Some(Duration::from_secs(29))), None);
    }

    #[test]
    fn delay_shows_the_whole_figure() {
        assert_eq!(
            delay_label(false, Some(Duration::from_secs(90))),
            Some("1:30".to_string())
        );
    }

    #[test]
    fn delay_capped_at_99_59() {
        assert_eq!(
            delay_label(true, Some(Duration::from_secs(100 * 60))),
            Some("99:59".to_string())
        );
        assert_eq!(
            delay_label(true, Some(Duration::from_secs(70 * 24 * 60 * 60))),
            Some("99:59".to_string())
        );
    }

    #[test]
    fn delay_memory_resets_when_blank() {
        // A blank figure clears the memory, so the next figure must reach a full
        // minute again before the indicator reappears.
        assert!(!delay_visible(true, None));
        assert!(!delay_visible(false, Some(Duration::from_secs(45))));
    }
}
