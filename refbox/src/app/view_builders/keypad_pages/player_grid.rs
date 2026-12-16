// `use super::*` is how every sibling in this directory picks up the theme
// constants, styles and `Message` — mirror `foul_add.rs`, do not re-import them.
use super::*;
use iced::{
    Length, Theme,
    widget::{
        button::{Status, Style},
        column, row, vertical_space,
    },
};
use uwh_common::color::Color as GameColor;

/// A button style function, as iced's `.style()` takes. Mirrors the alias in
/// `score_add.rs`.
type StyleFn = fn(&Theme, Status) -> Style;

/// Columns in the player-number grid. The grid is read left to right, then
/// top to bottom, so this is fixed rather than derived from the roster.
pub(super) const GRID_COLUMNS: usize = 3;

/// Side length of one grid button: the same size the number pad's own buttons
/// use, so three of them plus two `SPACING` gaps fill the panel's content width
/// exactly (`3 * 89 + 2 * 8 = 283`). Grid and pad are therefore the same width,
/// and toggling between a team with a roster and one without cannot shift the
/// CANCEL and DONE buttons beside them.
///
/// This is not a side length in every mode, though: in Rugby
/// `GRID_BUTTON_SIZE` is a button *width* only. The height there comes from
/// `Length::Fill` (see `grid_fills_height` below), which divides up whatever
/// height the panel has rather than needing five rows to fit at a fixed size.
///
/// In the default 691px window a keypad page has `691` window height, minus
/// `16` for `main_view`'s own top-and-bottom `.padding(PADDING)`, minus `89`
/// for the timeout ribbon, minus `8` spacing, minus `89` for the game-time
/// banner, minus `8` spacing, minus `16` for the panel container's own
/// top-and-bottom `.padding(PADDING)`: `691 - 16 - 89 - 8 - 89 - 8 - 16 = 465`
/// px of usable panel content height.
pub(super) const GRID_BUTTON_SIZE: f32 = MIN_BUTTON_SIZE;

/// Whether this mode's grid stretches to fill the panel's height.
///
/// Every mode carries the panel's title row, which measures about 75px of the
/// 465px budget (two lines of 29px text at iced's 1.3 line height).
///
/// Rugby's five square rows do not fit the panel even with no title at all:
/// `5 * 89 + 4 * SPACING = 477` against 465. The title is not what tips it
/// over. So its rows share whatever height is left below the title instead, and
/// the buttons come out visibly shorter than they are wide rather than the grid
/// overflowing. The hockey modes are at most four rows
/// (`4 * 89 + 3 * SPACING = 380`), which fits below the title with about 10px
/// to spare, so they keep square buttons and sit at the bottom of the panel —
/// see `fixed_height_modes_fit_four_rows_at_most` below, which guards that
/// margin.
/// Exhaustive rather than a `matches!`, to match `grid_cells` below: a new mode
/// should not silently inherit a layout nobody chose for it.
fn grid_fills_height(mode: Mode) -> bool {
    match mode {
        Mode::Rugby => true,
        Mode::Hockey6V6 | Mode::Hockey3V3 => false,
        // No grid at all, so this is never read.
        Mode::BeepTest => false,
    }
}

/// Cells the grid shows for a mode: the largest roster that mode carries.
/// A hockey roster never exceeds 12 players in either 6v6 or 3v3 (PO,
/// 2026-12-11), so both share the 12-cell grid and look identical: four rows
/// of fixed square buttons taking all but about 10px of the panel below its
/// title (see `grid_fills_height`), numbers packed from the top-left cell.
/// 3v3 once had 6 cells, two rows at the bottom of the panel, and a 7-player
/// 3v3 roster at a live event lost its highest number. `BeepTest` has no
/// player attribution at all, so it has no grid.
pub(super) fn grid_cells(mode: Mode) -> usize {
    match mode {
        Mode::Hockey3V3 => 12,
        Mode::Hockey6V6 => 12,
        Mode::Rugby => 15,
        Mode::BeepTest => 0,
    }
}

