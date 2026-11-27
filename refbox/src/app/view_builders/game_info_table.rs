use super::*;
use iced::{
    Element, Length,
    alignment::{Horizontal, Vertical},
    widget::{column, container, text},
};
use uwh_common::{
    config::Game as GameConfig,
    game_snapshot::{GamePeriod, GameSnapshot},
    uwhportal::schedule::{RefereeAssignment, Schedule, SkipReason, TeamList},
};

const TEAM_NAME_LEN_LIMIT: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GameRole {
    Last,
    Current,
    Next,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct TeamLine {
    pub name: Option<String>,
    pub score: Option<u8>,
}

/// One settings cell (label + value). `grayed` is true when the setting does not
/// apply to this game's config — it is shown dimmed rather than hidden, so the
/// grid keeps a fixed shape. A setting that does not exist at all in the current
/// mode is a `blank()` cell instead: no label, no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct SettingCell {
    pub label: String,
    pub value: String,
    pub grayed: bool,
}

impl SettingCell {
    fn active(label: String, value: String) -> Self {
        Self {
            label,
            value,
            grayed: false,
        }
    }

    /// A deliberately empty slot: the setting does not exist in this mode (Rugby has
    /// no stop-clock option, PO ruling 2026-11-26). An empty label marks it, and the
    /// no-game dash path leaves it blank.
    fn blank() -> Self {
        Self::active(String::new(), String::new())
    }

