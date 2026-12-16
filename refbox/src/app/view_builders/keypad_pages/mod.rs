use super::{
    fit_text::fit_text,
    theme::{MEDIUM_TEXT, MIN_BUTTON_SIZE, PADDING, SPACING},
    *,
};
use crate::config::Config;
use iced::{
    Length,
    alignment::{Horizontal, Vertical},
    widget::{
        button,
        button::Button,
        column, container, row,
        svg::{self, Svg},
        text,
    },
};
use uwh_common::bundles::BlackWhiteBundle;
use uwh_common::color::Color as GameColor;

mod score_add;
use score_add::*;

mod penalty_edit;
use penalty_edit::*;

mod game_number_edit;
use game_number_edit::*;

mod team_timeout_edit;
use team_timeout_edit::*;

mod foul_add;
pub(crate) use foul_add::foul_player_number;
use foul_add::*;

mod warning_add;
use warning_add::*;
pub(crate) use warning_add::{initial_team_warning, team_warning_toggle_allowed};

mod player_grid;
pub(crate) use player_grid::number_after_team_tap;
use player_grid::*;

mod portal_login;
use portal_login::*;

/// What a page held when it was opened, for the pages that compare against it to
/// tell whether anything has changed.
pub(in super::super) struct KeypadOriginals<'a> {
    /// The game number and the court count.
    pub game: Option<(String, u8)>,
    /// The team-timeout length, whether it is counted per half, and the count.
    pub timeouts: Option<(std::time::Duration, bool, u32)>,
    /// An existing penalty, foul or warning; see `entry_unchanged`.
    pub entry: Option<&'a (KeypadPage, u32)>,
}

/// What the footer of a page that can edit an existing entry depends on.
#[derive(Debug, Clone, Copy)]
struct EntryFooter {
    /// The entry is already in the list, so it can be deleted.
    existing: bool,
    /// See `entry_unchanged`.
    unchanged: bool,
}

/// What an entry page is compared against while it is open. `is_deleted` is `None`
/// when the page does not hold an existing entry. An entry marked deleted is not
/// compared: applying it unchanged restores it, so it always has something to apply.
pub(crate) fn entry_to_compare(
    page: KeypadPage,
    player_num: u32,
    is_deleted: Option<bool>,
) -> Option<(KeypadPage, u32)> {
    (is_deleted == Some(false)).then_some((page, player_num))
}

/// Whether an existing penalty, foul or warning still reads as it did when it was
/// opened, so there is nothing to apply. `opened` is `None` for a new entry and
/// for one marked deleted, which always have something to apply.
pub(crate) fn entry_unchanged(
    opened: Option<&(KeypadPage, u32)>,
    page: &KeypadPage,
    player_num: u32,
) -> bool {
    opened == Some(&(*page, player_num))
}

