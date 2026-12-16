//! Decides how the entries in each box of the FOULS AND WARNINGS summary page are
//! arranged: fouls in one box, warnings in the other. They read across, oldest
//! first: one column while they fit in one, then two. The up and down arrows stay
//! beside the list, grey until there are more entries than two columns hold. Only
//! a box too short for them goes without.
//!
//! How many lines fit depends on the height of the box on screen, which only
//! iced's `Widget::layout` knows, and the arrows and the entries must agree on it.
//! That is why `measured` builds the box during layout, from its real size. The
//! *decisions* are split out into `rows_that_fit`, `summary_page` and `cell_width`,
//! which are pure and tested without a window or renderer.

use super::{Message, SPACING};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme};
use iced_core::{
    Clipboard, Layout, Shell, Widget, event, layout, mouse, renderer,
    widget::{Operation, tree::Tree},
};
use std::{cell::RefCell, ops::Range, slice};

/// Height of one cell, a foul or a warning.
pub(super) const CELL_HEIGHT: f32 = 23.0;

/// How many cells fit, one above the other, in a box `height` tall. Always at
/// least one, so a page is never empty while there are entries. A box too short
/// for the arrows shows only the first entries.
pub(super) fn rows_that_fit(height: f32) -> usize {
    if !height.is_finite() {
        return 1;
    }
    let rows = ((height + SPACING) / (CELL_HEIGHT + SPACING)).floor();
    if rows < 1.0 { 1 } else { rows as usize }
}

/// What one summary box shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SummaryPage {
    /// Entries side by side on each line; at least one.
    pub(super) columns: usize,
    /// Which entries are on screen, counting from the oldest. Always lies within
    /// `0..count`.
    pub(super) shown: Range<usize>,
    /// For the arrows and the bar between them. Both presses are `None` when
    /// every entry is on screen, which draws the arrows grey.
    pub(super) scroll: SummaryScroll,
}

/// Where the list stands in the box, in lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SummaryScroll {
    pub(super) above: usize,
    /// How many lines the box holds, filled or not.
    pub(super) visible: usize,
    pub(super) below: usize,
    /// The top line after a press of the up arrow; `None` at the start.
    pub(super) up_to: Option<usize>,
    /// The top line after a press of the down arrow; `None` at the end.
    pub(super) down_to: Option<usize>,
}

/// Arranges `count` entries in a box `lines_fit` lines tall, with `top_line` at the
/// top if the list has to scroll.
///
/// `top_line` may be out of date (a new game empties the list while the page is
/// open), so it is pulled back to the last position that still fills the box.
pub(super) fn summary_page(count: usize, lines_fit: usize, top_line: usize) -> SummaryPage {
    let lines_fit = lines_fit.max(1);
    let columns = if count <= lines_fit { 1 } else { 2 };

    let lines = count.div_ceil(columns);
    // Zero when every entry fits, which leaves both arrows with nowhere to go.
    let last = lines.saturating_sub(lines_fit);
    let top = top_line.min(last);
    let step = (lines_fit / 2).max(1);

    SummaryPage {
        columns,
        shown: columns * top..(columns * (top + lines_fit)).min(count),
        scroll: SummaryScroll {
            above: top,
            visible: lines_fit,
            below: last - top,
            up_to: (top > 0).then(|| top.saturating_sub(step)),
            down_to: (top < last).then(|| (top + step).min(last)),
        },
    }
}

/// Width of each of `columns` cells sharing a line `box_width` wide: an equal
/// share of what the gaps leave, so together they fill the line.
pub(super) fn cell_width(columns: usize, box_width: f32) -> f32 {
    let columns = columns.max(1);
    let gaps = (columns - 1) as f32 * SPACING;
    ((box_width - gaps) / columns as f32).max(0.0)
}

/// Fills the space it is given with whatever `build` returns for that size.
pub(super) fn measured<'a>(
    build: impl Fn(Size) -> Element<'a, Message> + 'a,
) -> Element<'a, Message> {
    Element::new(Measured {
        build: Box::new(build),
        content: RefCell::new(None),
    })
}

struct Measured<'a> {
    build: Box<dyn Fn(Size) -> Element<'a, Message> + 'a>,
    /// What `build` returned at the last `layout`, which only has `&self`.
    content: RefCell<Option<Element<'a, Message>>>,
}

