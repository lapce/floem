#![deny(missing_docs)]
use crate::style::PropExtractorExt;
use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
use peniko::kurbo::{Point, Size};
use std::cell::RefCell;
use std::rc::Rc;
use ui_events::pointer::PointerEvent;

use crate::{
    context::{EventCx, UpdateCx},
    event::{Event, EventPropagation, Phase, listener},
    platform::Duration,
    prop, prop_extractor, style_class,
    timer::Timer,
    view::{IntoView, View, ViewId},
    views::Decorators,
    window::app_window::remove_overlay_anywhere,
};

style_class!(
    /// A class for the tooltip views.
    pub TooltipClass
);
style_class!(
    /// A class for the tooltip container view.
    pub TooltipContainerClass
);

prop!(pub Delay: Duration {} = Duration::from_millis(600));

prop_extractor! {
    TooltipStyle {
        delay: Delay,
    }
}

/// A view that displays a tooltip for its child.
pub struct Tooltip {
    id: ViewId,
    /// Holds the hover point and time token needed to
    /// evaluate if - or when and where - display tooltip.
    hover_point: Option<(Point, Timer)>,
    /// Tooltip overlay view id.
    overlay: Rc<RefCell<Option<ViewId>>>,
    /// Provided by user function that dislays tooltip content.
    tip: Rc<dyn Fn() -> Box<dyn View>>,
    /// A tooltip specific styles (currently its just a delay).
    style: TooltipStyle,
}

impl Tooltip {
    /// A view that displays a tooltip for its child.
    ///
    /// ### Examples
    /// ```rust
    /// # use floem::views::{Decorators, Label, Tooltip};
    /// # use floem::event::listener;
    /// # use floem::prelude::{RwSignal, SignalGet};
    /// // Simple usage:
    /// let simple = Tooltip::new(Label::new("A text with tooltip"), || "This is a tooltip.");
    /// // More complex usage:
    /// let mut click_counter = RwSignal::new(0);
    /// let complex = Tooltip::new(
    ///     Label::new("A text with a tooltip that changes on click")
    ///         .on_click(move |_| click_counter += 1),
    ///     move || format!("Clicked {} times on the label", click_counter.get()),
    /// );
    /// ```
    /// ### Reactivity
    /// The tip function is not reactive, but it is computing its result on every tooltip trigger.
    /// It is possible then to have different tooltip output, but the output it will **not** change
    /// once while displaying a hover.
    pub fn new<V: IntoView + 'static, T: IntoView + 'static>(
        child: V,
        tip: impl Fn() -> T + 'static,
    ) -> Self {
        let id = ViewId::new();
        let child = child.into_view();
        id.set_children([child]);
        let overlay = Rc::new(RefCell::new(None));
        Tooltip {
            id,
            tip: Rc::new(move || tip().into_any()),
            hover_point: None,
            overlay: overlay.clone(),
            style: Default::default(),
        }
        .class(TooltipContainerClass)
        .on_cleanup(move || {
            if let Some(overlay_id) = overlay.borrow_mut().take() {
                remove_overlay_anywhere(overlay_id);
            }
        })
    }
}

/// Use [`Tooltip::new`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Tooltip::new(..)`")]
pub fn tooltip<V: IntoView + 'static, T: IntoView + 'static>(
    child: V,
    tip: impl Fn() -> T + 'static,
) -> Tooltip {
    Tooltip::new(child, tip)
}

/// The size of a view with its margin.
fn outer_size(id: ViewId) -> Size {
    let margin = id.layout().map(|layout| layout.margin.sum_axes());
    let margin = margin.unwrap_or(taffy::Size::ZERO);
    id.visual_rect_no_clip().size() + Size::new(margin.width.into(), margin.height.into())
}

/// Where a tip of `size` goes in the window: right of the pointer and below it, by `clear`. It
/// goes over the pointer where there is no room below, and else as far as the window has it.
fn place(size: Size, window: Size, pointer: Point, clear: f64) -> Point {
    let last = window - size;
    let over = pointer.y - clear - size.height;
    let mut place = pointer + (clear, clear);
    if place.y > last.height && over >= 0.0 {
        place.y = over;
    }
    Point::new(
        place.x.min(last.width).max(0.0),
        place.y.min(last.height).max(0.0),
    )
}