/// Lay a team's cap numbers into grid rows: ascending, packed from the top
/// left, `None` for the cells left over once the roster runs out.
///
/// Each mode's grid is sized to the largest roster it carries (see
/// `grid_cells`), so a roster longer than the grid should not occur;
/// `truncate` keeps that from panicking or silently reflowing the grid if it
/// ever does.
pub(super) fn grid_rows(numbers: &[u8], mode: Mode) -> Vec<Vec<Option<u8>>> {
    let cells = grid_cells(mode);

    let mut sorted = numbers.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted.truncate(cells);

    let mut flat: Vec<Option<u8>> = sorted.into_iter().map(Some).collect();
    flat.resize(cells, None);

    flat.chunks(GRID_COLUMNS).map(<[_]>::to_vec).collect()
}

/// Whether the grid can be shown for this team, or the number pad must be.
///
/// The grid needs usable numbers and a mode that has a grid at all. It also
/// has to be able to display whatever number is already entered: an entry
/// being edited may hold a number that is not on the current roster, and that
/// number must stay visible, so those fall back to the pad. `0` means nothing
/// is selected (and, on the goal page, a team goal), which the grid shows fine.
///
/// `force_keypad_numbers` overrides all of that: the operator has asked for the
/// pad, or cap numbers are switched off, and either way a perfectly usable
/// roster must still give way. It is checked first because it answers the
/// question on its own -- see `effective_keypad_numbers_forced`.
pub(super) fn show_grid(
    numbers: &[u8],
    mode: Mode,
    current: u32,
    force_keypad_numbers: bool,
) -> bool {
    if force_keypad_numbers || numbers.is_empty() || grid_cells(mode) == 0 {
        return false;
    }

    match u8::try_from(current) {
        Ok(0) => true,
        Ok(n) => numbers.contains(&n),
        Err(_) => false,
    }
}

