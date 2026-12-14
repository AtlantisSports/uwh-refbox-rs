//! Lays out the fouls on the FOULS AND WARNINGS summary page as one list that
//! fills columns top to bottom: column 1 first, then column 2, then a third
//! column, at which point every cell narrows so all three fit the box. Past
//! three full columns a new band of columns starts below the first and the box
//! scrolls; there is never a fourth column side by side.
//!
//! How many cells fit in a column depends on the height of the box on screen,
//! which only iced's `Widget::layout` knows. That is why this is a widget and
//! not a plain helper. The *decisions* are split out into `rows_that_fit` and
//! `flow_layout`, which are pure and tested without a window or renderer.
//!
//! One iced 0.13 quirk shapes the implementation: content inside a vertical
//! scrollable is laid out with unbounded height, so it cannot measure the box
//! itself. The height is therefore measured *outside* the scrollable, by
//! `MeasureRows`, and handed in to `FoulFlow` through a shared cell.

use super::{Message, SPACING, scrollable_style};
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, widget::scrollable,
};
use iced_core::{
    Clipboard, Layout, Shell, Widget, event, layout, mouse, overlay, renderer,
    widget::{
        Operation,
        tree::{self, Tree},
    },
};
use std::{cell::Cell, rc::Rc};

/// Height of one foul cell.
pub(super) const CELL_HEIGHT: f32 = 23.0;
/// Width of a foul cell while there are at most two columns.
pub(super) const NORMAL_CELL_WIDTH: f32 = 220.0;
/// Most columns side by side; more fouls than that start a new band below.
pub(super) const MAX_COLUMNS: usize = 3;

/// How many cells fit, one above the other, in a box `height` tall. Always at
/// least one, so a tiny or unmeasured box still shows every foul (it scrolls).
pub(super) fn rows_that_fit(height: f32) -> usize {
    if !height.is_finite() {
        return 1;
    }
    let rows = ((height + SPACING) / (CELL_HEIGHT + SPACING)).floor();
    if rows < 1.0 { 1 } else { rows as usize }
}

/// Where every cell goes, and how wide each one is.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FlowLayout {
    pub(super) cell_width: f32,
    /// Top-left corner of each cell, oldest foul first.
    pub(super) positions: Vec<Point>,
    /// Height of everything laid out, which is what the scrollable scrolls.
    pub(super) content_height: f32,
}

/// Places `count` cells in columns of `rows_fit`, filling each column top to
/// bottom before starting the next, in bands of at most `MAX_COLUMNS` columns.
///
/// The width comes from the column count of the whole list, so when a third
/// column appears every cell narrows together. A cell's slot (band, column,
/// row) never changes as more fouls are added; only its width can.
pub(super) fn flow_layout(count: usize, rows_fit: usize, box_width: f32) -> FlowLayout {
    if count == 0 {
        return FlowLayout {
            cell_width: NORMAL_CELL_WIDTH,
            positions: Vec::new(),
            content_height: 0.0,
        };
    }

    let rows_fit = rows_fit.max(1);
    let columns = MAX_COLUMNS.min(count.div_ceil(rows_fit));
    let gaps = (columns - 1) as f32 * SPACING;
    // Both bounds are constants with 0.0 < NORMAL_CELL_WIDTH, so `clamp`
    // cannot panic.
    let cell_width = ((box_width - gaps) / columns as f32).clamp(0.0, NORMAL_CELL_WIDTH);
    let band = MAX_COLUMNS * rows_fit;
    let row_step = CELL_HEIGHT + SPACING;

    let positions: Vec<Point> = (0..count)
        .map(|i| {
            let b = i / band;
            let k = i % band;
            let col = k / rows_fit;
            let row = k % rows_fit;
            Point::new(
                col as f32 * (cell_width + SPACING),
                (b * rows_fit) as f32 * row_step + row as f32 * row_step,
            )
        })
        .collect();

    let content_height = positions.iter().map(|p| p.y).fold(0.0_f32, f32::max) + CELL_HEIGHT;

    FlowLayout {
        cell_width,
        positions,
        content_height,
    }
}

/// The fouls box: the cells, flowed into columns, inside a vertical scroll.
/// The page calls only this.
pub(super) fn foul_columns<'a>(cells: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let shared = Rc::new(Cell::new(1));
    let flow = Element::new(FoulFlow {
        cells,
        rows_fit: shared.clone(),
    });
    let child = scrollable(flow)
        .style(scrollable_style)
        .height(Length::Fill);

    Element::new(MeasureRows {
        child: child.into(),
        rows_fit: shared,
    })
}

/// Measures the height the box really has, before the scrollable hides it.
///
/// Inside a vertical scrollable every child sees unbounded height, so the flow
/// cannot tell how many cells fit a column. This wrapper sits outside the
/// scrollable, records `rows_that_fit` for the height it is given, and is
/// otherwise invisible: its layout node, widget tree, events and drawing are
/// all the child's own, so the scrollable still scrolls by wheel and by touch.
struct MeasureRows<'a> {
    child: Element<'a, Message>,
    rows_fit: Rc<Cell<usize>>,
}