impl View for Tooltip {
    fn id(&self) -> ViewId {
        self.id
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        // The move that begins a drag has set a timer already. A dragged view that was let go can
        // still be on its way back.
        let drag = cx.window_state.drag_tracker.active_drag.as_ref();
        let is_dragging = drag.is_some_and(|drag| drag.released_at.is_none());
        if let Ok(timer) = state.downcast::<Timer>()
            && self.hover_point.map(|(_, t)| t) == Some(*timer)
            && !is_dragging
        {
            let clear = 10. / cx.window_state.user_scale;
            let pointer = self.id.visual_origin() + self.hover_point.unwrap().0.to_vec2();
            let overlay = self.id.window().add_overlay(|| {
                let inset = RwSignal::new(pointer + (clear, clear));
                let tip = (self.tip)();
                let id = tip.id();
                tip.class(TooltipClass)
                    .style(move |s| s.inset_left(inset.get().x).inset_top(inset.get().y))
                    .on_event_cont(listener::UpdatePhaseBoxTreeCommit, move |cx, _| {
                        let place = place(
                            outer_size(id),
                            cx.window_state.layout_size(),
                            pointer,
                            clear,
                        );
                        if inset.get_untracked() != place {
                            inset.set(place);
                        }
                    })
            });
            if let Some(overlay) = overlay {
                overlay.set_style_parent(self.id);
            }
            *self.overlay.borrow_mut() = overlay;
        }
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        self.style.read(cx);
        if self.overlay.borrow().is_some() && self.id.is_hidden() {
            let id = self.overlay.take().unwrap();
            self.hover_point = None;
            remove_overlay_anywhere(id);
        }
    }

    fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.handle_event(cx)
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if cx.phase != Phase::Target {
            return EventPropagation::Continue;
        }
        self.handle_event(cx)
    }
}

impl Tooltip {
    fn handle_event(&mut self, cx: &mut EventCx) -> EventPropagation {
        match &cx.event {
            Event::Pointer(PointerEvent::Move(pu)) => {
                if self.overlay.borrow().is_some() {
                    return EventPropagation::Continue;
                }
                let id = self.id();
                let timer = Timer::after_with_itself(self.style.delay(), move |timer| {
                    id.update_state(timer);
                });
                self.hover_point = Some((pu.current.logical_point(), timer));
            }
            // It comes right after the move that brought the pointer here.
            Event::Pointer(PointerEvent::Enter(_)) => {}
            Event::Pointer(_) | Event::PointerWheel(_) | Event::Key(_) => {
                self.hover_point = None;
                if let Some(id) = self.overlay.borrow_mut().take() {
                    remove_overlay_anywhere(id);
                }
            }
            _ => {}
        }
        EventPropagation::Continue
    }
}

