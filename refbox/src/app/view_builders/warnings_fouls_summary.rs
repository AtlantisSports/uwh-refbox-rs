use super::foul_columns::{cell_width, foul_page, measured, rows_that_fit};
use super::*;
use iced::widget::scrollable;
use iced::{
    Element, Length, Padding, Pixels, Size,
    alignment::{Horizontal, Vertical},
    widget::{column, container, row, text},
};
use iced_core::text::LineHeight;
use uwh_common::{color::Color as GameColor, game_snapshot::InfractionSnapshot};

/// Every distinct foul name the page shows, handed to each foul cell so that
/// all the names are sized together (PO walk 2026-12-14). Every name shown must
/// be in it: a name left out could be drawn larger than the rest.
fn summary_foul_names(fouls: &[(Option<GameColor>, InfractionSnapshot)]) -> Vec<String> {
    let mut names: Vec<String> = fouls
        .iter()
        .map(|(_, foul)| inf_short_name(foul.infraction))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Everything inside the FOULS box, for a box of `size`: the title, the fouls
/// reading across, and the arrows once the fouls no longer fit.
fn build_fouls_box<'a>(
    size: Size,
    fouls: &[(Option<GameColor>, InfractionSnapshot)],
    names: &[String],
    foul_line: usize,
) -> Element<'a, Message> {
    // Fixed, so that the room left for the fouls is known here.
    let title_height = LineHeight::default().to_absolute(Pixels(SMALL_PLUS_TEXT)).0;
    let title = text(fl!("fouls"))
        .size(SMALL_PLUS_TEXT)
        .align_y(Vertical::Top)
        .align_x(Horizontal::Center)
        .width(Length::Fill)
        .height(Length::Fixed(title_height));

    let grid_height = size.height - title_height - 2.0 * PADDING;
    let page = foul_page(fouls.len(), rows_that_fit(grid_height), foul_line);

    let controls_width = if page.scroll.is_some() {
        MIN_BUTTON_SIZE + PADDING
    } else {
        0.0
    };
    let width = cell_width(page.columns, size.width - controls_width - 2.0 * PADDING);

    // A cell squashed to nothing trips a debug assert in `iced_tiny_skia`, so a
    // box with no room for one shows the title alone.
    let grid = if width > 0.0 && grid_height > 0.0 {
        // `shown` always lies within `0..fouls.len()` and `columns` is at least
        // one, so neither the slice nor `chunks` can panic.
        column(fouls[page.shown].chunks(page.columns).map(|line| {
            row(line.iter().map(|(color, foul)| {
                make_foul_summary_cell(foul, *color, names)
                    .width(Length::Fixed(width))
                    .into()
            }))
            .spacing(SPACING)
            .into()
        }))
        .spacing(SPACING)
    } else {
        column![]
    };

    let list = column![
        title,
        container(grid)
            .padding(PADDING)
            .width(Length::Fill)
            .height(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let Some(scroll) = page.scroll else {
        return list.into();
    };

    let between_arrows = size.height - 2.0 * (PADDING + MIN_BUTTON_SIZE + SPACING);
    // The same debug assert: below this the down arrow would have no height.
    if between_arrows <= -MIN_BUTTON_SIZE {
        return list.into();
    }

    let show_from = |line| Message::ShowFoulsFrom { line };
    let controls = scroll_controls(
        scroll.up_to.map(show_from),
        scroll.down_to.map(show_from),
        scroll.above,
        scroll.visible,
        scroll.below,
        between_arrows >= 3.0 * PADDING,
        blue_button,
    );

    row![
        list,
        container(controls)
            .padding(Padding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: 0.0,
            })
            .height(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

pub(in super::super) fn build_warnings_summary_page<'a>(
    data: ViewData<'_, '_>,
    foul_line: usize,
) -> Element<'a, Message> {
    let ViewData {
        snapshot,
        mode,
        clock,
        portal_indicator,
        fouls_in_order,
        ..
    } = data;

    let warnings_container = container(column![
        text(fl!("warnings"))
            .size(SMALL_PLUS_TEXT)
            .align_y(Vertical::Top)
            .align_x(Horizontal::Center)
            .width(Length::Fill),
        scrollable(
            row(snapshot.warnings.iter().map(|(color, warns)| column(
                warns.iter().rev().map(|warning| make_warning_container(
                    warning,
                    Some(color),
                    false
                )
                .into())
            )
            .spacing(SPACING)
            .width(Length::Fill)
            .padding(PADDING)
            .into()))
            .spacing(SPACING)
        )
        .style(scrollable_style)
    ])
    .style(light_gray_container)
    .width(Length::Fill)
    .height(Length::Fill);

    let foul_names = summary_foul_names(&fouls_in_order);

    let fouls_container = container(measured(move |size| {
        build_fouls_box(size, &fouls_in_order, &foul_names, foul_line)
    }))
    .style(light_gray_container)
    .width(Length::Fill)
    .height(Length::Fill);

    let warnings_and_fouls_row = row![
        fouls_container.width(Length::Fill),
        warnings_container.width(Length::Fill)
    ]
    .spacing(SPACING)
    .width(Length::Fill);

    column![
        make_game_time_button(snapshot, false, false, mode, clock, portal_indicator, None),
        warnings_and_fouls_row.height(Length::Fill),
        row![
            make_chrome_button(fl!("back"))
                .style(red_button)
                .width(Length::Fill)
                .on_press(Message::ConfigEditComplete),
            make_chrome_button(fl!("edit-fouls"))
                .style(orange_button)
                .width(Length::Fill)
                .on_press(Message::FoulOverview),
            make_chrome_button(fl!("edit-warnings"))
                .style(blue_button)
                .width(Length::Fill)
                .on_press(Message::WarningOverview),
        ]
        .spacing(SPACING)
        .width(Length::Fill),
    ]
    .spacing(SPACING)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uwh_common::game_snapshot::Infraction;

    fn foul(infraction: Infraction) -> InfractionSnapshot {
        InfractionSnapshot {
            player_number: Some(7),
            infraction,
        }
    }

    #[test]
    fn every_shown_foul_name_is_shared_once() {
        let fouls = vec![
            (Some(GameColor::Black), foul(Infraction::FreeArm)),
            (None, foul(Infraction::DelayOfGame)),
            (Some(GameColor::White), foul(Infraction::FreeArm)),
            (Some(GameColor::White), foul(Infraction::GrabbingTheBarrier)),
        ];
        let names = summary_foul_names(&fouls);
        assert_eq!(names.len(), 3);
        for (_, f) in &fouls {
            assert!(names.contains(&inf_short_name(f.infraction)));
        }
    }

    #[test]
    fn no_fouls_share_no_names() {
        assert!(summary_foul_names(&[]).is_empty());
    }
}
