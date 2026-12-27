//! The view that the guide in the docs of `floem::view` builds.

use std::any::Any;

use floem::accesskit::{Node, Role};
use floem::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use floem::event::{Event, EventPropagation, Phases, RouteKind};
use floem::kurbo::{Circle, Size};
use floem::prelude::*;
use floem::style::{FontSize, Style, StyleClass, StyleClassRef};
use floem::ui_events::{
    keyboard::{Key, KeyState, NamedKey},
    pointer::{PointerButton, PointerEvent, PointerType},
};
use floem::view::MeasureCx;
use floem::{Renderer, ViewId, custom_event, prop, prop_extractor, style_class};

const DOTS: usize = 5;

prop!(pub DotColor: Color {} = palette::css::ORANGE);
prop_extractor! { RatingStyle { color: DotColor, font_size: FontSize } }
style_class!(pub RatingClass);

/// Fired when the user picks another rating.
#[derive(Clone, Debug, PartialEq)]
pub struct RatingChanged(pub usize);
custom_event!(RatingChanged for Rating);

/// Five dots in a row, as many of them filled as the rating says.
pub struct Rating {
    id: ViewId,
    value: usize,
    style: RatingStyle,
}

impl Rating {
    pub fn new(value: impl Fn() -> usize + 'static) -> Self {
        let id = ViewId::new();
        Effect::new(move |_| id.update_state(value()));
        Rating {
            id,
            value: 0,
            style: Default::default(),
        }
    }

    pub fn on_change(self, on_change: impl Fn(usize) + 'static) -> Self {
        self.on_event_stop(RatingChanged::listener(), move |_, changed| {
            on_change(changed.0)
        })
    }

    fn pick(&self, value: usize) {
        if value != self.value {
            let to_this_view = RouteKind::Directed {
                target: self.id.element_id(),
                phases: Phases::TARGET,
            };
            self.id
                .route_event(Event::new_custom(RatingChanged(value)), to_this_view);
        }
    }
}

impl View for Rating {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_class(&self) -> Option<StyleClassRef> {
        Some(RatingClass::class_ref())
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().theme_focus())
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Ok(value) = state.downcast::<usize>() {
            self.value = *value;
            self.id.request_paint();
        }
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        if self.style.read(cx) {
            let _ = self.id.mark_view_layout_dirty();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn measure(&mut self, _cx: &mut MeasureCx) -> Option<Size> {
        let dot = self.style.font_size();
        Some(Size::new(DOTS as f64 * dot, dot))
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let content = self.id.local_content_rect();
        let dot = self.style.font_size();
        for at in 0..DOTS {
            let middle = content.origin() + ((at as f64 + 0.5) * dot, dot / 2.0);
            let filled = at < self.value;
            let color = self
                .style
                .color()
                .multiply_alpha(if filled { 1.0 } else { 0.2 });
            cx.fill(&Circle::new(middle, dot * 0.4), color, 0.0);
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        match &cx.event {
            Event::Pointer(PointerEvent::Down(press))
                if press.button == Some(PointerButton::Primary)
                    || press.pointer.pointer_type == PointerType::Touch =>
            {
                let x = press.state.logical_point().x - self.id.local_content_rect().x0;
                let dot = (x / self.style.font_size()).max(0.0) as usize;
                self.pick(dot.min(DOTS - 1) + 1);
            }
            Event::Key(key) if key.event.state == KeyState::Down => match key.event.key {
                Key::Named(NamedKey::ArrowRight) => self.pick(DOTS.min(self.value + 1)),
                Key::Named(NamedKey::ArrowLeft) => self.pick(self.value.saturating_sub(1)),
                _ => return EventPropagation::Continue,
            },
            _ => return EventPropagation::Continue,
        }
        EventPropagation::Stop
    }

    fn semantics(&self, node: &mut Node) {
        node.set_role(Role::Slider);
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(DOTS as f64);
        node.set_numeric_value(self.value as f64);
    }
}