/// The player number after a team button is tapped.
///
/// The number is kept, with one exception: the player grid was showing and will
/// still be showing for the new team, whose list does not have the number. It
/// is then cleared to `0`, or the panel would drop to the number pad to show a
/// player the operator never typed.
///
/// `old_team` and `new_team` are the two teams' cap numbers, empty for a team
/// with no list and for a foul that had no team. Whether the panel is greyed
/// plays no part: a team warning still holds its number, and that must not come
/// back for a team without it when TEAM WARNING is turned off.
pub(crate) fn number_after_team_tap(
    player_num: u32,
    old_team: &[u8],
    new_team: &[u8],
    mode: Mode,
    force_keypad_numbers: bool,
) -> u32 {
    let grid_was_showing = show_grid(old_team, mode, player_num, force_keypad_numbers);
    let new_team_has_grid = show_grid(new_team, mode, 0, force_keypad_numbers);
    let number_on_new_grid = show_grid(new_team, mode, player_num, force_keypad_numbers);

    if grid_was_showing && new_team_has_grid && !number_on_new_grid {
        0
    } else {
        player_num
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::theme::{BORDER_WIDTH, DisplayMode, black, blue, set_display_mode, white};
    use iced::Background;

    #[test]
    fn cells_per_mode() {
        assert_eq!(grid_cells(Mode::Hockey3V3), 12);
        assert_eq!(grid_cells(Mode::Hockey6V6), 12);
        assert_eq!(grid_cells(Mode::Rugby), 15);
        assert_eq!(grid_cells(Mode::BeepTest), 0);
    }

    /// The roster from a live 3x3 event, 2026-12: caps 2 3 6 11 13 14 15. A
    /// 6-cell 3v3 grid truncated the highest, #15, so that player could only be
    /// entered with FORCE KEYPAD NUMBERS on. Every one must be offered.
    #[test]
    fn seven_player_3v3_roster_keeps_its_highest_number() {
        let rows = grid_rows(&[15, 2, 3, 6, 11, 13, 14], Mode::Hockey3V3);
        let shown: Vec<u8> = rows.iter().flatten().flatten().copied().collect();
        assert_eq!(shown, vec![2, 3, 6, 11, 13, 14, 15]);
    }

    /// Pins the PO's ruling that a hockey roster runs to 12 in 3v3 as in 6v6:
    /// a full 3v3 roster takes every cell, so a smaller 3v3 grid cannot come
    /// back while `cells_per_mode` is edited to match it.
    #[test]
    fn twelve_player_3v3_roster_fills_the_grid() {
        let numbers: Vec<u8> = (1..=12).collect();
        let rows = grid_rows(&numbers, Mode::Hockey3V3);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3], vec![Some(10), Some(11), Some(12)]);
        assert!(rows.iter().flatten().all(Option::is_some));
    }

    #[test]
    fn packs_ascending_left_to_right_then_down() {
        let rows = grid_rows(&[5, 1, 4, 2], Mode::Hockey3V3);
        assert_eq!(
            rows,
            vec![
                vec![Some(1), Some(2), Some(4)],
                vec![Some(5), None, None],
                vec![None, None, None],
                vec![None, None, None],
            ]
        );
    }

    #[test]
    fn full_roster_leaves_no_gaps() {
        let numbers: Vec<u8> = (1..=12).collect();
        let rows = grid_rows(&numbers, Mode::Hockey6V6);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().flatten().all(Option::is_some));
    }

    #[test]
    fn gaps_in_cap_numbers_are_packed_not_positioned() {
        // 1, 2, 4 — no hole where 3 would be.
        let rows = grid_rows(&[1, 2, 4], Mode::Hockey3V3);
        assert_eq!(rows[0], vec![Some(1), Some(2), Some(4)]);
    }

    #[test]
    fn numbers_above_the_cell_count_are_allowed() {
        // The portal caps the number of players, not the numbers they wear.
        let rows = grid_rows(&[1, 16], Mode::Rugby);
        assert_eq!(rows[0], vec![Some(1), Some(16), None]);
    }

    #[test]
    fn duplicates_collapse() {
        let rows = grid_rows(&[7, 7, 8], Mode::Hockey3V3);
        assert_eq!(rows[0], vec![Some(7), Some(8), None]);
    }

    #[test]
    fn oversized_roster_is_truncated_not_reflowed() {
        let numbers: Vec<u8> = (1..=20).collect();
        let rows = grid_rows(&numbers, Mode::Hockey6V6);
        assert_eq!(rows.len(), 4, "grid must stay at the mode's size");
        assert_eq!(rows[3], vec![Some(10), Some(11), Some(12)]);
    }

    #[test]
    fn empty_roster_means_no_grid() {
        assert!(!show_grid(&[], Mode::Hockey6V6, 0, false));
    }

    #[test]
    fn beep_test_has_no_grid() {
        assert!(!show_grid(&[1, 2, 3], Mode::BeepTest, 0, false));
    }

    #[test]
    fn roster_with_numbers_shows_grid() {
        assert!(show_grid(&[1, 2, 3], Mode::Hockey6V6, 0, false));
    }

    #[test]
    fn number_on_the_roster_shows_grid() {
        assert!(show_grid(&[1, 7, 12], Mode::Hockey6V6, 7, false));
    }

    /// FORCE KEYPAD NUMBERS is an override, not a hint: a roster that earns a
    /// grid on every other test in this module still gives way to the pad.
    /// Both routes into the grid are covered -- nothing entered yet, and a
    /// number already entered that IS on the roster -- because a check on only
    /// the first would leave the operator stranded on the grid the moment they
    /// tapped a cell.
    #[test]
    fn forcing_the_keypad_beats_an_otherwise_usable_grid() {
        assert!(show_grid(&[1, 2, 3], Mode::Hockey6V6, 0, false));
        assert!(
            !show_grid(&[1, 2, 3], Mode::Hockey6V6, 0, true),
            "a usable roster must still yield to the override"
        );

        assert!(show_grid(&[1, 7, 12], Mode::Hockey6V6, 7, false));
        assert!(
            !show_grid(&[1, 7, 12], Mode::Hockey6V6, 7, true),
            "an entered roster number must not pull the grid back"
        );
    }

    #[test]
    fn number_off_the_roster_falls_back_to_the_pad() {
        assert!(!show_grid(&[1, 7, 12], Mode::Hockey6V6, 23, false));
    }

    const W: &[u8] = &[3, 7, 12];
    const B_WITH: &[u8] = &[7, 9];
    const B_WITHOUT: &[u8] = &[4, 9];
    const M: Mode = Mode::Hockey6V6;

    #[test]
    fn team_tap_buttons_keep_a_number_the_new_team_has() {
        assert_eq!(number_after_team_tap(7, W, B_WITH, M, false), 7);
    }

    #[test]
    fn team_tap_buttons_clear_a_number_the_new_team_lacks() {
        assert_eq!(number_after_team_tap(7, W, B_WITHOUT, M, false), 0);
    }

    #[test]
    fn team_tap_on_the_same_team_keeps_the_number() {
        assert_eq!(number_after_team_tap(7, W, W, M, false), 7);
    }

    #[test]
    fn team_tap_with_a_forced_keypad_keeps_the_number() {
        assert_eq!(number_after_team_tap(7, W, B_WITHOUT, M, true), 7);
    }

    #[test]
    fn team_tap_keeps_a_number_off_the_old_list_as_it_was_on_the_keypad() {
        assert_eq!(number_after_team_tap(55, W, B_WITHOUT, M, false), 55);
    }

    #[test]
    fn team_tap_with_no_old_list_means_the_keypad_was_showing() {
        assert_eq!(number_after_team_tap(7, &[], B_WITHOUT, M, false), 7);
    }

    #[test]
    fn team_tap_with_no_new_list_means_the_keypad_appears_and_keeps_it() {
        assert_eq!(number_after_team_tap(7, W, &[], M, false), 7);
    }

    #[test]
    fn team_tap_with_no_number_stays_no_number() {
        assert_eq!(number_after_team_tap(0, W, B_WITHOUT, M, false), 0);
    }

    #[test]
    fn only_rugby_stretches_its_rows() {
        assert!(grid_fills_height(Mode::Rugby));
        assert!(!grid_fills_height(Mode::Hockey6V6));
        assert!(!grid_fills_height(Mode::Hockey3V3));
        // No grid at all, so the value is never read — pinned so the exhaustive
        // match keeps an answer for every mode.
        assert!(!grid_fills_height(Mode::BeepTest));
    }

    /// The modes that do not stretch keep fixed `GRID_BUTTON_SIZE` rows, and
    /// four of those plus the title leave only about 10px spare in the panel. A
    /// fifth fixed row would overflow it while every other test stayed green, so
    /// the row count is pinned: a mode that grows past four rows has to move to
    /// `Length::Fill` the way Rugby did, or have the height budget re-checked on
    /// the display.
    #[test]
    fn fixed_height_modes_fit_four_rows_at_most() {
        for mode in [Mode::Hockey6V6, Mode::Hockey3V3] {
            assert!(
                !grid_fills_height(mode),
                "{mode:?} stretches, so it is exempt"
            );
            let rows = grid_cells(mode).div_ceil(GRID_COLUMNS);
            assert!(
                rows <= 4,
                "{mode:?} needs {rows} rows at a fixed {GRID_BUTTON_SIZE}px; the panel \
                 fits four below the title — stretch this mode or re-check the budget"
            );
        }
    }

    /// A cell wears its team's colour, so the operator can see whose roster is on
    /// screen without checking the team buttons.
    ///
    /// The display mode is pinned to Light: in High Contrast `white_button`
    /// renders as dark grey with white text, which is deliberate (see the spec)
    /// but would make these assertions fail. The mode is global state shared
    /// across tests, hence the lock.
    #[test]
    fn grid_cells_wear_their_team_colour() {
        let _guard = crate::app::theme::DISPLAY_MODE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        set_display_mode(DisplayMode::Light);

        let dark = cell_style(PanelRole::Player(GameColor::Black), false)(
            &Theme::default(),
            Status::Active,
        );
        assert_eq!(dark.background, Some(Background::Color(black())));
        assert_eq!(dark.text_color, white());

        let light = cell_style(PanelRole::Player(GameColor::White), false)(
            &Theme::default(),
            Status::Active,
        );
        assert_eq!(light.background, Some(Background::Color(white())));
        assert_eq!(light.text_color, black());

        set_display_mode(DisplayMode::Light);
    }

    /// A page that names no team keeps the digit keypad's blue and must never
    /// wear a team's colour. Currently unreachable — those roles get an empty
    /// roster, so no grid is built — but it is the invariant the fallback exists
    /// for, so it is pinned rather than left to a future caller to rediscover.
    #[test]
    fn a_page_naming_no_team_stays_blue() {
        let _guard = crate::app::theme::DISPLAY_MODE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        set_display_mode(DisplayMode::Light);

        for role in [PanelRole::TeamEntry, PanelRole::NotPlayer] {
            for selected in [false, true] {
                let style = cell_style(role, selected)(&Theme::default(), Status::Active);
                assert_eq!(
                    style.background,
                    Some(Background::Color(blue())),
                    "{role:?} selected={selected} must stay blue"
                );
            }
        }

        set_display_mode(DisplayMode::Light);
    }

    /// `*_selected_button` differs from its base only in border width, so the
    /// border is what pins the `selected` half of the table. Without this test,
    /// code that dropped the `if selected` in `cell_style` and returned the base
    /// style for every arm would leave every other test in this module green —
    /// and would remove the operator's only indication of which number they had
    /// tapped.
    #[test]
    fn selection_is_pinned_by_the_border_not_the_fill() {
        let _guard = crate::app::theme::DISPLAY_MODE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        set_display_mode(DisplayMode::Light);

        for (role, fill) in [
            (PanelRole::Player(GameColor::Black), black()),
            (PanelRole::Player(GameColor::White), white()),
            (PanelRole::TeamEntry, blue()),
        ] {
            let plain = cell_style(role, false)(&Theme::default(), Status::Active);
            let picked = cell_style(role, true)(&Theme::default(), Status::Active);
            assert_eq!(plain.background, Some(Background::Color(fill)));
            assert_eq!(picked.background, Some(Background::Color(fill)));
            assert_eq!(plain.border.width, 0.0, "{role:?} unselected: no border");
            assert_eq!(
                picked.border.width, BORDER_WIDTH,
                "{role:?} selected: bordered"
            );
        }

        set_display_mode(DisplayMode::Light);
    }
}

