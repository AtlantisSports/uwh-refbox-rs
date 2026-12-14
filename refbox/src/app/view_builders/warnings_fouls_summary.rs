use super::foul_columns::foul_columns;
use super::*;
use iced::widget::scrollable;
use iced::{
    Element, Length,
    alignment::{Horizontal, Vertical},
    widget::{column, container, row, text},
};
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

pub(in super::super) fn build_warnings_summary_page<'a>(
    data: ViewData<'_, '_>,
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

    let fouls_container = container(column![
        text(fl!("fouls"))
            .size(SMALL_PLUS_TEXT)
            .align_y(Vertical::Top)
            .align_x(Horizontal::Center)
            .width(Length::Fill),
        container(foul_columns(
            fouls_in_order
                .iter()
                .map(|(color, foul)| make_foul_summary_cell(foul, *color, &foul_names).into())
                .collect()
        ))
        .padding(PADDING)
        .width(Length::Fill)
        .height(Length::Fill)
    ])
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
