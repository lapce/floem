use floem::prelude::*;

mod rating;

use rating::{DotColor, Rating, RatingClass};

fn app_view() -> impl IntoView {
    let stars = RwSignal::new(3);
    Stack::vertical()
        .children((
            Label::new(move || format!("{} of 5", stars.get())),
            Rating::new(move || stars.get()).on_change(move |value| stars.set(value)),
            Rating::new(move || stars.get())
                .on_change(move |value| stars.set(value))
                .style(|s| s.set(DotColor, palette::css::SEA_GREEN)),
        ))
        .style(|s| {
            s.size_full()
                .items_center()
                .justify_center()
                .row_gap(10)
                .class(RatingClass, |s| s.font_size(30).padding(5).border_radius(5))
        })
}

fn main() {
    Application::launch(app_view);
}

#[cfg(test)]
mod tests {
    use floem::accesskit::Role;
    use floem::kurbo::{Shape, Size};
    use floem::paint::PaintEntry;
    use floem::peniko::Brush;
    use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use floem_test::AccessibilityExt;
    use floem_test::kittest::{NodeT, Queryable};
    use floem_test::prelude::*;

    use super::*;

    struct Scene {
        harness: HeadlessHarness,
        rating: ViewId,
        value: RwSignal<usize>,
        picked: RwSignal<Vec<usize>>,
        font_size: RwSignal<f64>,
    }

    /// A rating of 2 with dots of 20, 5 from the corner of a window with a blue `RatingClass`.
    fn scene() -> Scene {
        let (value, font_size) = (RwSignal::new(2), RwSignal::new(20.0));
        let picked = RwSignal::new(Vec::new());
        let id = ViewRef::new();
        let mut harness = HeadlessHarness::open(
            |_| {
                let rating = Rating::new(move || value.get())
                    .on_change(move |new| picked.update(|picked| picked.push(new)))
                    .view_ref(id);
                Stack::new().children(rating).style(move |s| {
                    s.items_start()
                        .font_size(font_size.get())
                        .class(RatingClass, |s| {
                            s.padding(5).set(DotColor, palette::css::BLUE)
                        })
                })
            },
            (300.0, 100.0),
        );
        harness.settle().unwrap();
        let rating = id.get_untracked().unwrap();
        Scene {
            harness,
            rating,
            value,
            picked,
            font_size,
        }
    }

    impl Scene {
        /// Where the middle of each dot drawn is, from left to right, and whether it is filled.
        fn dots(&mut self) -> Vec<(f64, bool)> {
            let record = self.harness.paint_record();
            let dots = record.draws_of(self.rating).filter_map(|draw| {
                let PaintEntry::Fill {
                    path,
                    transform,
                    brush: Brush::Solid(color),
                    ..
                } = draw
                else {
                    return None;
                };
                let blue = palette::css::BLUE;
                assert_eq!(color.with_alpha(1.0), blue, "the class's color");
                let bounds = (*transform * path).bounding_box();
                let size = self.font_size.get_untracked() * 0.8;
                assert!((bounds.width() - size).abs() < 0.1, "{bounds:?}");
                Some((bounds.center().x.round(), *color == blue))
            });
            dots.collect()
        }

        fn press(&mut self, key: NamedKey, code: Code) {
            self.harness
                .key_press(Key::Named(key), code, Modifiers::empty());
            self.harness.settle().unwrap();
        }
    }

    #[test]
    fn a_rating_draws_a_dot_for_each_step_and_follows_its_signal() {
        let mut scene = scene();
        let middles = [15.0, 35.0, 55.0, 75.0, 95.0];
        for value in [2, 4, 0, 5] {
            scene.value.set(value);
            scene.harness.settle().unwrap();
            let expected: Vec<_> = (0..5).map(|at| (middles[at], at < value)).collect();
            assert_eq!(scene.dots(), expected, "{value}");
        }
        assert_eq!(scene.picked.get_untracked(), [0; 0], "the app set it");
    }

    #[test]
    fn a_rating_is_as_large_as_its_font_size_asks() {
        let mut scene = scene();
        // The padding of 5 is around the dots.
        assert_eq!(scene.rating.size(), Some(Size::new(110.0, 30.0)));
        scene.font_size.set(30.0);
        scene.harness.settle().unwrap();
        assert_eq!(scene.rating.size(), Some(Size::new(160.0, 40.0)));
        assert_eq!(scene.dots()[4], (140.0, false));
    }

    #[test]
    fn a_click_and_the_arrow_keys_pick_another_rating() {
        let mut scene = scene();
        for (x, value) in [(75.0, 4), (6.0, 1), (109.0, 5)] {
            scene.harness.click(x, 15.0);
            scene.harness.settle().unwrap();
            assert_eq!(scene.picked.get_untracked().last(), Some(&value));
        }
        scene.picked.set(Vec::new());

        // The click gave it the focus. The app keeps the value at 2.
        scene.press(NamedKey::ArrowRight, Code::ArrowRight);
        scene.press(NamedKey::ArrowLeft, Code::ArrowLeft);
        assert_eq!(scene.picked.get_untracked(), [3, 1]);
        scene.value.set(5);
        scene.harness.settle().unwrap();
        scene.press(NamedKey::ArrowRight, Code::ArrowRight);
        assert_eq!(scene.picked.get_untracked(), [3, 1], "no more than 5");
    }

    #[test]
    fn a_finger_picks_a_rating_and_the_secondary_button_does_not() {
        let mut scene = scene();
        scene.harness.tap(75.0, 15.0);
        scene.harness.settle().unwrap();
        assert_eq!(scene.picked.get_untracked(), [4]);
        scene.harness.secondary_click(6.0, 15.0);
        scene.harness.settle().unwrap();
        assert_eq!(scene.picked.get_untracked(), [4]);
    }

    #[test]
    fn a_screen_reader_is_told_the_rating() {
        let mut scene = scene();
        for value in [2, 3] {
            scene.value.set(value);
            scene.harness.settle().unwrap();
            let tree = scene.harness.accessibility_tree();
            let node = tree.get_by_role(Role::Slider);
            let node = node.accesskit_node();
            assert_eq!(node.numeric_value(), Some(value as f64));
            assert_eq!(node.max_numeric_value(), Some(5.0));
        }
    }
}