// `children` and `diff` are deliberately left as their do-nothing defaults: the
// content does not exist until `layout`, which reconciles the tree itself.
// Clearing the children in `diff` would lose a button press that spans a
// redraw, because the pressed state lives in the tree.
impl Widget<Message, Theme, Renderer> for Measured<'_> {
    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fill,
            height: Length::Fill,
        }
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let content = (self.build)(size);
        tree.diff_children(slice::from_ref(&content));

        let node = content.as_widget().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        *self.content.borrow_mut() = Some(content);

        layout::Node::with_children(size, vec![node])
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.borrow();
        if let (Some(content), Some(state), Some(layout)) = (
            content.as_ref(),
            tree.children.first_mut(),
            layout.children().next(),
        ) {
            content
                .as_widget()
                .operate(state, layout, renderer, operation);
        }
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        match (
            self.content.get_mut(),
            tree.children.first_mut(),
            layout.children().next(),
        ) {
            (Some(content), Some(state), Some(layout)) => content.as_widget_mut().on_event(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
            ),
            _ => event::Status::Ignored,
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let content = self.content.borrow();
        match (
            content.as_ref(),
            tree.children.first(),
            layout.children().next(),
        ) {
            (Some(content), Some(state), Some(layout)) => content
                .as_widget()
                .mouse_interaction(state, layout, cursor, viewport, renderer),
            _ => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let content = self.content.borrow();
        if let (Some(content), Some(state), Some(layout)) = (
            content.as_ref(),
            tree.children.first(),
            layout.children().next(),
        ) {
            content
                .as_widget()
                .draw(state, renderer, theme, style, layout, cursor, viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: f32 = SPACING;
    const H: f32 = CELL_HEIGHT;

    #[test]
    fn zero_height_fits_one_row() {
        assert_eq!(rows_that_fit(0.0), 1);
        assert_eq!(rows_that_fit(f32::INFINITY), 1);
        assert_eq!(rows_that_fit(4.0 * H + 3.0 * S), 4);
        assert_eq!(rows_that_fit(4.0 * H + 3.0 * S - 0.5), 3);
    }

    #[test]
    fn columns_follow_the_count() {
        for (count, columns) in [(0, 1), (1, 1), (10, 1), (11, 2), (20, 2)] {
            assert_eq!(
                summary_page(count, 10, 0),
                SummaryPage {
                    columns,
                    shown: 0..count,
                    scroll: SummaryScroll {
                        above: 0,
                        visible: 10,
                        below: 0,
                        up_to: None,
                        down_to: None,
                    },
                },
                "count {count}"
            );
        }
        for (count, below, down_to) in [(21, 1, 1), (31, 6, 5)] {
            assert_eq!(
                summary_page(count, 10, 0),
                SummaryPage {
                    columns: 2,
                    shown: 0..20,
                    scroll: SummaryScroll {
                        above: 0,
                        visible: 10,
                        below,
                        up_to: None,
                        down_to: Some(down_to),
                    },
                },
                "count {count}"
            );
        }
    }

    #[test]
    fn a_press_moves_ten_fouls_and_stops_at_the_end() {
        let page = summary_page(31, 10, 5);
        assert_eq!(page.shown, 10..30);
        assert_eq!(page.scroll.up_to, Some(0));
        assert_eq!(page.scroll.down_to, Some(6));

        let page = summary_page(31, 10, 6);
        assert_eq!(page.shown, 12..31);
        assert_eq!(page.scroll.up_to, Some(1));
        assert_eq!(page.scroll.down_to, None);
    }

    #[test]
    fn a_stale_position_is_pulled_back() {
        assert_eq!(summary_page(31, 10, 99), summary_page(31, 10, 6));
        let empty = summary_page(0, 10, 6);
        assert_eq!(empty, summary_page(0, 10, 0));
        assert_eq!(empty.shown, 0..0);
        assert_eq!(empty.scroll.up_to, None);
        assert_eq!(empty.scroll.down_to, None);
    }

    #[test]
    fn every_foul_is_reachable() {
        for count in 1..=60 {
            for lines_fit in 1..=12 {
                let mut seen = vec![false; count];
                let mut line = Some(0);
                let mut steps = 0;
                while let Some(top) = line {
                    let page = summary_page(count, lines_fit, top);
                    for i in page.shown {
                        seen[i] = true;
                    }
                    line = page.scroll.down_to;
                    steps += 1;
                    assert!(steps < 100, "count {count}, lines {lines_fit}: never ends");
                }
                assert!(
                    seen.iter().all(|seen| *seen),
                    "count {count}, lines {lines_fit}: {seen:?}"
                );
            }
        }
    }

    #[test]
    fn no_room_counts_as_one_line() {
        assert_eq!(summary_page(4, 0, 0), summary_page(4, 1, 0));
        let page = summary_page(4, 0, 0);
        assert_eq!(page.scroll.down_to, Some(1));
        assert_eq!(page.shown, 0..2);
    }

    #[test]
    fn cells_fill_the_box() {
        for columns in 1..=2 {
            for box_width in [150.0, 300.0, 347.0, 444.0, 900.0] {
                let width = cell_width(columns, box_width);
                let used = columns as f32 * width + (columns - 1) as f32 * S;
                assert!(
                    (used - box_width).abs() <= 0.01,
                    "{columns} columns in {box_width}: {used}"
                );
            }
        }
        assert_eq!(cell_width(2, 4.0), 0.0);
    }
}
