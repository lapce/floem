use std::{any::Any, rc::Rc};

use peniko::{Brush, color::palette::css};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use crate::{
    BorderBottomColor, BorderColor, BorderLeftColor, BorderRightColor, BorderTopColor,
    ExtractorField, Style, StyleKey, StyleProp, StylePropReader, StylePropValue, StyleValue,
    TextColor,
};

/// Reads the colors of a border. A side whose color no style sets has the text color, or black
/// where that is not set either. A side that a style sets to `None` has none.
#[doc(hidden)]
#[derive(Clone)]
pub struct BorderColorOrText;

/// What a side has where no style sets its color.
fn color_of_text(text: Option<peniko::Color>) -> Option<Brush> {
    Some(Brush::Solid(text.unwrap_or(css::BLACK)))
}

/// The color a side has by `style`, as the engine keeps it, if `prop` is a side's color and no
/// style sets it.
#[doc(hidden)]
pub fn unset_border_color(style: &Style, prop: StyleKey) -> Option<Rc<dyn Any>> {
    fn of<P: StyleProp<Type = Option<Brush>>>(
        style: &Style,
        prop: StyleKey,
    ) -> Option<Rc<dyn Any>> {
        if prop != P::key() || style.get_prop::<P>().is_some() {
            return None;
        }
        let color = color_of_text(style.get_prop::<TextColor>().flatten());
        Style::new().set(P::default(), color).get_raw(prop).cloned()
    }
    of::<BorderLeftColor>(style, prop)
        .or_else(|| of::<BorderTopColor>(style, prop))
        .or_else(|| of::<BorderRightColor>(style, prop))
        .or_else(|| of::<BorderBottomColor>(style, prop))
}

#[derive(Clone, Debug, Default)]
struct Side {
    /// The color that a style sets.
    set: Option<Option<Brush>>,
    moving: Option<Box<Moving>>,
}

/// On the way to the color the side has now.
#[derive(Clone, Debug)]
struct Moving {
    start: Instant,
    from: Option<Brush>,
    current: Option<Brush>,
}

impl Side {
    fn read<P: StyleProp<Type = Option<Brush>>>(
        &mut self,
        style: &Style,
        texts: [&Option<Brush>; 2],
        is_first: bool,
        now: &Instant,
        request_transition: &mut bool,
    ) -> bool {
        let [text_before, text] = texts;
        let before = self.get(text_before);
        let (set, is_animated) = match style.get_prop_style_value::<P>() {
            StyleValue::Context(_) => {
                unreachable!("context values should resolve during property reads")
            }
            StyleValue::Animated(color) => (Some(color), true),
            StyleValue::Val(color) => (Some(color), false),
            StyleValue::Unset | StyleValue::Base => (None, false),
        };
        let transition = style.get_transition::<P>();
        let is_other = set != self.set;
        self.set = set;
        if is_animated {
            *request_transition = true;
            self.moving = None;
        } else if is_other && !is_first && transition.is_some() {
            self.moving = Some(Box::new(Moving {
                start: *now,
                from: before.clone(),
                current: before.clone(),
            }));
        }
        if let Some(mut moving) = self.moving.take() {
            let to = self.get(text);
            let next = transition.and_then(|transition| {
                let time = now.saturating_duration_since(moving.start);
                let part = time.as_secs_f64() / transition.duration.as_secs_f64();
                let goes_on = time < transition.duration || !transition.easing.finished(part);
                goes_on
                    .then(|| moving.from.interpolate(&to, transition.easing.eval(part)))
                    .flatten()
            });
            if let Some(next) = next {
                *request_transition = true;
                moving.current = next;
                self.moving = Some(moving);
            }
        }
        before != self.get(text)
    }

    fn get(&self, text: &Option<Brush>) -> Option<Brush> {
        match (&self.moving, &self.set) {
            (Some(moving), _) => moving.current.clone(),
            (None, Some(color)) => color.clone(),
            (None, None) => text.clone(),
        }
    }
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct BorderColorState {
    left: Side,
    top: Side,
    right: Side,
    bottom: Side,
    text: ExtractorField<TextColor>,
    is_read: bool,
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
        let before = color_of_text(state.text.get());
        let mut text_moves = false;
        state.text.read(style, now, &mut text_moves);
        let after = color_of_text(state.text.get());
        let texts = [&before, &after];
        let is_first = !std::mem::replace(&mut state.is_read, true);
        let changed =
            state
                .left
                .read::<BorderLeftColor>(style, texts, is_first, now, request_transition)
                | state
                    .top
                    .read::<BorderTopColor>(style, texts, is_first, now, request_transition)
                | state.right.read::<BorderRightColor>(
                    style,
                    texts,
                    is_first,
                    now,
                    request_transition,
                )
                | state.bottom.read::<BorderBottomColor>(
                    style,
                    texts,
                    is_first,
                    now,
                    request_transition,
                );
        let sides = [&state.left, &state.top, &state.right, &state.bottom];
        *request_transition |= text_moves && sides.iter().any(|side| side.set.is_none());
        changed
    }