/// One row of three cells per grid row. A cell with a number is tappable
/// unless the panel is disabled; a leftover cell (`None`), or any cell while
/// disabled, has no `on_press`, which iced renders in `Status::Disabled` and
/// the cell's own style paints as window background with grayed text — the
/// greyed-out look, with no extra style needed.
///
/// `label` is the panel's title row, built by `make_panel_label` and identical
/// to the one the number pad carries. Every mode gets it, so no text appears or
/// vanishes when the operator toggles to a team whose grid cannot be shown.
pub(super) fn make_player_grid<'a>(
    label: Element<'a, Message>,
    role: PanelRole,
    numbers: &[u8],
    mode: Mode,
    selected: u32,
    enabled: bool,
) -> Element<'a, Message> {
    let fills_height = grid_fills_height(mode);

    let mut grid = column![].spacing(SPACING);
    if fills_height {
        grid = grid.height(Length::Fill);
    }

    for cells in grid_rows(numbers, mode) {
        let mut line = row![].spacing(SPACING);
        if fills_height {
            // Every row takes an equal share of the panel, so the buttons end
            // up the same height as each other rather than each keeping the
            // square height and leaving a gap at the bottom.
            line = line.height(Length::Fill);
        }
        for cell in cells {
            line = line.push(make_grid_cell(cell, role, selected, enabled, fills_height));
        }
        grid = grid.push(line);
    }

    if fills_height {
        // Rugby's rows already claim every pixel below the title, so there is
        // no spacer to separate the two — one `SPACING` gap is spent here
        // instead, and the rows divide what is left. A two-element column takes
        // exactly one gap, which the height budget can afford.
        return column![label, grid]
            .spacing(SPACING)
            .height(Length::Fill)
            .into();
    }

    // The hockey modes have vertical slack, so the title sits at the top of the
    // panel and the square buttons are pushed to the bottom of it.
    //
    // No `.spacing()` here: the fill spacer already supplies all the
    // separation there is slack for, so an outer spacing would only add two
    // dead gaps this column never uses (see `GRID_BUTTON_SIZE`'s doc comment
    // for the height budget that makes those gaps costly).
    column![label, vertical_space(), grid]
        .height(Length::Fill)
        .into()
}