    fn maybe(label: String, value: String, grayed: bool) -> Self {
        Self {
            label,
            value,
            grayed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum Row {
    GameBlock {
        role: GameRole,
        number: String,
        game_block: Option<String>,
        white: TeamLine,
        black: TeamLine,
    },
    SettingPair {
        left: SettingCell,
        right: SettingCell,
    },
    Referee {
        label: String,
        name: String,
    },
    /// One line of plain text across the whole table: a game the refbox skipped.
    Note(String),
}

// Every input fills part of the table (PO ruling 2026-11-26: allowed, as on the main view).
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn game_info_rows(
    snapshot: &GameSnapshot,
    config: &GameConfig,
    mode: Mode,
    next_game_block: Duration,
    uses_remote: bool,
    schedule: Option<&Schedule>,
    teams: Option<&TeamList>,
    last_game: Option<(GameNumber, BlackWhiteBundle<u8>)>,
) -> Vec<Row> {
    let between = snapshot.current_period == GamePeriod::BetweenGames;
    // The "current" game whose config + settings are displayed: the in-progress
    // game when playing, the upcoming game between games. Matches details_strings.
    let current_game_num: &GameNumber = if between {
        &snapshot.next_game_number
    } else {
        &snapshot.game_number
    };

    // A blank next-game number means the selected court has no further games
    // (uwh-common's GameSnapshot::next_game_number reports None for it). Between
    // games that empties the middle block; during a game it empties the Next block.
    // Trust the blank number alone. The blank IS the signal, whatever the source says:
    // reading both risks the two disagreeing, and the table should follow the engine.
    let no_game = snapshot.next_game_number.is_empty();
    let no_current_game = snapshot.court_schedule_finished();
    let no_next_game = !between && no_game;

    let mut rows = Vec::new();

    // The current game shows a live score only while a game is in progress; between
    // games the "current" block is the upcoming game, which has not been played yet.
    let current_scores = if between { None } else { Some(snapshot.scores) };

    // --- Current game block ---
    if no_current_game {
        rows.push(empty_game_block_row(GameRole::Current));
    } else {
        rows.push(game_block_row(
            GameRole::Current,
            current_game_num,
            Some(time_string(config.game_block)),
            current_scores,
            uses_remote,
            schedule,
            teams,
        ));
    }

    // Between games, name each game on this court that the refbox stepped past
    // because the portal marks it forfeited or not played, right under the
    // upcoming game.
    if between && uses_remote {
        rows.extend(skipped_game_notes(
            schedule,
            last_game.as_ref().map(|(number, _)| number),
            current_game_num,
        ));
    }

    // --- Settings grid (belongs to the current game) ---
    // Six fixed rows in fixed left/right slots so the layout never reorders.
    // Settings that don't apply to this game's config are shown greyed, not hidden;
    // a setting that does not exist in this mode is a blank cell (see SettingCell::blank).
    let single = config.single_half;
    let no_ot = !config.overtime_allowed;
    let no_sd = !config.sudden_death_allowed;
    let no_to = config.num_team_timeouts_allowed == 0;

    // Half Length / Game Length (left label depends on single-period) | Half-Time.
    let half_left = if single {
        SettingCell::active(
            fl!("gi-game-length"),
            time_string(config.half_play_duration),
        )
    } else {
        SettingCell::active(
            fl!("gi-half-length"),
            time_string(config.half_play_duration),
        )
    };
    rows.push(Row::SettingPair {
        left: half_left,
        right: SettingCell::maybe(
            fl!("gi-half-time-length"),
            time_string(config.half_time_duration),
            single,
        ),
    });
    rows.push(Row::SettingPair {
        left: SettingCell::active(fl!("gi-timeouts"), team_timeouts_value(config)),
        right: SettingCell::maybe(
            fl!("gi-timeout-duration"),
            time_string(config.team_timeout_duration),
            no_to,
        ),
    });
    rows.push(Row::SettingPair {
        left: SettingCell::active(fl!("gi-overtime"), bool_string(config.overtime_allowed)),
        // One value for the narrow column: NO, YES, or the maximum time alone.
        right: SettingCell::active(
            fl!("gi-sudden-death"),
            match (config.sudden_death_allowed, config.sudden_death_limit()) {
                (true, Some(max)) => time_string(max),
                (allowed, _) => bool_string(allowed),
            },
        ),
    });
    rows.push(Row::SettingPair {
        left: SettingCell::maybe(
            fl!("gi-pre-overtime-break"),
            time_string(config.pre_overtime_break),
            no_ot,
        ),
        right: SettingCell::maybe(
            fl!("gi-pre-sudden-death-break"),
            time_string(config.pre_sudden_death_duration),
            no_sd,
        ),
    });
    rows.push(Row::SettingPair {
        left: SettingCell::maybe(
            fl!("gi-overtime-half-length"),
            time_string(config.ot_half_play_duration),
            no_ot,
        ),
        right: SettingCell::active(
            fl!("gi-minimum-game-break"),
            time_string(config.minimum_break),
        ),
    });
    rows.push(Row::SettingPair {
        left: SettingCell::maybe(
            fl!("gi-overtime-half-time-length"),
            time_string(config.ot_half_time_duration),
            no_ot,
        ),
        right: if mode == Mode::Rugby {
            // Rugby is always stop-time (PO ruling 2026-11-26): no such setting, leave the slot empty.
            SettingCell::blank()
        } else {
            SettingCell::active(
                fl!("gi-stop-clock-last-2"),
                stop_clock_value(schedule, current_game_num),
            )
        },
    });

    if no_current_game {
        // The settings grid describes whatever is in the middle block. With no game
        // there, it describes nothing: dash the values, keep the labels and the shape.
        for row in rows.iter_mut() {
            if let Row::SettingPair { left, right } = row {
                for cell in [left, right] {
                    // A blank() cell has no label and stays blank.
                    if !cell.label.is_empty() {
                        cell.value = NO_VALUE.to_string();
                    }
                    cell.grayed = false;
                }
            }
        }
    }

    // Context block BEFORE the current block, between games only: the last game that
    // actually finished. Number AND score both come from the recorded result — pairing the
    // clock's game number with an earlier game's score is exactly the fault this fixes,
    // because an abandoned game leaves the clock reporting a game that has no result.
    // With no recorded result, no game has finished since the refbox started, so the
    // line is dashed: the clock's number names a game with no result (after a RESTART
    // of the first game, the restarted game itself), not one that has been played.
    if between {
        let last = match last_game.as_ref() {
            Some((number, scores)) => game_block_row(
                GameRole::Last,
                number,
                None, // prior game's Game Block is intentionally not shown
                Some(*scores),
                uses_remote,
                schedule,
                teams,
            ),
            None => empty_game_block_row(GameRole::Last),
        };
        rows.insert(0, last);
    }

    // Referee rows show only roles the Portal assigns. When the court's schedule is
    // finished there is no game to referee, so there are no referee rows at all.
    if uses_remote && !no_current_game {
        rows.extend(referee_rows(current_game_num, schedule, teams));
    }

    // Context block AFTER the current block, in-game only: the upcoming game (no score).
    if !between {
        if no_next_game {
            rows.push(empty_game_block_row(GameRole::Next));
        } else {
            rows.push(game_block_row(
                GameRole::Next,
                &snapshot.next_game_number,
                Some(time_string(next_game_block)),
                None,
                uses_remote,
                schedule,
                teams,
            ));
        }
    }
    rows
}

/// One note per game the portal marks skipped that starts strictly between the
/// last game and the upcoming one, on the upcoming game's court. Nothing unless
/// both games are in the schedule: without both start times there is no window.
/// Nothing either when the last game was on another court: after a court switch
/// the window would list games this refbox never stepped past.
fn skipped_game_notes(
    schedule: Option<&Schedule>,
    last_game: Option<&GameNumber>,
    upcoming: &GameNumber,
) -> Vec<Row> {
    let (Some(schedule), Some(last_game)) = (schedule, last_game) else {
        return Vec::new();
    };
    let (Some(last), Some(upcoming)) =
        (schedule.games.get(last_game), schedule.games.get(upcoming))
    else {
        return Vec::new();
    };
    if last.court != upcoming.court {
        return Vec::new();
    }
    schedule
        .skipped_games_on_court_between(&upcoming.court, last.start_time, upcoming.start_time)
        .into_iter()
        .filter_map(|game| {
            let game_number = game.number.clone();
            let text = match game.skip_reason()? {
                SkipReason::Forfeited => fl!("gi-game-forfeited-skipped", game = game_number),
                SkipReason::NotPlayed => fl!("gi-game-not-played-skipped", game = game_number),
            };
            Some(Row::Note(text))
        })
        .collect()
}

fn team_timeouts_value(config: &GameConfig) -> String {
    if config.num_team_timeouts_allowed == 0 {
        "0".to_string()
    } else if config.timeouts_counted_per_half {
        format!("{}/{}", config.num_team_timeouts_allowed, fl!("half"))
    } else {
        format!("{}/{}", config.num_team_timeouts_allowed, fl!("game"))
    }
}

fn stop_clock_value(schedule: Option<&Schedule>, game_number: &GameNumber) -> String {
    match schedule.and_then(|s| s.get_game_timing(game_number)) {
        Some(rule) => bool_string(rule.last_2_min_stop_time),
        // Language-neutral placeholder when no timing rule is available (e.g. not
        // using the Portal). Table-specific; the global `unknown` key stays "Unknown".
        None => fl!("gi-unknown"),
    }
}

// Builds a GameBlock row. `scores` populates the team lines when present; team
// names resolve from the schedule (portal only), else None.
fn game_block_row(
    role: GameRole,
    game_number: &GameNumber,
    game_block: Option<String>,
    scores: Option<BlackWhiteBundle<u8>>,
    uses_remote: bool,
    schedule: Option<&Schedule>,
    teams: Option<&TeamList>,
) -> Row {
    let (white_name, black_name, number) = resolve_game(game_number, uses_remote, schedule, teams);
    Row::GameBlock {
        role,
        number,
        game_block,
        white: TeamLine {
            name: white_name,
            score: scores.map(|s| s.white),
        },
        black: TeamLine {
            name: black_name,
            score: scores.map(|s| s.black),
        },
    }
}

/// A game block with nothing to show: same role label and same shape, every value
/// dashed. Used when the selected court has no further scheduled games, and for the
/// Last line when no game has finished yet.
fn empty_game_block_row(role: GameRole) -> Row {
    Row::GameBlock {
        role,
        number: NO_VALUE.to_string(),
        game_block: Some(NO_VALUE.to_string()),
        white: TeamLine {
            name: Some(NO_VALUE.to_string()),
            score: None,
        },
        black: TeamLine {
            name: Some(NO_VALUE.to_string()),
            score: None,
        },
    }
}

fn referee_rows(
    game_number: &GameNumber,
    schedule: Option<&Schedule>,
    teams: Option<&TeamList>,
) -> Vec<Row> {
    let assignments = schedule
        .and_then(|s| s.games.get(game_number))
        .and_then(|g| g.referee_assignments.as_deref())
        .unwrap_or(&[]);
    referee_layout_rows(assignments, teams)
}

// Build the referee rows for a game. A row appears only for a role the Portal has
// actually assigned — an assignment carrying a person (`user_id`) or a team
// (`team_id`). Visibility is decided on the assignment, not on the resolved name: a
// person whose name lookup failed still gets a row, showing "-". Two layouts, each in
// a fixed order that never changes (absent roles are simply skipped):
//  * Team layout (a `Referees` role is present — only possible in the portal's Team
//    assignment mode): Assistant Chief (if assigned), then Deck Referees (from team
//    `TimeOrScoreKeeper`, with team `TimeOrScoreHelper` absorbed; keeper team wins
//    if they differ), then Water Referees (from `Referees`).
//  * Individual layout (otherwise): Chief / Assistant Chief / Time-Score Keeper /
//    Helper / Water 1-3, each filled by a person's name or a per-slot team name.
fn referee_layout_rows(assignments: &[RefereeAssignment], teams: Option<&TeamList>) -> Vec<Row> {
    // Only assignments with an identity produce a row.
    let assigned = |a: &&RefereeAssignment| a.user_id.is_some() || a.team_id.is_some();

    // Resolve one assignment to a display string: person name, else team name, else "-".
    let resolve = |a: &RefereeAssignment| -> String {
        if a.user_id.is_some() {
            a.display_name.clone().unwrap_or_else(|| "-".to_string())
        } else if let Some(tid) = &a.team_id {
            teams
                .and_then(|t| t.get(tid).cloned())
                .unwrap_or_else(|| tid.full().to_string())
        } else {
            "-".to_string()
        }
    };

    let team_layout = assignments.iter().any(|a| a.role == "Referees");

    let mut rows = Vec::new();
    let mut push = |label: String, name: Option<String>| {
        if let Some(name) = name {
            rows.push(Row::Referee { label, name });
        }
    };

    if team_layout {
        let mut assistant_chief = None;
        let mut water = None;
        let mut deck = None;
        let mut deck_from_keeper = false;
        for a in assignments.iter().filter(assigned) {
            match a.role.as_str() {
                "AssistantChief" => assistant_chief = Some(resolve(a)),
                "Referees" => water = Some(resolve(a)),
                "TimeOrScoreKeeper" => {
                    deck = Some(resolve(a));
                    deck_from_keeper = true;
                }
                "TimeOrScoreHelper" if !deck_from_keeper => {
                    deck = Some(resolve(a));
                }
                _ => {}
            }
        }
        push(fl!("gi-ref-assistant-chief"), assistant_chief);
        push(fl!("gi-ref-deck-referees"), deck);
        push(fl!("gi-ref-water-referees"), water);
    } else {
        let mut chief = None;
        let mut assistant_chief = None;
        let mut keeper = None;
        let mut helper = None;
        let mut water: [Option<String>; 3] = [None, None, None];
        for a in assignments.iter().filter(assigned) {
            match a.role.as_str() {
                "Chief" => chief = Some(resolve(a)),
                "AssistantChief" => assistant_chief = Some(resolve(a)),
                "TimeOrScoreKeeper" => keeper = Some(resolve(a)),
                "TimeOrScoreHelper" => helper = Some(resolve(a)),
                "Water1" => water[0] = Some(resolve(a)),
                "Water2" => water[1] = Some(resolve(a)),
                "Water3" => water[2] = Some(resolve(a)),
                _ => {}
            }
        }
        let [water1, water2, water3] = water;
        push(fl!("gi-ref-chief"), chief);
        push(fl!("gi-ref-assistant-chief"), assistant_chief);
        push(fl!("gi-ref-timekeeper"), keeper);
        push(fl!("gi-ref-timekeeper-helper"), helper);
        push(fl!("gi-ref-water-1"), water1);
        push(fl!("gi-ref-water-2"), water2);
        push(fl!("gi-ref-water-3"), water3);
    }
    rows
}

// Returns (white_name, black_name, display_number). Names are Some only when the
// portal schedule has the game; the display number falls back to the raw number.
fn resolve_game(
    game_number: &GameNumber,
    uses_remote: bool,
    schedule: Option<&Schedule>,
    teams: Option<&TeamList>,
) -> (Option<String>, Option<String>, String) {
    if uses_remote {
        if let Some(game) = schedule.and_then(|s| s.games.get(game_number)) {
            let black = side_name(
                &game.dark,
                game.dark_partner.as_ref(),
                teams,
                TEAM_NAME_LEN_LIMIT,
            );
            let white = side_name(
                &game.light,
                game.light_partner.as_ref(),
                teams,
                TEAM_NAME_LEN_LIMIT,
            );
            return (Some(white), Some(black), game.number.to_string());
        }
        // Portal on but this game isn't in the schedule: leave the names empty.
        return (None, None, game_number.to_string());
    }
    // Not using the Portal: there are no scheduled team names, so label the rows
    // with the team colours ("White"/"Black") instead of leaving them blank.
    (
        Some(fl!("gi-team-light")),
        Some(fl!("gi-team-dark")),
        game_number.to_string(),
    )
}

// ── Renderer ──────────────────────────────────────────────────────────────────
// The table is a column of grid rows. Every row uses the same four columns —
// label (LABEL_FP) | value (VALUE_FP) | label/name (LABEL_FP) | value/score
// (VALUE_FP) — so settings values, team names, and scores all line up. Gridlines
// are the cells' own 1px borders (see theme::table_cell) rather than inter-cell
// gaps: borders don't consume layout space, so every row divides its full width by
// the same proportions and the columns align across rows no matter the cell count.

const LABEL_FP: u16 = 7; // label / team-name columns (1 and 3)
const VALUE_FP: u16 = 3; // value / score columns (2 and 4); ~25% narrower than labels
const HALF_FP: u16 = LABEL_FP + VALUE_FP; // one right-half (a team row's column span)
const CELL_PAD: f32 = PADDING / 2.0; // padding inside each cell
// Smaller than SMALL_TEXT so long labels (e.g. "Overtime Half-Time Length") fit on
// one line within their cell instead of wrapping.
const TABLE_TEXT: f32 = 15.0;
// Uniform height for every table row; the merged Last-game cell spans two of these.
// Sized so all 7 referee rows fit together with the settings rows on the Game
// Information page.
const ROW_H: f32 = 20.0;

type CellStyle = fn(&iced::Theme) -> iced::widget::container::Style;

pub(in super::super) fn render_game_info_table(rows: Vec<Row>) -> Element<'static, Message> {
    let mut table = column![].width(Length::Fill);
    for r in rows {
        match r {
            // Last game: "Last Game" + number as tall cells spanning both team
            // rows (no Game Block line), beside the white/black team rows.
            Row::GameBlock {
                role: GameRole::Last,
                number,
                white,
                black,
                ..
            } => {
                let right = column![team_row(white, false), team_row(black, true)]
                    .width(Length::FillPortion(HALF_FP));
                table = table.push(grid_row(vec![
                    tall_cell(
                        fl!("gi-prior-game"),
                        LABEL_FP,
                        table_label_cell,
                        Horizontal::Left,
                    ),
                    tall_cell(number, VALUE_FP, table_value_cell, Horizontal::Center),
                    right.into(),
                ]));
            }
            // Current / Next game: two rows — header (role + number) over Game
            // Block — each beside its team row, all on the shared 4-column grid.
            // A block with no score (an upcoming game) merges its name+score into
            // one wide name cell spanning the right half.
            Row::GameBlock {
                role,
                number,
                game_block,
                white,
                black,
            } => {
                let role_label = match role {
                    GameRole::Current => fl!("gi-current-game"),
                    _ => fl!("gi-next-game"),
                };
                let block = game_block.unwrap_or_default();
                let has_score = white.score.is_some() || black.score.is_some();

                let mut white_row = vec![
                    label_cell(role_label, LABEL_FP),
                    value_cell(number, VALUE_FP),
                ];
                let mut black_row = vec![
                    label_cell(fl!("gi-game-block"), LABEL_FP),
                    value_cell(block, VALUE_FP),
                ];
                if has_score {
                    white_row.push(name_cell(white.name, false, LABEL_FP));
                    white_row.push(score_cell(white.score, false, VALUE_FP));
                    black_row.push(name_cell(black.name, true, LABEL_FP));
                    black_row.push(score_cell(black.score, true, VALUE_FP));
                } else {
                    white_row.push(name_cell(white.name, false, HALF_FP));
                    black_row.push(name_cell(black.name, true, HALF_FP));
                }
                table = table.push(grid_row(white_row));
                table = table.push(grid_row(black_row));
            }
            Row::SettingPair { left, right } => {
                table = table.push(grid_row(vec![
                    setting_label(left.label, left.grayed),
                    setting_value(left.value, left.grayed),
                    setting_label(right.label, right.grayed),
                    setting_value(right.value, right.grayed),
                ]));
            }
            Row::Referee { label, name } => {
                // Label in column 1; the name (left-aligned like a name, not a
                // value) spans columns 2–4. Uses a label-style cell so it stays
                // left while value/score cells centre.
                table = table.push(grid_row(vec![
                    label_cell(label, LABEL_FP),
                    label_cell(name, VALUE_FP + HALF_FP),
                ]));
            }
            Row::Note(note) => {
                // One plain text line spanning all four columns.
                table = table.push(grid_row(vec![label_cell(
                    note,
                    LABEL_FP + HALF_FP + VALUE_FP,
                )]));
            }
        }
    }

    container(table)
        .style(table_grid_container)
        // 1px of dark backing around the cells; with each edge cell's own 1px
        // border this makes the outer frame the same 2px weight as inner gridlines.
        .padding(1.0)
        .width(Length::Fill)
        .into()
}

// ── Cell helpers ──────────────────────────────────────────────────────────────

/// A horizontal grid row; cells abut and their 1px borders form the gridlines.
fn grid_row(cells: Vec<Element<'static, Message>>) -> Element<'static, Message> {
    iced::widget::Row::with_children(cells)
        .width(Length::Fill)
        .into()
}

/// One team row: name (column 3) + score (column 4), white or black styled.
fn team_row(line: TeamLine, dark: bool) -> Element<'static, Message> {
    grid_row(vec![
        name_cell(line.name, dark, LABEL_FP),
        score_cell(line.score, dark, VALUE_FP),
    ])
}

/// A label cell (medium-grey fill), left-aligned.
fn label_cell(content: impl Into<String>, fp: u16) -> Element<'static, Message> {
    cell(
        content.into(),
        fp,
        table_label_cell,
        Horizontal::Left,
        false,
    )
}

/// A value cell (lighter-grey fill), centre-aligned.
fn value_cell(content: impl Into<String>, fp: u16) -> Element<'static, Message> {
    cell(
        content.into(),
        fp,
        table_value_cell,
        Horizontal::Center,
        false,
    )
}