pub(in super::super) fn build_keypad_page<'a>(
    data: ViewData<'_, '_>,
    page: KeypadPage,
    player_num: u32,
    config: &Config,
    originals: KeypadOriginals<'_>,
    rosters: &BlackWhiteBundle<Vec<u8>>,
) -> Element<'a, Message> {
    let track_fouls_and_warnings = config.fouls_tracked();
    let force_keypad_numbers = config.keypad_numbers_forced();
    let collect_scorer_cap_num = config.collect_scorer_cap_num;

    let ViewData {
        snapshot,
        mode,
        source,
        clock,
        portal_indicator,
        ..
    } = data;

    // Single source of truth for every question the panel asks about this page.
    let role = panel_role(&page, collect_scorer_cap_num);
    let enabled = role.is_enabled();

    // The team-timeout settings page does not use the shared number pad; it
    // renders as a full-width panel below the game-time bar.
    if let KeypadPage::TeamTimeouts(dur, per_half) = &page {
        let (dur, per_half) = (*dur, *per_half);
        return column![
            make_game_time_button(snapshot, false, false, mode, clock, portal_indicator, None),
            make_team_timeout_edit_page(dur, per_half, player_num, originals.timeouts),
        ]
        .spacing(SPACING)
        .height(Length::Fill)
        .into();
    }

    // An empty slice means "no usable roster": the number pad is shown, exactly
    // as it is today. That covers the portal being off, an unassigned team slot,
    // a fetch that never succeeded, a roster with no cap numbers — and every
    // page that names no team, since those roles carry no colour.
    const NO_ROSTER: &[u8] = &[];
    let panel_numbers: &[u8] = match role {
        PanelRole::Player(color) => &rosters[color],
        PanelRole::TeamEntry | PanelRole::NotPlayer => NO_ROSTER,
    };

    let unchanged = entry_unchanged(originals.entry, &page, player_num);

    column![
        make_game_time_button(snapshot, false, false, mode, clock, portal_indicator, None),
        row![
            container(
                if show_grid(panel_numbers, mode, player_num, force_keypad_numbers) {
                    make_player_grid(
                        make_panel_label(&page, role, player_num),
                        role,
                        panel_numbers,
                        mode,
                        player_num,
                        enabled,
                    )
                } else {
                    make_number_pad(&page, role, player_num, enabled)
                }
            )
            .style(if enabled {
                light_gray_container
            } else {
                disabled_container
            })
            .padding(PADDING)
            // Fixed to the pad's own width (3 columns of MIN_BUTTON_SIZE) so the
            // panel is the same box whichever child it holds, and the footer
            // buttons cannot shift sideways when a page shows a grid for one
            // team and the pad for the other.
            .width(Length::Fixed(PANEL_ROW_WIDTH + 2.0 * PADDING))
            // The player pages get a full-height panel so the box is the same
            // height whether it holds the grid or the pad (and, in Rugby, so the
            // grid's rows can share it). The pad-only pages stay content-sized.
            .height(if role.is_player_page() {
                Length::Fill
            } else {
                Length::Shrink
            }),
            match page {
                KeypadPage::AddScore {
                    color, team_score, ..
                } => make_score_add_page(color, team_score, player_num),
                KeypadPage::Penalty(origin, color, kind, foul) => {
                    make_penalty_edit_page(
                        EntryFooter {
                            existing: origin.is_some(),
                            unchanged,
                        },
                        color,
                        kind,
                        mode,
                        track_fouls_and_warnings,
                        foul,
                        player_num,
                    )
                }
                KeypadPage::GameNumber(courts) =>
                    make_game_number_edit_page(player_num, courts, originals.game),
                KeypadPage::TeamTimeouts(_, _) => {
                    unreachable!("TeamTimeouts is handled by the early return above")
                }
                KeypadPage::FoulAdd {
                    origin,
                    color,
                    infraction,
                    ret_to_overview,
                } => make_foul_add_page(
                    origin,
                    color,
                    infraction,
                    ret_to_overview,
                    player_num,
                    unchanged,
                ),
                KeypadPage::WarningAdd {
                    origin,
                    color,
                    infraction,
                    team_warning,
                    ret_to_overview,
                } => make_warning_add_page(
                    EntryFooter {
                        existing: origin.is_some(),
                        unchanged,
                    },
                    color,
                    infraction,
                    team_warning,
                    ret_to_overview,
                    player_num,
                    team_warning_toggle_allowed(collect_scorer_cap_num),
                ),
                KeypadPage::PortalLogin(id, requested) => {
                    make_portal_login_page(id, requested, player_num, mode, source)
                }
            }
        ]
        .spacing(SPACING)
        .height(Length::Fill),
    ]
    .spacing(SPACING)
    .height(Length::Fill)
    .into()
}

/// What the left-hand panel is being asked for on a page.
///
/// Everything the panel needs to decide — whether it is enabled, whose roster
/// it shows, and whether it is full height with its buttons under the title —
/// derives from this one value. Keeping them separate let them drift: three
/// places each re-deriving "is this a player page" from the page variants is
/// three places to update when a variant is added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelRole {
    /// Asks which player, with a team selected. Shows that team's grid, or the
    /// pad when there is no usable roster for them.
    Player(GameColor),
    /// Asks which player, but this entry belongs to no player — an "equal"
    /// foul, or a team warning. The panel is greyed out.
    TeamEntry,
    /// Not about a player at all: game number, timeouts per half, portal login.
    /// Free digit entry, always enabled, panel sized to its contents.
    NotPlayer,
}