/// The style a grid cell wears: its team's colour, or the keypad's blue where the
/// panel names no team. `selected` picks the bordered variant.
///
/// Colouring by team lets the operator see whose roster is on screen without
/// checking the team buttons, and keeps a team that has a roster visibly distinct
/// from one that falls back to the blue digit keypad.
///
/// Selection stays legible on every fill because it is drawn as a border, not a
/// fill: each `*_selected_button` is its base style plus `BORDER_WIDTH`, and
/// `BORDER_COLOR` is blue.
///
/// The `TeamEntry` / `NotPlayer` arm is currently unreachable — `build_keypad_page`
/// maps those roles to an empty roster, so `show_grid` is false and no grid is
/// built. It is kept and tested rather than made a panic: a page that names no
/// team must never wear a team's colour.
fn cell_style(role: PanelRole, selected: bool) -> StyleFn {
    match role {
        PanelRole::Player(GameColor::Black) => {
            if selected {
                black_selected_button
            } else {
                black_button
            }
        }
        PanelRole::Player(GameColor::White) => {
            if selected {
                white_selected_button
            } else {
                white_button
            }
        }
        PanelRole::TeamEntry | PanelRole::NotPlayer => {
            if selected {
                blue_selected_button
            } else {
                blue_button
            }
        }
    }
}