/// A team-name cell (white or black fill), left-aligned.
fn name_cell(name: Option<String>, dark: bool, fp: u16) -> Element<'static, Message> {
    cell(
        name.unwrap_or_default(),
        fp,
        team_style(dark),
        Horizontal::Left,
        false,
    )
}

/// A score cell (white or black fill), centre-aligned.
fn score_cell(score: Option<u8>, dark: bool, fp: u16) -> Element<'static, Message> {
    cell(
        score.map(|s| s.to_string()).unwrap_or_default(),
        fp,
        team_style(dark),
        Horizontal::Center,
        false,
    )
}

/// A settings label cell — greyed when the setting is inactive for this game.
fn setting_label(content: String, grayed: bool) -> Element<'static, Message> {
    let style = if grayed {
        table_label_cell_grayed
    } else {
        table_label_cell
    };
    cell(content, LABEL_FP, style, Horizontal::Left, false)
}

/// A settings value cell — greyed when the setting is inactive for this game.
fn setting_value(content: String, grayed: bool) -> Element<'static, Message> {
    let style = if grayed {
        table_value_cell_grayed
    } else {
        table_value_cell
    };
    cell(content, VALUE_FP, style, Horizontal::Center, false)
}

/// A cell that spans two rows (vertically centred) — used for the merged
/// Last-game label/number beside its two team rows. `align_x` lets the label
/// stay left while the number column centres like other value cells.
fn tall_cell(
    content: impl Into<String>,
    fp: u16,
    style: CellStyle,
    align_x: Horizontal,
) -> Element<'static, Message> {
    cell(content.into(), fp, style, align_x, true)
}

