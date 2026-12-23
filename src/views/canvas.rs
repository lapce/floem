use floem_reactive::SignalTracker;
use peniko::kurbo::Size;

use crate::{
    context::PaintCx,
    event::{
        LayoutChanged,
        listener::{self, EventListenerTrait},
    },
    view::{View, ViewId},
};

/// A Canvas view. See [`Canvas::new`].
#[allow(clippy::type_complexity)]
pub struct Canvas {
    id: ViewId,
    paint_fn: Box<dyn Fn(&mut PaintCx, Size)>,
    size: Size,
    tracker: Option<SignalTracker>,
}

impl Canvas {
    /// Creates a new Canvas view that can be used for custom painting
    ///
    /// A [`Canvas`] provides a low-level interface for custom drawing operations. The supplied
    /// paint function will be called whenever the view needs to be rendered, and any signals accessed
    /// within the paint function will automatically trigger repaints when they change.
    ///
    ///
    /// # Example
    /// ```rust
    /// use floem::prelude::*;
    /// use palette::css;
    /// use peniko::kurbo::Rect;
    /// Canvas::new(move |cx, size| {
    ///     cx.fill(
    ///         &Rect::ZERO
    ///             .with_size(size)
    ///             .to_rounded_rect(8.),
    ///         css::PURPLE,
    ///         0.,
    ///     );
    /// })
    /// .style(|s| s.size(100, 300));
    /// ```
    pub fn new(paint: impl Fn(&mut PaintCx, Size) + 'static) -> Self {
        let id = ViewId::new();
        id.register_listener(listener::LayoutChanged::listener_key());

        Canvas {
            id,
            paint_fn: Box::new(paint),
            size: Default::default(),
            tracker: None,
        }
    }
}

/// Use [`Canvas::new`].
#[deprecated(since = "0.3.0", note = "use `Canvas::new(..)`")]
pub fn canvas(paint: impl Fn(&mut PaintCx, Size) + 'static) -> Canvas {
    Canvas::new(paint)
}

impl Canvas {
    fn post_layout(&mut self, new_layout: &LayoutChanged) {
        self.size = new_layout.new_box.size();
    }
}

impl View for Canvas {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Canvas".into()
    }

    fn event(&mut self, cx: &mut crate::event::EventCx) -> crate::event::EventPropagation {
        // in order to use this we had to set `id.has_layout_listener`.
        if let Some(new_layout) = listener::LayoutChanged::extract(&cx.event) {
            self.post_layout(new_layout);
        }
        crate::event::EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let id = self.id;
        let paint = &self.paint_fn;

        if self.tracker.is_none() {
            self.tracker = Some(SignalTracker::new(move || {
                id.request_paint();
            }));
        }

        let tracker = self.tracker.as_ref().unwrap();
        tracker.track(|| {
            paint(cx, self.size);
        });
    }
}
