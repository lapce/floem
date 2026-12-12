use peniko::kurbo::{Insets, Rect, Vec2};

/// A sticky box's thresholds: its insets, resolved, with `None` for `auto`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct StickyInsets {
    pub(crate) top: Option<f64>,
    pub(crate) right: Option<f64>,
    pub(crate) bottom: Option<f64>,
    pub(crate) left: Option<f64>,
}

/// How far a sticky box moves from where layout put it (CSS Positioned Layout 3, section 3.4).
///
/// All rects share one space, the scroll container's unscrolled content. `border_box` is the
/// box as laid out, `margin` its margins, `containing_block` its parent's content box and
/// `scrollport` the part of the content the scroll container shows. When top and bottom both
/// apply, top wins, and left wins over right.
pub(crate) fn sticky_offset(
    border_box: Rect,
    margin: Insets,
    containing_block: Rect,
    scrollport: Rect,
    insets: StickyInsets,
) -> Vec2 {
    let margin_box = border_box + margin;
    let axis = |start: Option<f64>,
                end: Option<f64>,
                box_start: f64,
                box_end: f64,
                margin_start: f64,
                margin_end: f64,
                block_start: f64,
                block_end: f64,
                port_start: f64,
                port_end: f64| {
        let mut offset = 0.0;
        if let Some(end) = end {
            let push = (port_end - end) - box_end;
            if push < 0.0 {
                offset = push.max(block_start - margin_start).min(0.0);
            }
        }
        if let Some(start) = start {
            let push = (port_start + start) - box_start;
            if push > 0.0 {
                let pushed = push.min(block_end - margin_end).max(0.0);
                if pushed > 0.0 {
                    offset = pushed;
                }
            }
        }
        offset
    };
    Vec2::new(
        axis(
            insets.left,
            insets.right,
            border_box.x0,
            border_box.x1,
            margin_box.x0,
            margin_box.x1,
            containing_block.x0,
            containing_block.x1,
            scrollport.x0,
            scrollport.x1,
        ),
        axis(
            insets.top,
            insets.bottom,
            border_box.y0,
            border_box.y1,
            margin_box.y0,
            margin_box.y1,
            containing_block.y0,
            containing_block.y1,
            scrollport.y0,
            scrollport.y1,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{StickyInsets, sticky_offset};
    use peniko::kurbo::{Insets, Rect, Vec2};

    const TOP: StickyInsets = StickyInsets {
        top: Some(0.0),
        right: None,
        bottom: None,
        left: None,
    };

    fn port(y: f64) -> Rect {
        Rect::new(0.0, y, 100.0, y + 100.0)
    }

    #[test]
    fn a_box_inside_the_scrollport_does_not_move() {
        let offset = sticky_offset(
            Rect::new(0.0, 30.0, 100.0, 50.0),
            Insets::ZERO,
            Rect::new(0.0, 30.0, 100.0, 180.0),
            port(0.0),
            TOP,
        );
        assert_eq!(offset, Vec2::ZERO);
    }

    #[test]
    fn a_box_stops_at_the_end_of_its_containing_block() {
        let offset = sticky_offset(
            Rect::new(0.0, 30.0, 100.0, 50.0),
            Insets::ZERO,
            Rect::new(0.0, 30.0, 100.0, 180.0),
            port(170.0),
            TOP,
        );
        assert_eq!(
            offset,
            Vec2::new(0.0, 130.0),
            "pushed to 160, its block ends at 180"
        );
    }

    #[test]
    fn a_margin_keeps_its_space_inside_the_containing_block() {
        let offset = sticky_offset(
            Rect::new(0.0, 30.0, 100.0, 50.0),
            Insets::uniform_xy(0.0, 5.0),
            Rect::new(0.0, 25.0, 100.0, 180.0),
            port(170.0),
            TOP,
        );
        assert_eq!(
            offset,
            Vec2::new(0.0, 125.0),
            "the bottom margin stays inside the block"
        );
    }

    #[test]
    fn top_wins_over_bottom() {
        let both = StickyInsets {
            top: Some(0.0),
            bottom: Some(0.0),
            ..StickyInsets::default()
        };
        let offset = sticky_offset(
            Rect::new(0.0, 0.0, 100.0, 150.0),
            Insets::ZERO,
            Rect::new(0.0, -100.0, 100.0, 400.0),
            port(20.0),
            both,
        );
        assert_eq!(
            offset,
            Vec2::new(0.0, 20.0),
            "bottom alone would move it by -30"
        );
    }

    #[test]
    fn left_wins_over_right() {
        let both = StickyInsets {
            left: Some(0.0),
            right: Some(0.0),
            ..StickyInsets::default()
        };
        let offset = sticky_offset(
            Rect::new(0.0, 0.0, 150.0, 20.0),
            Insets::ZERO,
            Rect::new(-100.0, 0.0, 400.0, 100.0),
            Rect::new(20.0, 0.0, 120.0, 100.0),
            both,
        );
        assert_eq!(
            offset,
            Vec2::new(20.0, 0.0),
            "right alone would move it by -30"
        );
    }

    #[test]
    fn auto_insets_never_move_the_box() {
        let offset = sticky_offset(
            Rect::new(0.0, 30.0, 100.0, 50.0),
            Insets::ZERO,
            Rect::new(0.0, 0.0, 100.0, 400.0),
            port(170.0),
            StickyInsets::default(),
        );
        assert_eq!(offset, Vec2::ZERO);
    }
}