impl PanelRole {
    /// A page that asks which player, whether or not one is currently named.
    /// These panels are full height with their buttons directly under the title,
    /// so the grid and the pad cannot disagree about where the buttons sit.
    fn is_player_page(self) -> bool {
        matches!(self, Self::Player(_) | Self::TeamEntry)
    }

    /// The panel greys out only where the entry has no player to name.
    fn is_enabled(self) -> bool {
        !matches!(self, Self::TeamEntry)
    }
}

/// The panel's title row: three keypad buttons wide, plus the two gaps between
/// them. The panel's own box is this and its padding; the row's label and value
/// divide it between them. One definition, because `fit_text`'s tests assert on
/// this geometry too and a second copy would go stale silently.
pub(in super::super) const PANEL_ROW_WIDTH: f32 = 3.0 * MIN_BUTTON_SIZE + 2.0 * SPACING;

/// The title row's value when no individual player is named, or no game number
/// is entered. Deliberately a glyph rather than a translated word — see
/// `panel_value`.
const NO_PLAYER_VALUE: &str = "-";

/// Shown at the right of the panel's title row: the number entered, or
/// `NO_PLAYER_VALUE` where no individual player is named or no game number is
/// entered.
///
/// A glyph rather than a word for two reasons. It needs no translation, and one
/// narrow character cannot overflow the fixed-width title row — a translated
/// "TEAM" could, since German "MANNSCHAFT" at `MEDIUM_TEXT` is most of the row
/// on its own.
///
/// Which pages name a player comes from `PanelRole`, so it cannot drift from
/// `panel_role`, the single source of truth for that. On the Game Number page
/// `0` means no number. The other non-player pages keep their real digits,
/// including `0`: zero timeouts per half is a legitimate setting, and the login
/// page opens at `0`.
fn panel_value(page: &KeypadPage, role: PanelRole, player_num: u32) -> String {
    let zero_is_no_number = role.is_player_page() || matches!(page, KeypadPage::GameNumber(_));
    if zero_is_no_number && player_num == 0 {
        NO_PLAYER_VALUE.to_string()
    } else {
        player_num.to_string()
    }
}

/// The longest value the title row can ever be asked to show on this page.
///
/// The value's box is reserved for this rather than fitted to what is on screen,
/// so the digits keep one size and one position from the first keystroke to the
/// last. `max_val` is what the keypad clamps entry to, so its digits are the
/// most the row can ever hold; every bundled font gives all ten digits the same
/// advance, so only how many there are matters, not which. `NO_PLAYER_VALUE` is
/// one narrow character and cannot exceed it.
fn widest_panel_value(page: &KeypadPage) -> String {
    page.max_val().to_string()
}

/// With cap numbers off (`collect_scorer_cap_num == false`) fouls and warnings
/// name no player, so their panel greys like an equal foul's. Goals and
/// penalties are not affected.
fn panel_role(page: &KeypadPage, collect_scorer_cap_num: bool) -> PanelRole {
    match page {
        // A team goal names no individual, so it takes the same greyed panel an
        // equal foul and a team warning do. So does a goal with no team tapped yet:
        // a cap number means nothing without a team.
        KeypadPage::AddScore {
            color, team_score, ..
        } => match color {
            Some(color) if !*team_score => PanelRole::Player(*color),
            _ => PanelRole::TeamEntry,
        },
        KeypadPage::Penalty(_, color, _, _) => PanelRole::Player(*color),
        KeypadPage::FoulAdd { .. } | KeypadPage::WarningAdd { .. } if !collect_scorer_cap_num => {
            PanelRole::TeamEntry
        }
        KeypadPage::FoulAdd { color, .. } => match color {
            Some(color) => PanelRole::Player(*color),
            None => PanelRole::TeamEntry,
        },
        KeypadPage::WarningAdd {
            color,
            team_warning,
            ..
        } => {
            if *team_warning {
                PanelRole::TeamEntry
            } else {
                PanelRole::Player(*color)
            }
        }
        KeypadPage::GameNumber(_)
        | KeypadPage::TeamTimeouts(_, _)
        | KeypadPage::PortalLogin(_, _) => PanelRole::NotPlayer,
    }
}