/// Adds a `tooltip` method to a type that implements [`IntoView`]. Use [`Tooltip::new`].
#[doc(hidden)]
pub trait TooltipExt {
    /// Adds a tooltip to the view. Use [`Tooltip::new`].
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Tooltip::new(..)`")]
    fn tooltip<V: IntoView + 'static>(self, tip: impl Fn() -> V + 'static) -> Tooltip;
}

impl<T: IntoView + 'static> TooltipExt for T {
    fn tooltip<V: IntoView + 'static>(self, tip: impl Fn() -> V + 'static) -> Tooltip {
        Tooltip::new(self, tip)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    use ui_events::keyboard::{Code, Key, Modifiers};

    use super::{Delay, Tooltip};
    use crate::HasViewId;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::view::ParentView;
    use crate::views::{Decorators, Empty, Stack};

    #[test]
    fn a_tooltip_shows_its_delay_after_the_last_move() {
        let shown = Rc::new(Cell::new(0));
        let count = shown.clone();
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(50.0, 50.0));
        let view = Tooltip::new(child, move || {
            count.set(count.get() + 1);
            Empty::new()
        })
        .style(|s| s.set(Delay, Duration::from_millis(100)));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        let mut after = |ms, x: Option<f64>| {
            harness.advance_clock(Duration::from_millis(ms));
            harness.settle().unwrap();
            if let Some(x) = x {
                harness.pointer_move(x, 10.0);
            }
            harness.settle().unwrap();
            shown.get()
        };
        assert_eq!(after(0, Some(10.0)), 0);
        assert_eq!(after(50, Some(20.0)), 0);
        assert_eq!(after(50, None), 0, "the delay of the first move");
        assert_eq!(after(49, None), 0);
        assert_eq!(after(1, None), 1);
    }

    /// A quick flick brings the pointer onto the view with one move, after which it rests.
    #[test]
    fn a_tooltip_shows_after_the_one_move_that_brought_the_pointer_or_after_the_last() {
        for moves in [&[10.0][..], &[10.0, 20.0, 30.0]] {
            let shown = Rc::new(Cell::new(0));
            let count = shown.clone();
            let root = TestRoot::new();
            let child = Empty::new().style(|s| s.size(50.0, 50.0));
            let view = Tooltip::new(child, move || {
                count.set(count.get() + 1);
                Empty::new()
            })
            .style(|s| s.set(Delay, Duration::from_millis(100)));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            harness.settle().unwrap();
            let pass = |harness: &mut HeadlessHarness, ms| {
                harness.settle().unwrap();
                harness.advance_clock(Duration::from_millis(ms));
                harness.settle().unwrap();
                shown.get()
            };
            for x in moves {
                assert_eq!(pass(&mut harness, 60), 0, "it moves on: {moves:?}");
                harness.pointer_move(*x, 10.0);
            }
            assert_eq!(pass(&mut harness, 99), 0, "{moves:?}");
            assert_eq!(pass(&mut harness, 1), 1, "{moves:?}");
        }
    }

    #[test]
    fn a_tooltip_stays_while_the_pointer_moves_on_its_view_and_goes_by_the_rest() {
        // The pointer does not move before the wheel.
        let wheel = |harness: &mut HeadlessHarness| {
            harness.send(winit::event::WindowEvent::MouseWheel {
                device_id: None,
                delta: winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
                phase: winit::event::TouchPhase::Moved,
                source: winit::event::ScrollSource::Wheel,
            });
        };
        type End = (&'static str, fn(&mut HeadlessHarness));
        let ends: [End; 5] = [
            ("the wheel", wheel),
            ("a press", |harness| {
                harness.pointer_down(30.0, 10.0);
            }),
            ("a key", |harness| {
                harness.key_down(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
            }),
            ("another view", |harness| {
                harness.pointer_move(150.0, 150.0);
            }),
            ("the pointer leaves the window", |harness| {
                harness.pointer_leave();
            }),
        ];
        for (name, end) in ends {
            let made = Rc::new(RefCell::new(Vec::new()));
            let make = made.clone();
            let root = TestRoot::new();
            // The view takes keys, and there is another one beside it.
            let child = Empty::new().style(|s| s.size(50.0, 50.0).focusable());
            let child_id = child.view_id();
            let view = Tooltip::new(child, move || {
                let tip = Empty::new();
                make.borrow_mut().push(tip.view_id());
                tip
            })
            .style(|s| s.set(Delay, Duration::from_millis(100)));
            let view = Stack::new()
                .children(view)
                .style(|s| s.size_full().items_start());
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            child_id.request_focus();
            harness.settle().unwrap();
            let pass = |harness: &mut HeadlessHarness| {
                harness.settle().unwrap();
                harness.advance_clock(Duration::from_millis(100));
                harness.settle().unwrap();
            };
            harness.pointer_move(10.0, 10.0);
            pass(&mut harness);
            for x in [20.0, 30.0] {
                harness.pointer_move(x, 10.0);
                pass(&mut harness);
            }
            let tips = made.borrow().clone();
            assert_eq!(tips.len(), 1, "it is not built anew");
            assert!(tips[0].is_valid(), "it still shows");
            end(&mut harness);
            harness.settle().unwrap();
            assert!(!tips[0].is_valid(), "{name}");
            pass(&mut harness);
            assert_eq!(made.borrow().len(), 1, "{name}");
        }
    }

    #[test]
    fn a_tooltip_waits_for_the_end_of_a_drag() {
        let shown = Rc::new(Cell::new(0));
        let count = shown.clone();
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(50.0, 50.0)).draggable();
        let view = Tooltip::new(child, move || {
            count.set(count.get() + 1);
            Empty::new()
        })
        .style(|s| s.set(Delay, Duration::from_millis(100)));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        let rest = |harness: &mut HeadlessHarness| {
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_millis(100));
            harness.settle().unwrap();
            shown.take()
        };
        harness.pointer_down(10.0, 10.0);
        harness.pointer_move(30.0, 30.0);
        harness.pointer_move(31.0, 31.0);
        assert_eq!(rest(&mut harness), 0, "it is dragged");
        harness.pointer_up(31.0, 31.0);
        harness.pointer_move(32.0, 31.0);
        assert_eq!(rest(&mut harness), 1, "it is let go");
    }

    /// Clear of the pointer, and as far from it on the screen whatever the app's scale.
    #[test]
    fn a_tooltip_stands_ten_pixels_right_of_the_pointer_and_below_it() {
        for scale in [1.0, 2.0] {
            let made = Rc::new(Cell::new(None));
            let make = made.clone();
            let root = TestRoot::new();
            let child = Empty::new().style(|s| s.size(50.0, 50.0));
            let view = Tooltip::new(child, move || {
                let tip = Empty::new().style(|s| s.size(5.0, 5.0).margin(0.0));
                make.set(Some(tip.view_id()));
                tip
            })
            .style(|s| s.margin(20.0).set(Delay, Duration::from_millis(100)));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            root.id().window().set_scale(scale);
            harness.settle().unwrap();
            harness.pointer_move(30.0, 40.0);
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_millis(100));
            harness.settle().unwrap();
            let at = made.take().expect("it shows").visual_rect().origin();
            let right = (30.0 + 10.0 / scale, 40.0 + 10.0 / scale);
            assert_eq!((at.x, at.y), right, "at {scale}");
        }
    }

    #[test]
    fn a_tooltip_stays_in_the_window_and_clear_of_the_pointer() {
        for scale in [1.0, 2.0] {
            // In a window of 200 by 200 at each scale. The tip has a margin of 5.
            for (size, pointer, expected) in [
                ((80.0, 30.0), (10.0, 20.0), (25.0, 35.0)),
                ((80.0, 30.0), (190.0, 20.0), (115.0, 35.0)),
                ((80.0, 30.0), (10.0, 190.0), (25.0, 145.0)),
                ((80.0, 30.0), (190.0, 190.0), (115.0, 145.0)),
                ((300.0, 30.0), (100.0, 20.0), (5.0, 35.0)),
                ((80.0, 300.0), (10.0, 100.0), (25.0, 5.0)),
                ((80.0, 120.0), (10.0, 100.0), (25.0, 75.0)),
            ] {
                let made = Rc::new(Cell::new(None));
                let make = made.clone();
                let root = TestRoot::new();
                let child = Empty::new().style(|s| s.size_full());
                let view = Tooltip::new(child, move || {
                    let tip = Empty::new().style(move |s| {
                        s.size(size.0, size.1).margin(5.0).padding(0.0).border(0.0)
                    });
                    make.set(Some(tip.view_id()));
                    tip
                })
                .style(|s| s.size_full().set(Delay, Duration::from_millis(100)));
                let side = 200.0 * scale;
                let mut harness = HeadlessHarness::new_with_size(root, view, side, side);
                root.id().window().set_scale(scale);
                harness.settle().unwrap();
                harness.pointer_move(pointer.0, pointer.1);
                harness.settle().unwrap();
                harness.advance_clock(Duration::from_millis(100));
                harness.settle().unwrap();
                let at = made
                    .take()
                    .expect("it shows")
                    .visual_rect_no_clip()
                    .origin();
                // Ten pixels of the screen are fewer points at a larger scale.
                let near = |at: f64, expected: f64| (at - expected).abs() <= 5.0 * (scale - 1.0);
                assert!(
                    near(at.x, expected.0) && near(at.y, expected.1),
                    "{size:?} for {pointer:?} at {scale}: {at:?}, not {expected:?}"
                );
            }
        }
    }

    #[test]
    fn a_wheel_keeps_a_tooltip_from_showing() {
        let shown = Rc::new(Cell::new(false));
        let show = shown.clone();
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(50.0, 50.0));
        let view = Tooltip::new(child, move || {
            show.set(true);
            Empty::new()
        })
        .style(|s| s.set(Delay, Duration::from_millis(100)));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        harness.pointer_move(10.0, 10.0);
        harness.send(winit::event::WindowEvent::MouseWheel {
            device_id: None,
            delta: winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
            phase: winit::event::TouchPhase::Moved,
            source: winit::event::ScrollSource::Wheel,
        });
        harness.settle().unwrap();
        harness.advance_clock(Duration::from_millis(100));
        harness.settle().unwrap();
        assert!(!shown.get());
    }
}
