use crate::platform::Instant;

use super::{
    BorderBottomColor, BorderColor, BorderLeftColor, BorderRightColor, BorderTopColor,
    ExtractorField, Style, StyleProp, StylePropReader, TextColor,
};
use peniko::{Brush, color::palette::css};

/// Reads the colors of a border. A side whose color no style sets has the text color, or black
/// where that is not set either. A side that a style sets to `None` has none.
#[derive(Clone)]
pub(crate) struct BorderColorOrText;

/// The color of a side, and whether a style sets it.
type Side<P> = (ExtractorField<P>, bool);

#[derive(Clone, Debug)]
pub(crate) struct BorderColorState {
    left: Side<BorderLeftColor>,
    top: Side<BorderTopColor>,
    right: Side<BorderRightColor>,
    bottom: Side<BorderBottomColor>,
    text: ExtractorField<TextColor>,
}

fn read<P: StyleProp>(
    (color, is_set): &mut Side<P>,
    style: &Style,
    now: &Instant,
    request_transition: &mut bool,
) -> bool {
    let was_set = std::mem::replace(is_set, style.get_prop::<P>().is_some());
    color.read(style, now, request_transition) | (was_set != *is_set)
}

fn get<P: StyleProp<Type = Option<Brush>>>(
    (color, is_set): &Side<P>,
    text: &Brush,
) -> Option<Brush> {
    match is_set {
        true => color.get(),
        false => Some(text.clone()),
    }
}

impl StylePropReader for BorderColorOrText {
    type State = BorderColorState;
    type Type = BorderColor;

    fn read(
        state: &mut Self::State,
        style: &Style,
        now: &Instant,
        request_transition: &mut bool,
    ) -> bool {
        read(&mut state.left, style, now, request_transition)
            | read(&mut state.top, style, now, request_transition)
            | read(&mut state.right, style, now, request_transition)
            | read(&mut state.bottom, style, now, request_transition)
            | state.text.read(style, now, request_transition)
    }

    fn get(state: &Self::State) -> Self::Type {
        let text = Brush::Solid(state.text.get().unwrap_or(css::BLACK));
        BorderColor {
            left: get(&state.left, &text),
            top: get(&state.top, &text),
            right: get(&state.right, &text),
            bottom: get(&state.bottom, &text),
        }
    }

    fn new() -> Self::State {
        BorderColorState {
            left: (ExtractorField::new(), false),
            top: (ExtractorField::new(), false),
            right: (ExtractorField::new(), false),
            bottom: (ExtractorField::new(), false),
            text: ExtractorField::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_that_no_style_colors_is_black_without_a_text_color() {
        let mut colors = ExtractorField::<BorderColorOrText>::new();
        let mut read = |style: Style| {
            let changed = colors.read(&style, &Instant::now(), &mut false);
            let BorderColor { left, right, .. } = colors.get();
            (changed, [left, right])
        };
        let [black, red, blue] = [css::BLACK, css::RED, css::BLUE].map(|c| Some(Brush::Solid(c)));
        let plain = Style::new();
        assert_eq!(read(plain.clone()), (false, [black.clone(), black.clone()]));
        let none = plain.set(BorderLeftColor, None);
        assert_eq!(read(none.clone()), (true, [None, black]));
        let colored = none.color(css::RED);
        assert_eq!(read(colored.clone()), (true, [None, red]));
        let both = colored.border_right_color(css::BLUE);
        assert_eq!(read(both.clone()), (true, [None, blue.clone()]));
        assert_eq!(read(both), (false, [None, blue]));
    }
}