/// The panel's title row: the page's own label on the left, the value being
/// entered or selected on the right.
///
/// The grid and the pad share it rather than each wording their own title. Two
/// reasons: the `player-number` label is a two-line phrase ending in a colon in
/// every locale, so it only reads correctly with the value beside it; and a
/// shared row is the same box whichever child the panel holds, so no text moves
/// when the operator toggles to a team the grid cannot be shown for.
fn make_panel_label<'a>(
    page: &KeypadPage,
    role: PanelRole,
    player_num: u32,
) -> Element<'a, Message> {
    row![
        // The value takes the width the *longest* value this page can hold needs
        // and the label takes what is left. iced lays `Shrink` children out
        // before filling ones, so the value has first claim however it is
        // ordered here -- and because that claim is fixed by `shared_with`
        // rather than by the digits currently on screen, neither box moves as
        // the operator types. A rigid share each looked fairer but was not: two
        // fifths of the 283px row is 113px, which a six-digit portal login code
        // overflows at `MEDIUM_TEXT`, so the code shrank on its sixth keystroke
        // while most of the label's three fifths sat empty beside it.
        //
        // Both halves are `fit_text` because the row has no spare height to give
        // a third line: it is about 75px, two lines of the default 29px text at
        // iced's 1.3 line height, and `player_grid.rs` sizes its rows against
        // that budget. The row's own height is `Shrink`, so a plain `text()`
        // wrapping onto a third line would not be trimmed -- it would make the
        // row taller and push the number pad off the bottom of a panel that
        // already fills 463px of its 465px. Shrinking is the only thing that
        // helps.
        //
        // The row is spaced so the label cannot end flush against the digits.
        // Without it the two boxes abut, and a label that needs all of its own
        // box -- Indonesian "PERTANDINGAN:" and Malay "PERLAWANAN:" both do --
        // ends within a couple of pixels of the value, which reads as one
        // run-together string.
        fit_text(page.text())
            .align_x(Horizontal::Left)
            .width(Length::Fill)
            .height(Length::Shrink),
        fit_text(panel_value(page, role, player_num))
            .size(MEDIUM_TEXT)
            .shared_with(vec![widest_panel_value(page)])
            .align_x(Horizontal::Right)
            .width(Length::Shrink)
            .height(Length::Shrink),
    ]
    .spacing(SPACING)
    // Anchored to the bottom, not the top. The two halves are deliberately
    // different sizes -- the value is `MEDIUM_TEXT`, the label the app default
    // -- and the taller line box carries proportionally more empty space above
    // its glyphs, so anchoring both at the top left their baselines about 9px
    // apart and the label looking as though it floated. Bottom-anchored the
    // difference is just the two descents, under 3px in every bundled font, and
    // on the pages whose label is two lines the value now lands beside the
    // *last* one, so "PLAYER / NUMBER:" reads as one phrase with its number.
    // iced 0.13 has no baseline alignment in a row, so this is as close as it
    // gets without hardcoding each font's ascent.
    .align_y(Vertical::Bottom)
    .width(Length::Fixed(PANEL_ROW_WIDTH))
    .into()
}