impl Widget<Message, Theme, Renderer> for MeasureRows<'_> {
    fn tag(&self) -> tree::Tag {
        self.child.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.child.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.child.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.child.as_widget().diff(tree);
    }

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
        self.rows_fit.set(rows_that_fit(limits.max().height));
        self.child.as_widget().layout(tree, renderer, limits)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.child
            .as_widget()
            .operate(tree, layout, renderer, operation);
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
        self.child.as_widget_mut().on_event(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.child
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.child
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.child
            .as_widget_mut()
            .overlay(tree, layout, renderer, translation)
    }
}

/// Places the cells where `flow_layout` says, using the row count that
/// `MeasureRows` measured outside the scrollable. Its own height is the height
/// of the laid-out cells, which is what the scrollable scrolls over.
struct FoulFlow<'a> {
    cells: Vec<Element<'a, Message>>,
    rows_fit: Rc<Cell<usize>>,
}

impl Widget<Message, Theme, Renderer> for FoulFlow<'_> {
    fn children(&self) -> Vec<Tree> {
        self.cells.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.cells);
    }

    fn size(&self) -> Size<Length> {
        // Shrink, not Fill, vertically: a scrollable rejects content that
        // fills the direction it scrolls in.
        Size {
            width: Length::Fill,
            height: Length::Shrink,
        }
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let box_width = limits.max().width;
        let flow = flow_layout(self.cells.len(), self.rows_fit.get(), box_width);
        let size = Size::new(flow.cell_width, CELL_HEIGHT);
        let cell_limits = layout::Limits::new(size, size);

        let children = self
            .cells
            .iter()
            .zip(tree.children.iter_mut())
            .zip(flow.positions.iter())
            .map(|((cell, state), position)| {
                cell.as_widget()
                    .layout(state, renderer, &cell_limits)
                    .move_to(*position)
            })
            .collect();

        layout::Node::with_children(Size::new(box_width, flow.content_height), children)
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
        for ((cell, state), cell_layout) in self
            .cells
            .iter()
            .zip(tree.children.iter())
            .zip(layout.children())
        {
            cell.as_widget()
                .draw(state, renderer, theme, style, cell_layout, cursor, viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: f32 = SPACING;
    const H: f32 = CELL_HEIGHT;
    const EPS: f32 = 0.001;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < EPS
    }

    #[test]
    fn no_fouls_is_empty() {
        let flow = flow_layout(0, 4, 460.0);
        assert!(flow.positions.is_empty());
        assert!(close(flow.content_height, 0.0));
    }

    #[test]
    fn zero_height_fits_one_row() {
        assert_eq!(rows_that_fit(0.0), 1);
        assert_eq!(rows_that_fit(f32::INFINITY), 1);
        assert_eq!(rows_that_fit(4.0 * H + 3.0 * S), 4);
        assert_eq!(rows_that_fit(4.0 * H + 3.0 * S - 0.5), 3);
    }

    #[test]
    fn fills_column_one_first() {
        let flow = flow_layout(3, 4, 460.0);
        assert!(close(flow.cell_width, 220.0));
        let expected_y = [0.0, H + S, 2.0 * (H + S)];
        for (p, y) in flow.positions.iter().zip(expected_y) {
            assert!(close(p.x, 0.0), "{p:?}");
            assert!(close(p.y, y), "{p:?}");
        }
        assert_eq!(flow.positions.len(), 3);
    }

    #[test]
    fn fifth_foul_starts_column_two() {
        let flow = flow_layout(5, 4, 460.0);
        assert!(close(flow.cell_width, 220.0));
        let p = flow.positions[4];
        assert!(close(p.x, 220.0 + S), "{p:?}");
        assert!(close(p.y, 0.0), "{p:?}");
    }

    #[test]
    fn third_column_squeezes() {
        let flow = flow_layout(9, 4, 460.0);
        let w = (460.0 - 2.0 * S) / 3.0;
        assert!(close(flow.cell_width, w));
        let p = flow.positions[8];
        assert!(close(p.x, 2.0 * (w + S)), "{p:?}");
        assert!(close(p.y, 0.0), "{p:?}");
    }

    #[test]
    fn fourth_column_starts_a_second_band() {
        let flow = flow_layout(13, 4, 460.0);
        let p = flow.positions[12];
        assert!(close(p.x, 0.0), "{p:?}");
        assert!(close(p.y, 4.0 * (H + S)), "{p:?}");
        assert!(close(flow.content_height, 4.0 * (H + S) + H));
    }

    #[test]
    fn cells_never_overflow_box() {
        for count in 1..=40 {
            for box_width in [150.0, 300.0, 460.0, 900.0] {
                let flow = flow_layout(count, 4, box_width);
                assert!(flow.cell_width <= 220.0);
                for p in &flow.positions {
                    assert!(
                        p.x + flow.cell_width <= box_width + 0.01,
                        "count {count}, width {box_width}: {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn adding_a_foul_never_moves_earlier_ones() {
        let slot = |flow: &FlowLayout, i: usize| {
            let p = flow.positions[i];
            (p.y.round(), (p.x / (flow.cell_width + S)).round())
        };
        for count in 1..40 {
            let before = flow_layout(count, 4, 460.0);
            let after = flow_layout(count + 1, 4, 460.0);
            for i in 0..count {
                assert_eq!(slot(&before, i), slot(&after, i), "count {count}, cell {i}");
            }
        }
    }
}