/// Reuses `make_small_button` from `shared_elements.rs` (text centred inside
/// a filled container inside a fixed-size button), overriding its size to
/// `GRID_BUTTON_SIZE`.
fn make_grid_cell<'a>(
    cell: Option<u8>,
    role: PanelRole,
    selected: u32,
    enabled: bool,
    fills_height: bool,
) -> Element<'a, Message> {
    let label = match cell {
        Some(number) => number.to_string(),
        None => String::new(),
    };

    let cell_button = make_small_button(label, MEDIUM_TEXT)
        .width(Length::Fixed(GRID_BUTTON_SIZE))
        .height(if fills_height {
            Length::Fill
        } else {
            Length::Fixed(GRID_BUTTON_SIZE)
        });

    match cell {
        Some(number) => {
            let is_selected = selected != 0 && selected == u32::from(number);
            // Tapping the selected cell again clears the selection, which on
            // the goal page returns to a team goal.
            let target = if is_selected { 0 } else { u32::from(number) };
            let cell_button = if enabled {
                cell_button.on_press(Message::SelectPlayerNumber(target))
            } else {
                // A disabled panel (team warning, equal foul) must not offer a
                // tappable cell. Those pages take `PanelRole::TeamEntry`, which
                // `build_keypad_page` maps to an empty roster, so no grid is
                // built for them at all and this is currently unreachable — it
                // stays as a deliberate guard against a future disabling
                // condition that greys the panel without emptying the roster.
                cell_button
            };
            cell_button.style(cell_style(role, is_selected)).into()
        }
        // A leftover cell has no `on_press`, so iced renders it
        // `Status::Disabled`, where no team colour shows through: Light and Dark
        // paint all three of these styles as window background, and in High
        // Contrast the light team's take `HC_WHITE_DISABLED` — a deliberately
        // distinguishable dark grey (see its doc comment), not the team's white.
        None => cell_button.style(cell_style(role, false)).into(),
    }
}