fn team_style(dark: bool) -> CellStyle {
    if dark {
        table_black_cell
    } else {
        table_white_cell
    }
}

/// Builds one filled, square table cell of uniform height `ROW_H`. `span2` makes
/// it two rows tall for the merged Last-game cells (the two stacked team rows abut,
/// so the span is exactly twice the row height).
fn cell(
    content: String,
    fp: u16,
    style: CellStyle,
    align_x: Horizontal,
    span2: bool,
) -> Element<'static, Message> {
    let height = if span2 {
        Length::Fixed(2.0 * ROW_H)
    } else {
        Length::Fixed(ROW_H)
    };
    // Align the text via the CONTAINER, not via a Fill-width `text` with its own
    // `align_x`. Anchoring alignment on the text triggers an iced 0.13
    // paragraph-cache/stale-anchor bug: two identically-shaped short texts (e.g. a
    // white "0" and a black "0") collide and one renders blank. Letting the parent
    // container position the text avoids it. See the same fix in main_view.rs.
    container(text(content).size(TABLE_TEXT))
        // Horizontal inset only; the fixed row height + vertical centring provide the
        // (now tighter) vertical spacing, so rows stay short.
        .padding([0.0, CELL_PAD])
        .width(Length::FillPortion(fp))
        .height(height)
        .align_x(align_x)
        .align_y(Vertical::Center)
        .style(style)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use uwh_common::game_snapshot::GameSnapshot;
    use uwh_common::uwhportal::schedule::TeamId;

    fn cfg_all_on() -> GameConfig {
        GameConfig {
            single_half: false,
            overtime_allowed: true,
            sudden_death_allowed: true,
            num_team_timeouts_allowed: 1,
            ..Default::default()
        }
    }

    // Helper: collect the (left-label, right-label) pairs the settings grid emits, in order.
    fn setting_pairs(rows: &[Row]) -> Vec<(String, String)> {
        rows.iter()
            .filter_map(|r| match r {
                Row::SettingPair { left, right } => Some((left.label.clone(), right.label.clone())),
                _ => None,
            })
            .collect()
    }

    // Helper: find a settings cell's `grayed` flag by label (left or right slot).
    fn cell_grayed(rows: &[Row], label: &str) -> Option<bool> {
        rows.iter().find_map(|r| match r {
            Row::SettingPair { left, right } => {
                if left.label == label {
                    Some(left.grayed)
                } else if right.label == label {
                    Some(right.grayed)
                } else {
                    None
                }
            }
            _ => None,
        })
    }

    #[test]
    fn current_block_always_present() {
        // GameSnapshot::default() is BetweenGames; the Current block is present in any state.
        let snapshot = GameSnapshot::default();
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::GameBlock {
                role: GameRole::Current,
                game_block: Some(_),
                ..
            }
        )));
    }

    #[test]
    fn settings_order_all_features_on() {
        let snapshot = GameSnapshot::default();
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let pairs = setting_pairs(&rows);
        // Six fixed rows, paired exactly as in the mockup.
        assert_eq!(pairs.len(), 6);
        assert_eq!(
            pairs[0],
            (fl!("gi-half-length"), fl!("gi-half-time-length"))
        );
        assert_eq!(pairs[1], (fl!("gi-timeouts"), fl!("gi-timeout-duration")));
        assert_eq!(pairs[2], (fl!("gi-overtime"), fl!("gi-sudden-death")));
        assert_eq!(
            pairs[3],
            (
                fl!("gi-pre-overtime-break"),
                fl!("gi-pre-sudden-death-break")
            )
        );
        assert_eq!(
            pairs[4],
            (fl!("gi-overtime-half-length"), fl!("gi-minimum-game-break"))
        );
        assert_eq!(
            pairs[5],
            (
                fl!("gi-overtime-half-time-length"),
                fl!("gi-stop-clock-last-2")
            )
        );
    }

    #[test]
    fn overtime_off_grays_overtime_settings() {
        // A real manual-mode app never produces a blank next-game number (the engine
        // falls back to a numeric guess); use a realistic non-blank one so this test
        // exercises settings-greying, not the "no game left" dash path.
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..Default::default()
        };
        let config = GameConfig {
            overtime_allowed: false,
            ..cfg_all_on()
        };
        let rows = game_info_rows(
            &snapshot,
            &config,
            Mode::Hockey6V6,
            config.game_block,
            false,
            None,
            None,
            None,
        );
        // Overtime-detail settings stay in their slots but greyed.
        assert_eq!(
            cell_grayed(&rows, &fl!("gi-pre-overtime-break")),
            Some(true)
        );
        assert_eq!(
            cell_grayed(&rows, &fl!("gi-overtime-half-length")),
            Some(true)
        );
        assert_eq!(
            cell_grayed(&rows, &fl!("gi-overtime-half-time-length")),
            Some(true)
        );
        // Always-applicable settings stay active.
        assert_eq!(
            cell_grayed(&rows, &fl!("gi-minimum-game-break")),
            Some(false)
        );
        assert_eq!(
            cell_grayed(&rows, &fl!("gi-stop-clock-last-2")),
            Some(false)
        );
        // Fixed pairing preserved: Overtime stays beside Sudden Death.
        assert!(setting_pairs(&rows).contains(&(fl!("gi-overtime"), fl!("gi-sudden-death"))));
    }

    #[test]
    fn game_info_shows_sd_max() {
        // One value in the narrow column: the time alone, never a MAX word.
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..Default::default()
        };
        let sd_value = |config: &GameConfig| {
            let rows = game_info_rows(
                &snapshot,
                config,
                Mode::Hockey6V6,
                config.game_block,
                false,
                None,
                None,
                None,
            );
            rows.iter()
                .find_map(|r| match r {
                    Row::SettingPair { right, .. } if right.label == fl!("gi-sudden-death") => {
                        Some(right.value.clone())
                    }
                    _ => None,
                })
                .expect("the sudden death cell is always present")
        };
        let five_minutes = std::time::Duration::from_secs(300);

        let with_max = GameConfig {
            sudden_death_max: Some(five_minutes),
            ..cfg_all_on()
        };
        assert_eq!(sd_value(&with_max), time_string(five_minutes));

        let no_max = GameConfig {
            sudden_death_max: None,
            ..cfg_all_on()
        };
        assert_eq!(sd_value(&no_max), bool_string(true));

        let not_allowed = GameConfig {
            sudden_death_allowed: false,
            sudden_death_max: Some(five_minutes),
            ..cfg_all_on()
        };
        assert_eq!(sd_value(&not_allowed), bool_string(false));
    }

    #[test]
    fn zero_timeouts_grays_duration() {
        // See overtime_off_grays_overtime_settings: a realistic non-blank next-game
        // number keeps this test on the settings-greying path, not the dash path.
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..Default::default()
        };
        let config = GameConfig {
            num_team_timeouts_allowed: 0,
            ..cfg_all_on()
        };
        let rows = game_info_rows(
            &snapshot,
            &config,
            Mode::Hockey6V6,
            config.game_block,
            false,
            None,
            None,
            None,
        );
        assert_eq!(cell_grayed(&rows, &fl!("gi-timeout-duration")), Some(true));
        assert_eq!(cell_grayed(&rows, &fl!("gi-timeouts")), Some(false));
    }

    #[test]
    fn single_half_shows_game_length_grays_half_time() {
        // See overtime_off_grays_overtime_settings: a realistic non-blank next-game
        // number keeps this test on the settings-greying path, not the dash path.
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..Default::default()
        };
        let config = GameConfig {
            single_half: true,
            ..cfg_all_on()
        };
        let rows = game_info_rows(
            &snapshot,
            &config,
            Mode::Hockey6V6,
            config.game_block,
            false,
            None,
            None,
            None,
        );
        let pairs = setting_pairs(&rows);
        // First row's left label becomes "Game Length" (active); "Half Length" is unused.
        assert_eq!(pairs[0].0, fl!("gi-game-length"));
        assert_eq!(cell_grayed(&rows, &fl!("gi-half-length")), None);
        // Half-Time keeps its slot but greyed.
        assert_eq!(cell_grayed(&rows, &fl!("gi-half-time-length")), Some(true));
    }

    #[test]
    fn settings_keep_six_fixed_rows_when_mostly_off() {
        // The user's reported bug: with OT/SD off and 0 timeouts, rows must NOT
        // reflow into wrong pairs — every slot stays fixed (just greyed).
        let snapshot = GameSnapshot::default();
        let config = GameConfig {
            single_half: false,
            overtime_allowed: false,
            sudden_death_allowed: false,
            num_team_timeouts_allowed: 0,
            ..Default::default()
        };
        let rows = game_info_rows(
            &snapshot,
            &config,
            Mode::Hockey6V6,
            config.game_block,
            false,
            None,
            None,
            None,
        );
        let pairs = setting_pairs(&rows);
        assert_eq!(pairs.len(), 6);
        assert!(pairs.contains(&(fl!("gi-overtime"), fl!("gi-sudden-death"))));
        assert!(pairs.contains(&(fl!("gi-timeouts"), fl!("gi-timeout-duration"))));
    }

    fn between_games_snapshot() -> GameSnapshot {
        // Equivalent to GameSnapshot::default() (BetweenGames), spelled out for clarity.
        GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..GameSnapshot::default()
        }
    }

    fn in_game_snapshot() -> GameSnapshot {
        GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            ..GameSnapshot::default()
        }
    }

    fn roles(rows: &[Row]) -> Vec<GameRole> {
        rows.iter()
            .filter_map(|r| match r {
                Row::GameBlock { role, .. } => Some(*role),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn between_games_shows_last_then_current_no_next() {
        let rows = game_info_rows(
            &between_games_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        assert_eq!(roles(&rows).first(), Some(&GameRole::Last));
        assert!(roles(&rows).contains(&GameRole::Current));
        assert!(!roles(&rows).contains(&GameRole::Next));
    }

    #[test]
    fn in_game_shows_current_then_next_no_last() {
        let rows = game_info_rows(
            &in_game_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        assert!(!roles(&rows).contains(&GameRole::Last));
        assert_eq!(roles(&rows).first(), Some(&GameRole::Current));
        assert_eq!(roles(&rows).last(), Some(&GameRole::Next));
    }

    #[test]
    fn last_block_has_no_game_block_line_and_uses_last_scores() {
        let scores = BlackWhiteBundle { black: 5, white: 3 };
        let rows = game_info_rows(
            &between_games_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            Some(("16".to_string(), scores)),
        );
        let last = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Last,
                    game_block,
                    white,
                    black,
                    ..
                } => Some((game_block.clone(), white.score, black.score)),
                _ => None,
            })
            .unwrap();
        assert_eq!(last, (None, Some(3), Some(5)));
    }

    #[test]
    fn last_block_uses_the_recorded_results_own_game_number() {
        // Game 18 was abandoned, so the clock still reports 18 while the recorded result
        // belongs to game 16. The Prior Game block must show 16 with 16's score — never
        // 18's number paired with 16's score, which was the reported fault.
        let snapshot = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            game_number: "18".to_string(),
            ..GameSnapshot::default()
        };
        let scores = BlackWhiteBundle { black: 5, white: 3 };
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            Some(("16".to_string(), scores)),
        );
        let last = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Last,
                    number,
                    white,
                    black,
                    ..
                } => Some((number.clone(), white.score, black.score)),
                _ => None,
            })
            .unwrap();
        assert_eq!(last, ("16".to_string(), Some(3), Some(5)));
    }

    #[test]
    fn last_block_without_a_recorded_result_is_dashed() {
        // No game has finished since the refbox started (PO ruling 2026-10-31): the
        // clock's number names a game with no result, so every value is dashed.
        let snapshot = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            game_number: "18".to_string(),
            ..GameSnapshot::default()
        };
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let last = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Last,
                    number,
                    white,
                    black,
                    ..
                } => Some((
                    number.clone(),
                    white.name.clone(),
                    black.name.clone(),
                    white.score,
                    black.score,
                )),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            last,
            (
                NO_VALUE.to_string(),
                Some(NO_VALUE.to_string()),
                Some(NO_VALUE.to_string()),
                None,
                None
            )
        );
    }

    fn ref_labels(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Referee { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn person(role: &str, name: &str) -> RefereeAssignment {
        RefereeAssignment {
            role: role.to_string(),
            user_id: Some(format!("uid-{name}")),
            team_id: None,
            display_name: Some(name.to_string()),
        }
    }
    fn team(role: &str, full_id: &str) -> RefereeAssignment {
        RefereeAssignment {
            role: role.to_string(),
            user_id: None,
            team_id: Some(TeamId::from_full(full_id).unwrap()),
            display_name: None,
        }
    }
    fn teamlist() -> TeamList {
        BTreeMap::from([(
            TeamId::from_full("teams/10753-A").unwrap(),
            "Sharks".to_string(),
        )])
    }
    fn ref_pairs(rows: &[Row]) -> Vec<(String, String)> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Referee { label, name } => Some((label.clone(), name.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn team_layout_shows_water_and_deck_referees() {
        let tl = teamlist();
        let rows = referee_layout_rows(
            &[
                team("Referees", "teams/10753-A"),
                team("TimeOrScoreKeeper", "teams/10753-A"),
            ],
            Some(&tl),
        );
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-deck-referees"), "Sharks".to_string()),
                (fl!("gi-ref-water-referees"), "Sharks".to_string()),
            ]
        );
    }

    #[test]
    fn individual_layout_resolves_person_and_corrected_helper_role() {
        let rows = referee_layout_rows(
            &[person("Chief", "Alice"), person("TimeOrScoreHelper", "Bob")],
            None,
        );
        // Only the two assigned roles get rows. The corrected role string
        // ("TimeOrScoreHelper") resolves into the helper row.
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-chief"), "Alice".to_string()),
                (fl!("gi-ref-timekeeper-helper"), "Bob".to_string()),
            ]
        );
    }

    #[test]
    fn team_in_numbered_water_slot_is_per_slot() {
        let tl = teamlist();
        let rows = referee_layout_rows(&[team("Water2", "teams/10753-A")], Some(&tl));
        // Individual layout (no Referees role), and only the assigned slot shows.
        assert_eq!(
            ref_pairs(&rows),
            vec![(fl!("gi-ref-water-2"), "Sharks".to_string())]
        );
    }

    #[test]
    fn deck_referees_absorbs_team_helper_keeper_wins() {
        let mut tl = teamlist();
        tl.insert(
            TeamId::from_full("teams/999-B").unwrap(),
            "Rays".to_string(),
        );
        let rows = referee_layout_rows(
            &[
                team("Referees", "teams/10753-A"),
                team("TimeOrScoreKeeper", "teams/10753-A"),
                team("TimeOrScoreHelper", "teams/999-B"),
            ],
            Some(&tl),
        );
        // Keeper team wins the single Deck Referees row; helper absorbed.
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-deck-referees"), "Sharks".to_string()),
                (fl!("gi-ref-water-referees"), "Sharks".to_string()),
            ]
        );
    }

    #[test]
    fn no_referees_without_portal() {
        let rows = game_info_rows(
            &GameSnapshot::default(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        assert!(ref_labels(&rows).is_empty());
    }

    #[test]
    fn referee_rows_show_only_assigned_roles_in_fixed_order() {
        // Given out of order, with Helper, Assistant Chief and Water 2 unassigned:
        // only the assigned roles appear, in the fixed layout order.
        let rows = referee_layout_rows(
            &[
                person("Water3", "Wendy"),
                person("TimeOrScoreKeeper", "Kim"),
                person("Water1", "Walt"),
                person("Chief", "Alice"),
            ],
            None,
        );
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-chief"), "Alice".to_string()),
                (fl!("gi-ref-timekeeper"), "Kim".to_string()),
                (fl!("gi-ref-water-1"), "Walt".to_string()),
                (fl!("gi-ref-water-3"), "Wendy".to_string()),
            ]
        );

        // Portal on but no schedule: nothing is assigned, so no referee rows.
        let rows = game_info_rows(
            &GameSnapshot::default(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            None,
            None,
            None,
        );
        assert!(ref_labels(&rows).is_empty());
    }

    #[test]
    fn all_seven_individual_roles_appear_in_fixed_order() {
        let rows = referee_layout_rows(
            &[
                person("Water3", "W3"),
                person("Water2", "W2"),
                person("Water1", "W1"),
                person("TimeOrScoreHelper", "Helper"),
                person("TimeOrScoreKeeper", "Keeper"),
                person("AssistantChief", "Assistant"),
                person("Chief", "Chief"),
            ],
            None,
        );
        assert_eq!(
            ref_labels(&rows),
            vec![
                fl!("gi-ref-chief"),
                fl!("gi-ref-assistant-chief"),
                fl!("gi-ref-timekeeper"),
                fl!("gi-ref-timekeeper-helper"),
                fl!("gi-ref-water-1"),
                fl!("gi-ref-water-2"),
                fl!("gi-ref-water-3"),
            ]
        );
    }

    #[test]
    fn assistant_chief_resolves_into_its_own_row_under_chief() {
        let rows = referee_layout_rows(
            &[person("AssistantChief", "Ann"), person("Chief", "Alice")],
            None,
        );
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-chief"), "Alice".to_string()),
                (fl!("gi-ref-assistant-chief"), "Ann".to_string()),
            ]
        );
    }

    #[test]
    fn row_visibility_follows_the_assignment_not_the_resolved_name() {
        // A role with no person and no team is not an assignment: no row.
        let unassigned = RefereeAssignment {
            role: "Chief".to_string(),
            user_id: None,
            team_id: None,
            display_name: None,
        };
        // A person whose name lookup failed is still assigned: a row showing "-".
        let nameless = RefereeAssignment {
            role: "Water1".to_string(),
            user_id: Some("uid-unknown".to_string()),
            team_id: None,
            display_name: None,
        };
        let rows = referee_layout_rows(&[unassigned, nameless], None);
        assert_eq!(
            ref_pairs(&rows),
            vec![(fl!("gi-ref-water-1"), "-".to_string())]
        );
    }

    #[test]
    fn team_layout_with_only_water_referees_shows_one_row() {
        let tl = teamlist();
        let rows = referee_layout_rows(&[team("Referees", "teams/10753-A")], Some(&tl));
        assert_eq!(
            ref_pairs(&rows),
            vec![(fl!("gi-ref-water-referees"), "Sharks".to_string())]
        );
    }

    #[test]
    fn team_layout_puts_an_assigned_assistant_chief_first() {
        let tl = teamlist();
        let rows = referee_layout_rows(
            &[
                team("Referees", "teams/10753-A"),
                team("TimeOrScoreKeeper", "teams/10753-A"),
                person("AssistantChief", "Ann"),
            ],
            Some(&tl),
        );
        assert_eq!(
            ref_pairs(&rows),
            vec![
                (fl!("gi-ref-assistant-chief"), "Ann".to_string()),
                (fl!("gi-ref-deck-referees"), "Sharks".to_string()),
                (fl!("gi-ref-water-referees"), "Sharks".to_string()),
            ]
        );
    }

    #[test]
    fn next_block_has_no_scores() {
        let rows = game_info_rows(
            &in_game_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let next = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Next,
                    white,
                    black,
                    game_block,
                    ..
                } => Some((game_block.is_some(), white.score, black.score)),
                _ => None,
            })
            .unwrap();
        assert_eq!(next, (true, None, None)); // Next keeps its Game Block line, no scores
    }

    #[test]
    fn next_block_shows_the_next_games_own_game_block() {
        // The game in progress and the next game can run on different timing rules,
        // so the Next block must show the next game's Game Block, not the current one's.
        let config = GameConfig {
            game_block: Duration::from_secs(27 * 60),
            ..cfg_all_on()
        };
        let next_game_block = Duration::from_secs(40 * 60);
        // A real next game: a blank number would take the "no further games" dash path.
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..in_game_snapshot()
        };
        let rows = game_info_rows(
            &snapshot,
            &config,
            Mode::Hockey6V6,
            next_game_block,
            false,
            None,
            None,
            None,
        );
        let block_for = |wanted: GameRole| {
            rows.iter().find_map(|r| match r {
                Row::GameBlock {
                    role, game_block, ..
                } if *role == wanted => Some(game_block.clone()),
                _ => None,
            })
        };
        assert_eq!(
            block_for(GameRole::Next),
            Some(Some(time_string(next_game_block)))
        );
        assert_eq!(
            block_for(GameRole::Current),
            Some(Some(time_string(config.game_block)))
        );
        assert_ne!(time_string(next_game_block), time_string(config.game_block));
    }

    #[test]
    fn between_games_current_block_has_no_score() {
        // Between games the "Current" block is the upcoming (not-yet-played) game.
        let rows = game_info_rows(
            &between_games_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let current = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Current,
                    white,
                    black,
                    ..
                } => Some((white.score, black.score)),
                _ => None,
            })
            .unwrap();
        assert_eq!(current, (None, None));
    }

    #[test]
    fn in_game_current_block_carries_live_score() {
        let snapshot = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            scores: BlackWhiteBundle { black: 2, white: 3 },
            ..GameSnapshot::default()
        };
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let current = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Current,
                    white,
                    black,
                    ..
                } => Some((white.score, black.score)),
                _ => None,
            })
            .unwrap();
        assert_eq!(current, (Some(3), Some(2)));
    }

    // A snapshot mid-game whose court has no further games: blank next-game number.
    fn last_game_snapshot() -> GameSnapshot {
        GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            game_number: "9".to_string(),
            next_game_number: String::new(),
            ..Default::default()
        }
    }

    // The same court after that game ends: between games, still nothing next.
    fn finished_court_snapshot() -> GameSnapshot {
        GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            game_number: "9".to_string(),
            next_game_number: String::new(),
            ..Default::default()
        }
    }

    #[test]
    fn next_block_dashes_when_the_court_has_no_further_games() {
        let rows = game_info_rows(
            &last_game_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            None,
            None,
            None,
        );
        let next = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Next,
                    number,
                    game_block,
                    white,
                    black,
                } => Some((
                    number.clone(),
                    game_block.clone(),
                    white.clone(),
                    black.clone(),
                )),
                _ => None,
            })
            .expect("the Next block keeps its place");
        assert_eq!(next.0, "-");
        assert_eq!(next.1, Some("-".to_string()));
        assert_eq!(next.2.name, Some("-".to_string()));
        assert_eq!(next.3.name, Some("-".to_string()));
        // The current game is real, so its settings are real.
        assert!(setting_pairs(&rows).len() == 6);
    }

    #[test]
    fn current_block_and_settings_dash_when_there_is_no_upcoming_game() {
        // Some settings must be naturally dimmed here (overtime off) so the
        // `!left.grayed` / `!right.grayed` assertions below actually prove the dash
        // path clears `grayed` rather than passing because nothing was ever dimmed.
        let config = GameConfig {
            overtime_allowed: false,
            ..cfg_all_on()
        };
        let rows = game_info_rows(
            &finished_court_snapshot(),
            &config,
            Mode::Hockey6V6,
            config.game_block,
            true,
            None,
            None,
            None,
        );
        let current = rows
            .iter()
            .find_map(|r| match r {
                Row::GameBlock {
                    role: GameRole::Current,
                    number,
                    game_block,
                    ..
                } => Some((number.clone(), game_block.clone())),
                _ => None,
            })
            .expect("the Current block keeps its place");
        assert_eq!(current.0, "-");
        assert_eq!(current.1, Some("-".to_string()));

        // Every settings value dashes; the labels stay so the grid keeps its shape.
        for row in &rows {
            if let Row::SettingPair { left, right } = row {
                assert_eq!(left.value, "-", "left value for {}", left.label);
                assert_eq!(right.value, "-", "right value for {}", right.label);
                assert!(!left.grayed);
                assert!(!right.grayed);
            }
        }
        assert_eq!(setting_pairs(&rows).len(), 6);

        // No Next block between games, and the Prior block is still drawn.
        assert!(!rows.iter().any(|r| matches!(
            r,
            Row::GameBlock {
                role: GameRole::Next,
                ..
            }
        )));
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::GameBlock {
                role: GameRole::Last,
                ..
            }
        )));
    }

    fn make_schedule_with_referees(game_number: &str, court: &str) -> Schedule {
        use uwh_common::uwhportal::schedule::{
            EventId, Game, GameList, RefereeAssignment, ScheduledTeam,
        };
        let mut games = GameList::new();
        games.insert(
            game_number.to_string(),
            Game {
                number: game_number.to_string(),
                dark: ScheduledTeam::new_pending_assignment_name("Dark"),
                light: ScheduledTeam::new_pending_assignment_name("Light"),
                start_time: time::macros::datetime!(2026-08-05 09:00 UTC),
                court: court.to_string(),
                timing_rule: "Standard".to_string(),
                dark_partner: None,
                light_partner: None,
                referee_assignments: Some(vec![RefereeAssignment {
                    role: "Referees".to_string(),
                    user_id: None,
                    team_id: None,
                    display_name: None,
                }]),
                description: None,
                score: None,
                not_played: None,
            },
        );
        Schedule {
            event_id: EventId::from_partial("1-A"),
            games,
            non_game_entries: vec![],
            groups: vec![],
            timing_rules: vec![],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    #[test]
    fn finished_court_shows_no_referee_rows() {
        // The finished game had a real team assignment, but with no current game
        // there is nothing to referee: no referee rows at all.
        let mut schedule = make_schedule_with_referees("9", "Court 1");
        if let Some(game) = schedule.games.get_mut("9") {
            game.referee_assignments = Some(vec![RefereeAssignment {
                role: "Referees".to_string(),
                user_id: None,
                team_id: Some(TeamId::from_full("teams/10753-A").unwrap()),
                display_name: None,
            }]);
        }
        let rows = game_info_rows(
            &finished_court_snapshot(),
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            Some(&schedule),
            None,
            None,
        );
        assert!(ref_labels(&rows).is_empty());
    }

    #[test]
    fn pod_game_info_shows_both_partners() {
        use uwh_common::uwhportal::schedule::ScheduledTeam;
        let mut schedule = make_schedule_with_referees("12", "Court 1");
        if let Some(game) = schedule.games.get_mut("12") {
            game.dark = ScheduledTeam::new_pending_assignment_name("Sydney Sharks");
            game.dark_partner = Some(ScheduledTeam::new_pending_assignment_name(
                "Brisbane Barras",
            ));
            game.light = ScheduledTeam::new_pending_assignment_name("Perth Rays");
            game.light_partner = Some(ScheduledTeam::new_pending_assignment_name("Melbourne Eels"));
        }
        assert_eq!(
            resolve_game(&"12".into(), true, Some(&schedule), None),
            (
                Some("Perth Rays + Melbourne Eels".to_string()),
                Some("Sydney Sharks + Brisbane Barras".to_string()),
                "12".to_string()
            )
        );
    }

    // The bottom-right settings cell of the last settings row, if present.
    fn last_right_cell(rows: &[Row]) -> Option<SettingCell> {
        rows.iter()
            .filter_map(|r| match r {
                Row::SettingPair { right, .. } => Some(right.clone()),
                _ => None,
            })
            .last()
    }

    #[test]
    fn rugby_hides_stop_clock_cell() {
        let snapshot = GameSnapshot {
            next_game_number: "2".to_string(),
            ..Default::default()
        };
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Rugby,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let pairs = setting_pairs(&rows);
        assert_eq!(pairs.len(), 6);
        assert_eq!(
            pairs[5],
            (fl!("gi-overtime-half-time-length"), String::new())
        );
        // The empty cell has no value and is not greyed.
        let last = last_right_cell(&rows).expect("the last settings row exists");
        assert_eq!(last.label, "");
        assert_eq!(last.value, "");
        assert!(!last.grayed);
        // Hockey 3v3 still shows it.
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey3V3,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        assert_eq!(setting_pairs(&rows)[5].1, fl!("gi-stop-clock-last-2"));
    }

    #[test]
    fn rugby_empty_stop_clock_cell_stays_empty_when_court_finished() {
        let rows = game_info_rows(
            &finished_court_snapshot(),
            &cfg_all_on(),
            Mode::Rugby,
            cfg_all_on().game_block,
            false,
            None,
            None,
            None,
        );
        let pairs = setting_pairs(&rows);
        assert_eq!(pairs[5].1, "");
        let last = last_right_cell(&rows).expect("the last settings row exists");
        assert_eq!(last.value, "");
        // The other cells are dashed, proving the no-game dash path ran.
        let left = rows
            .iter()
            .find_map(|r| match r {
                Row::SettingPair { left, .. } if left.label == pairs[5].0 => Some(left.clone()),
                _ => None,
            })
            .expect("the overtime half-time cell exists");
        assert_eq!(left.value, NO_VALUE);
    }

    #[test]
    fn rugby_stop_clock_cell_stays_empty_in_game_with_portal_rule() {
        use uwh_common::uwhportal::schedule::TimingRule;
        let mut schedule = make_schedule_with_referees("5", "Court 1");
        schedule.timing_rules = vec![TimingRule {
            name: "Standard".to_string(),
            team_timeout_count: 1,
            team_timeouts_counted_per_half: true,
            overtime_allowed: true,
            sudden_death_allowed: true,
            single_period: false,
            last_2_min_stop_time: true,
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            team_timeout_duration: Duration::from_secs(60),
            ot_half_play_duration: Duration::from_secs(300),
            ot_half_time_duration: Duration::from_secs(180),
            pre_overtime_break: Duration::from_secs(180),
            pre_sudden_death_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(240),
            game_block: None,
            sudden_death_max_duration: None,
        }];
        let snapshot = GameSnapshot {
            game_number: "5".to_string(),
            next_game_number: "6".to_string(),
            ..in_game_snapshot()
        };
        let rows_for = |mode: Mode| {
            game_info_rows(
                &snapshot,
                &cfg_all_on(),
                mode,
                cfg_all_on().game_block,
                false,
                Some(&schedule),
                None,
                None,
            )
        };
        // Hockey reads the Portal rule, so the schedule really reaches the cell...
        let hockey = last_right_cell(&rows_for(Mode::Hockey6V6)).expect("cell exists");
        assert_eq!(hockey.label, fl!("gi-stop-clock-last-2"));
        assert_eq!(hockey.value, bool_string(true));
        // ...and Rugby still leaves it blank, mid-game, whatever the rule says.
        let rugby = last_right_cell(&rows_for(Mode::Rugby)).expect("cell exists");
        assert_eq!(rugby, SettingCell::blank());
    }

    // Court 1: game 9 at 09:00 (played), 11 at 10:00 (forfeited), 12 at 11:00 (not
    // played), 13 at 12:00 (the next playable game). Game 10 at 10:30 is forfeited on
    // Court 2, so it must never be listed.
    fn schedule_with_skipped_games() -> Schedule {
        use uwh_common::uwhportal::schedule::{GameScore, GameScoreSide};
        let mut schedule = make_schedule_with_referees("9", "Court 1");
        let template = schedule.games["9"].clone();
        let at = |number: &str, court: &str, start| uwh_common::uwhportal::schedule::Game {
            number: number.to_string(),
            court: court.to_string(),
            start_time: start,
            ..template.clone()
        };
        let forfeited = GameScore {
            dark: None,
            light: Some(GameScoreSide {
                value: None,
                forfeit: true,
            }),
        };
        let mut g10 = at(
            "10",
            "Court 2",
            time::macros::datetime!(2026-08-05 10:30 UTC),
        );
        g10.score = Some(forfeited.clone());
        let mut g11 = at(
            "11",
            "Court 1",
            time::macros::datetime!(2026-08-05 10:00 UTC),
        );
        g11.score = Some(forfeited);
        let mut g12 = at(
            "12",
            "Court 1",
            time::macros::datetime!(2026-08-05 11:00 UTC),
        );
        g12.not_played = Some("BothTeamsWithdrew".to_string());
        let g13 = at(
            "13",
            "Court 1",
            time::macros::datetime!(2026-08-05 12:00 UTC),
        );
        for game in [g10, g11, g12, g13] {
            schedule.games.insert(game.number.clone(), game);
        }
        schedule
    }

    fn notes(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Note(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn between_games_lists_skipped_games_under_the_upcoming_block() {
        let schedule = schedule_with_skipped_games();
        let snapshot = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            game_number: "9".to_string(),
            next_game_number: "13".to_string(),
            ..GameSnapshot::default()
        };
        let rows = game_info_rows(
            &snapshot,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            Some(&schedule),
            None,
            Some(("9".to_string(), BlackWhiteBundle { black: 1, white: 2 })),
        );
        let current = rows
            .iter()
            .position(|r| {
                matches!(
                    r,
                    Row::GameBlock {
                        role: GameRole::Current,
                        ..
                    }
                )
            })
            .expect("the Current block is drawn");
        assert_eq!(
            rows[current + 1..current + 3],
            [
                Row::Note("Game 11 forfeited, skipped".to_string()),
                Row::Note("Game 12 not played, skipped".to_string()),
            ]
        );
        // Only those two: game 10 is on another court.
        assert_eq!(notes(&rows).len(), 2);
    }

    #[test]
    fn no_note_during_a_game_or_without_a_last_game() {
        let schedule = schedule_with_skipped_games();
        let in_game = GameSnapshot {
            game_number: "9".to_string(),
            next_game_number: "13".to_string(),
            ..in_game_snapshot()
        };
        let rows = game_info_rows(
            &in_game,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            Some(&schedule),
            None,
            Some(("9".to_string(), BlackWhiteBundle { black: 1, white: 2 })),
        );
        assert!(notes(&rows).is_empty(), "in game: {:?}", notes(&rows));

        let between = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            game_number: "9".to_string(),
            next_game_number: "13".to_string(),
            ..GameSnapshot::default()
        };
        let rows = game_info_rows(
            &between,
            &cfg_all_on(),
            Mode::Hockey6V6,
            cfg_all_on().game_block,
            true,
            Some(&schedule),
            None,
            None,
        );
        assert!(notes(&rows).is_empty(), "no last game: {:?}", notes(&rows));
    }

    #[test]
    fn no_note_when_the_last_game_was_on_another_court() {
        // After a court switch: the last game ended was game 8 on Court 2 at 09:00,
        // the upcoming one is game 13 on Court 1. Games 11 and 12 fall inside the
        // window on Court 1, but this refbox never stepped past them.
        let mut schedule = schedule_with_skipped_games();
        let g8 = uwh_common::uwhportal::schedule::Game {
            number: "8".to_string(),
            court: "Court 2".to_string(),
            ..schedule.games["9"].clone()
        };
        schedule.games.insert(g8.number.clone(), g8);
        let rows = skipped_game_notes(Some(&schedule), Some(&"8".to_string()), &"13".to_string());
        assert!(notes(&rows).is_empty(), "court switch: {:?}", notes(&rows));
        // Control: the same window from game 9 on Court 1 does list them.
        let rows = skipped_game_notes(Some(&schedule), Some(&"9".to_string()), &"13".to_string());
        assert_eq!(notes(&rows).len(), 2);
    }
}