    fn get(state: &Self::State) -> Self::Type {
        let text = color_of_text(state.text.get());
        BorderColor {
            left: state.left.get(&text),
            top: state.top.get(&text),
            right: state.right.get(&text),
            bottom: state.bottom.get(&text),
        }
    }

    fn new() -> Self::State {
        BorderColorState {
            left: Side::default(),
            top: Side::default(),
            right: Side::default(),
            bottom: Side::default(),
            text: ExtractorField::new(),
            is_read: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Transition;
    use std::time::Duration;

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

    /// What the left side has at each time, in milliseconds.
    struct Clock {
        colors: ExtractorField<BorderColorOrText>,
        start: Instant,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                colors: ExtractorField::new(),
                start: Instant::now(),
            }
        }

        /// The red, the blue, and whether there is more to come.
        fn at(&mut self, ms: u64, style: &Style) -> (f32, f32, bool) {
            let mut goes_on = false;
            let now = self.start + Duration::from_millis(ms);
            self.colors.read(style, &now, &mut goes_on);
            match self.colors.get().left {
                Some(Brush::Solid(color)) => {
                    let [red, _, blue, _] = color.components;
                    (red, blue, goes_on)
                }
                other => panic!("{other:?}"),
            }
        }
    }

    fn glide() -> Transition {
        Transition::linear(Duration::from_millis(200))
    }

    #[test]
    fn a_side_glides_between_the_text_color_and_its_own() {
        let plain = Style::new()
            .color(css::RED)
            .transition_border_left_color(glide());
        let own = plain.clone().border_left_color(css::BLUE);
        let mut clock = Clock::new();
        assert_eq!(clock.at(0, &plain), (1.0, 0.0, false));
        assert_eq!(clock.at(1000, &own), (1.0, 0.0, true));
        let (red, blue, goes_on) = clock.at(1100, &own);
        assert!(0.0 < red && red < 1.0 && 0.0 < blue && blue < 1.0 && goes_on);
        assert_eq!(clock.at(1200, &own), (0.0, 1.0, false));
        assert_eq!(clock.at(2000, &plain), (0.0, 1.0, true));
        let (red, blue, goes_on) = clock.at(2100, &plain);
        assert!(0.0 < red && red < 1.0 && 0.0 < blue && blue < 1.0 && goes_on);
        assert_eq!(clock.at(2200, &plain), (1.0, 0.0, false));
    }

    #[test]
    fn a_text_color_that_changes_starts_no_glide_of_the_borders_own() {
        let red = Style::new()
            .color(css::RED)
            .transition_border_left_color(glide());
        let blue = red.clone().color(css::BLUE);
        let mut clock = Clock::new();
        clock.at(0, &red);
        assert_eq!(clock.at(1000, &blue), (0.0, 1.0, false));

        // On the way to the text color, a new one is where it goes.
        let own = red.clone().border_left_color(css::BLACK);
        clock.at(2000, &own);
        clock.at(3000, &red);
        let (red_part, ..) = clock.at(3100, &red);
        assert!(red_part > 0.0);
        let (red_part, blue_part, goes_on) = clock.at(3100, &blue);
        assert!(red_part == 0.0 && blue_part > 0.0 && goes_on);
        assert_eq!(clock.at(3200, &blue), (0.0, 1.0, false));
    }

    #[test]
    fn a_text_color_that_glides_takes_the_border_along() {
        let red = Style::new()
            .color(css::RED)
            .transition_color(glide())
            .transition_border_left_color(glide());
        let blue = red.clone().color(css::BLUE);
        let mut clock = Clock::new();
        clock.at(0, &red);
        clock.at(1000, &blue);
        let (red_part, blue_part, goes_on) = clock.at(1100, &blue);
        assert!(red_part > 0.0 && blue_part > 0.0 && goes_on);
        assert_eq!(clock.at(1200, &blue), (0.0, 1.0, false));
    }
}