fn make_number_pad<'a>(
    page: &KeypadPage,
    role: PanelRole,
    player_num: u32,
    enabled: bool,
) -> Element<'a, Message> {
    let setup_keypad_button =
        |button: Button<'a, Message>, message: Message| -> Button<'a, Message> {
            let button = if enabled {
                button.on_press(message)
            } else {
                button
            };
            button.style(blue_button)
        };

    let label = make_panel_label(page, role, player_num);

    let digits = column![
        row![
            setup_keypad_button(
                make_small_button("7", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Seven,)
            ),
            setup_keypad_button(
                make_small_button("8", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Eight,)
            ),
            setup_keypad_button(
                make_small_button("9", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Nine,)
            ),
        ]
        .spacing(SPACING),
        row![
            setup_keypad_button(
                make_small_button("4", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Four,)
            ),
            setup_keypad_button(
                make_small_button("5", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Five,)
            ),
            setup_keypad_button(
                make_small_button("6", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Six,)
            ),
        ]
        .spacing(SPACING),
        row![
            setup_keypad_button(
                make_small_button("1", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::One,)
            ),
            setup_keypad_button(
                make_small_button("2", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Two,)
            ),
            setup_keypad_button(
                make_small_button("3", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Three,)
            ),
        ]
        .spacing(SPACING),
        row![
            setup_keypad_button(
                make_small_button("0", MEDIUM_TEXT),
                Message::KeypadButtonPress(KeypadButton::Zero),
            ),
            setup_keypad_button(
                button(
                    container(
                        Svg::new(svg::Handle::from_memory(
                            &include_bytes!("../../../../resources/backspace.svg")[..],
                        ))
                        .style(if enabled { white_svg } else { disabled_svg })
                        .height(Length::Fixed(MEDIUM_TEXT * 1.2)),
                    )
                    .style(transparent_container)
                    .center(Length::Fill),
                )
                .width(Length::Fixed(2.0 * MIN_BUTTON_SIZE + SPACING))
                .height(Length::Fixed(MIN_BUTTON_SIZE)),
                Message::KeypadButtonPress(KeypadButton::Delete,)
            ),
        ]
        .spacing(SPACING),
    ]
    .spacing(SPACING);

    // Directly under the title, as in `make_player_grid`. The player pages swap
    // between this pad and the grid as the operator toggles teams, so both start
    // at the same height and nothing moves under their finger.
    column![label, digits].spacing(SPACING).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn penalty(color: GameColor, kind: PenaltyKind, infraction: Infraction) -> KeypadPage {
        KeypadPage::Penalty(Some((GameColor::Black, 0)), color, kind, infraction)
    }

    fn foul(color: Option<GameColor>, infraction: Infraction) -> KeypadPage {
        KeypadPage::FoulAdd {
            origin: Some((Some(GameColor::Black), 0)),
            color,
            infraction,
            ret_to_overview: true,
        }
    }

    fn warning(color: GameColor, infraction: Infraction, team_warning: bool) -> KeypadPage {
        KeypadPage::WarningAdd {
            origin: Some((GameColor::Black, 0)),
            color,
            infraction,
            team_warning,
            ret_to_overview: true,
        }
    }

    #[test]
    fn a_new_entry_is_never_unchanged() {
        let pages = [
            KeypadPage::AddScore {
                color: Some(GameColor::Black),
                team_score: false,
                confirming: false,
            },
            KeypadPage::Penalty(
                None,
                GameColor::Black,
                PenaltyKind::OneMinute,
                Infraction::Unknown,
            ),
            KeypadPage::FoulAdd {
                origin: None,
                color: None,
                infraction: Infraction::Unknown,
                ret_to_overview: false,
            },
            KeypadPage::WarningAdd {
                origin: None,
                color: GameColor::Black,
                infraction: Infraction::Unknown,
                team_warning: false,
                ret_to_overview: false,
            },
        ];
        for page in pages {
            assert!(!entry_unchanged(None, &page, 0), "{page:?}");
            assert!(!entry_unchanged(None, &page, 7), "{page:?}");
        }
    }

    /// A deleted entry opened and applied as it stands must count as changed, or DONE
    /// would close the page and leave the entry deleted.
    #[test]
    fn only_an_existing_entry_not_marked_deleted_is_compared() {
        let page = penalty(
            GameColor::Black,
            PenaltyKind::OneMinute,
            Infraction::StickInfringement,
        );
        assert_eq!(entry_to_compare(page, 7, Some(false)), Some((page, 7)));
        assert_eq!(entry_to_compare(page, 7, Some(true)), None);
        assert_eq!(entry_to_compare(page, 7, None), None);

        let deleted = entry_to_compare(page, 7, Some(true));
        assert!(!entry_unchanged(deleted.as_ref(), &page, 7));
    }

    /// Each field differing on its own is a change, and the page as it was opened
    /// is unchanged again: the comparison is against what was opened, not a
    /// record of taps.
    #[test]
    fn an_existing_entry_is_unchanged_only_while_it_matches_what_was_opened() {
        use GameColor::{Black, White};
        use Infraction::{Obstruction, StickInfringement};
        use PenaltyKind::{OneMinute, TwoMinute};

        let cases = [
            (
                penalty(Black, OneMinute, StickInfringement),
                vec![
                    penalty(White, OneMinute, StickInfringement),
                    penalty(Black, TwoMinute, StickInfringement),
                    penalty(Black, OneMinute, Obstruction),
                ],
            ),
            (
                foul(Some(Black), StickInfringement),
                vec![
                    foul(Some(White), StickInfringement),
                    foul(None, StickInfringement),
                    foul(Some(Black), Obstruction),
                ],
            ),
            (
                warning(Black, StickInfringement, false),
                vec![
                    warning(White, StickInfringement, false),
                    warning(Black, Obstruction, false),
                    warning(Black, StickInfringement, true),
                ],
            ),
        ];

        for (page, changed_pages) in cases {
            let opened = (page, 7);
            assert!(entry_unchanged(Some(&opened), &page, 7), "{page:?}");
            assert!(!entry_unchanged(Some(&opened), &page, 8), "{page:?}");
            assert!(!entry_unchanged(Some(&opened), &page, 0), "{page:?}");
            for changed in changed_pages {
                assert!(
                    !entry_unchanged(Some(&opened), &changed, 7),
                    "{page:?} -> {changed:?}"
                );
            }
        }
    }

    /// The three questions the panel asks, for every page variant. `panel_role`
    /// is the single source of truth for all of them, so a wrong arm here greys
    /// the wrong panel or shows the wrong team's roster.
    #[test]
    fn panel_role_per_page() {
        let cases: &[(KeypadPage, PanelRole)] = &[
            (
                KeypadPage::AddScore {
                    color: Some(GameColor::Black),
                    team_score: false,
                    confirming: false,
                },
                PanelRole::Player(GameColor::Black),
            ),
            // A team goal names nobody, so it greys the panel like a team
            // warning does.
            (
                KeypadPage::AddScore {
                    color: Some(GameColor::Black),
                    team_score: true,
                    confirming: false,
                },
                PanelRole::TeamEntry,
            ),
            // No team tapped yet: a cap number would mean nothing, whatever
            // TEAM SCORE is set to.
            (
                KeypadPage::AddScore {
                    color: None,
                    team_score: false,
                    confirming: true,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::AddScore {
                    color: None,
                    team_score: true,
                    confirming: true,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::Penalty(
                    None,
                    GameColor::White,
                    PenaltyKind::OneMinute,
                    Infraction::Unknown,
                ),
                PanelRole::Player(GameColor::White),
            ),
            // An individual foul names a team; an "equal" foul names none.
            (
                KeypadPage::FoulAdd {
                    origin: None,
                    color: Some(GameColor::Black),
                    infraction: Infraction::Unknown,
                    ret_to_overview: false,
                },
                PanelRole::Player(GameColor::Black),
            ),
            (
                KeypadPage::FoulAdd {
                    origin: None,
                    color: None,
                    infraction: Infraction::Unknown,
                    ret_to_overview: false,
                },
                PanelRole::TeamEntry,
            ),
            // A warning carries a colour either way, so it is `team_warning`
            // that decides whether a player is being named.
            (
                KeypadPage::WarningAdd {
                    origin: None,
                    color: GameColor::White,
                    infraction: Infraction::Unknown,
                    team_warning: false,
                    ret_to_overview: false,
                },
                PanelRole::Player(GameColor::White),
            ),
            (
                KeypadPage::WarningAdd {
                    origin: None,
                    color: GameColor::White,
                    infraction: Infraction::Unknown,
                    team_warning: true,
                    ret_to_overview: false,
                },
                PanelRole::TeamEntry,
            ),
            (KeypadPage::GameNumber(1), PanelRole::NotPlayer),
            (
                KeypadPage::TeamTimeouts(std::time::Duration::from_secs(60), true),
                PanelRole::NotPlayer,
            ),
            (KeypadPage::PortalLogin(0, false), PanelRole::NotPlayer),
        ];

        for (page, expected) in cases {
            assert_eq!(panel_role(page, true), *expected, "wrong role for {page:?}");
        }

        // With cap numbers off, fouls and warnings name no player, so their
        // panel greys like an equal foul's. Goals and penalties are unchanged.
        let cap_off_cases: &[(KeypadPage, PanelRole)] = &[
            (
                KeypadPage::FoulAdd {
                    origin: None,
                    color: Some(GameColor::Black),
                    infraction: Infraction::Unknown,
                    ret_to_overview: false,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::FoulAdd {
                    origin: None,
                    color: None,
                    infraction: Infraction::Unknown,
                    ret_to_overview: false,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::WarningAdd {
                    origin: None,
                    color: GameColor::White,
                    infraction: Infraction::Unknown,
                    team_warning: false,
                    ret_to_overview: false,
                },
                PanelRole::TeamEntry,
            ),
            // Saved warnings, opened from the overview, are greyed too.
            (
                KeypadPage::WarningAdd {
                    origin: Some((GameColor::Black, 0)),
                    color: GameColor::Black,
                    infraction: Infraction::Unknown,
                    team_warning: true,
                    ret_to_overview: true,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::WarningAdd {
                    origin: Some((GameColor::White, 0)),
                    color: GameColor::White,
                    infraction: Infraction::Unknown,
                    team_warning: false,
                    ret_to_overview: true,
                },
                PanelRole::TeamEntry,
            ),
            (
                KeypadPage::Penalty(
                    None,
                    GameColor::White,
                    PenaltyKind::OneMinute,
                    Infraction::Unknown,
                ),
                PanelRole::Player(GameColor::White),
            ),
            (
                KeypadPage::AddScore {
                    color: Some(GameColor::Black),
                    team_score: false,
                    confirming: false,
                },
                PanelRole::Player(GameColor::Black),
            ),
        ];

        for (page, expected) in cap_off_cases {
            assert_eq!(
                panel_role(page, false),
                *expected,
                "wrong role with cap numbers off for {page:?}"
            );
        }
    }

    /// The value's box is reserved for `widest_panel_value`, so nothing a page
    /// can actually show may be longer than that. If it could, the digits would
    /// shrink on the keystroke that overflowed the box -- the very thing the
    /// reservation exists to prevent. Character counts stand in for widths here
    /// because every bundled font gives all ten digits the same advance, and the
    /// only non-digit the row shows is the narrower `NO_PLAYER_VALUE`.
    ///
    /// The bound is `max_val`, which is what the keypad clamps *entry* to — and
    /// what makes this list safe to hand-maintain: `max_val` matches the page
    /// enum exhaustively, so a new variant is a compile error there and its
    /// reservation follows automatically.
    ///
    /// A page can still be *opened* on a value above the cap: `next_game_number`
    /// increments without one, so a manual game number of 9999 becomes "10000"
    /// and seeds the GameNumber keypad with five digits against four digits of
    /// reserved room. `fit_text` contains that by shrinking the digits into the
    /// room reserved rather than widening the box, so the label keeps its share
    /// either way; clamping the seed instead would silently renumber the
    /// operator's game. `TeamTimeouts` is absent because its page does not use
    /// this row.
    #[test]
    fn nothing_a_page_can_show_is_longer_than_the_value_width_reserved_for_it() {
        let pages = [
            KeypadPage::AddScore {
                color: Some(GameColor::Black),
                team_score: false,
                confirming: false,
            },
            KeypadPage::AddScore {
                color: Some(GameColor::Black),
                team_score: true,
                confirming: false,
            },
            KeypadPage::Penalty(
                None,
                GameColor::White,
                PenaltyKind::OneMinute,
                Infraction::Unknown,
            ),
            KeypadPage::FoulAdd {
                origin: None,
                color: Some(GameColor::Black),
                infraction: Infraction::Unknown,
                ret_to_overview: false,
            },
            KeypadPage::WarningAdd {
                origin: None,
                color: GameColor::White,
                infraction: Infraction::Unknown,
                team_warning: true,
                ret_to_overview: false,
            },
            KeypadPage::GameNumber(1),
            KeypadPage::PortalLogin(0, false),
        ];

        for page in pages {
            let reserved = widest_panel_value(&page);
            assert!(
                reserved.chars().all(|character| character.is_ascii_digit()),
                "reserved value {reserved:?} is not digits for {page:?}"
            );
            for collect_scorer_cap_num in [true, false] {
                let role = panel_role(&page, collect_scorer_cap_num);
                // Lengths grow with the value, so the cap is the case to check; 0
                // covers the no-player glyph and 1 a single digit.
                for value in [0, 1, page.max_val()] {
                    let shown = panel_value(&page, role, value);
                    assert!(
                        shown.chars().count() <= reserved.chars().count(),
                        "{page:?} can show {shown:?}, wider than the reserved {reserved:?} \
                         (cap numbers {collect_scorer_cap_num})"
                    );
                }
            }
        }
    }

    /// Greying and full-height are separate questions: the two team-entry pages
    /// are greyed but still full height, so the panel does not resize when the
    /// operator switches an individual foul to an equal one.
    #[test]
    fn team_entry_is_greyed_but_still_full_height() {
        assert!(!PanelRole::TeamEntry.is_enabled());
        assert!(PanelRole::TeamEntry.is_player_page());

        assert!(PanelRole::Player(GameColor::Black).is_enabled());
        assert!(PanelRole::Player(GameColor::Black).is_player_page());

        assert!(PanelRole::NotPlayer.is_enabled());
        assert!(!PanelRole::NotPlayer.is_player_page());
    }

    /// `-` means "no individual player named". It replaces both the old English
    /// `"TEAM"` (which no locale had a key for, and whose translations would
    /// overflow the fixed-width row) and the bare `0` the penalty/foul/warning
    /// pages showed before a number was entered — `0` is not a value on those
    /// pages, since all three commit gates require `player_num > 0`.
    #[test]
    fn panel_value_shows_a_dash_where_no_player_is_named() {
        let page = KeypadPage::AddScore {
            color: Some(GameColor::Black),
            team_score: false,
            confirming: false,
        };

        // Team entry — an equal foul or a team warning names nobody, ever.
        assert_eq!(panel_value(&page, PanelRole::TeamEntry, 0), "-");

        // A player page with nothing entered yet.
        let black = PanelRole::Player(GameColor::Black);
        assert_eq!(panel_value(&page, black, 0), "-");

        // A player page with a number: the number, unchanged.
        let white = PanelRole::Player(GameColor::White);
        assert_eq!(panel_value(&page, black, 7), "7");
        assert_eq!(panel_value(&page, white, 99), "99");
    }

    /// These pages keep showing real digits, including `0`: timeouts-per-half of
    /// 0 is a legitimate setting, and a portal login code may legitimately begin
    /// with 0.
    #[test]
    fn panel_value_keeps_zero_on_team_timeouts_and_portal_login() {
        for page in [
            KeypadPage::TeamTimeouts(std::time::Duration::from_secs(60), true),
            KeypadPage::PortalLogin(0, false),
        ] {
            assert_eq!(panel_value(&page, PanelRole::NotPlayer, 0), "0");
            assert_eq!(panel_value(&page, PanelRole::NotPlayer, 42), "42");
        }
    }

    #[test]
    fn panel_value_shows_a_dash_for_no_game_number() {
        let page = KeypadPage::GameNumber(1);
        assert_eq!(panel_value(&page, PanelRole::NotPlayer, 0), "-");
        assert_eq!(panel_value(&page, PanelRole::NotPlayer, 5), "5");
    }
}
