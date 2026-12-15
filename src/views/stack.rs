use taffy::style::FlexDirection;

use crate::{
    style::Style,
    view::ViewId,
    view::{IntoView, ParentView, View, ViewTuple},
};

/// A view that holds children and lays them out by its style, analogous to HTML's `<div>`.
///
/// A stack gets its children from [`ParentView`] calls: [`ParentView::children`] for a fixed
/// list or, given a closure, children that follow reactive state, and
/// [`ParentView::stateful_children`] and [`ParentView::keyed_children`] for finer control.
///
/// ## Example
/// ```rust
/// use floem::prelude::*;
///
/// Stack::vertical()
///     .children(Label::new("Header"))
///     .children((0..5).map(|i| Label::new(format!("Item {i}"))))
///     .children(Label::new("Footer"));
/// ```
pub struct Stack {
    id: ViewId,
    direction: Option<FlexDirection>,
}

pub(crate) fn create_stack(
    children: Vec<Box<dyn View>>,
    direction: Option<FlexDirection>,
) -> Stack {
    create_stack_with_id(ViewId::new(), children, direction)
}

pub(crate) fn create_stack_with_id(
    id: ViewId,
    children: Vec<Box<dyn View>>,
    direction: Option<FlexDirection>,
) -> Stack {
    id.set_children_vec(children);
    Stack { id, direction }
}

/// A basic stack that is built from a tuple of views which remains static and always contains the same elements in the same order.
///
/// The children of a stack can still get reactive updates.
/// See also [`Stack::vertical`] and [`Stack::horizontal`].
///
/// ## Example
/// ```rust
/// # use floem::ParentView;
/// use floem::views::*;
/// Stack::new().children((
///    Label::new("first element"),
///     Stack::new().children((
///        Label::new("new stack"),
///        Empty::new(),
///     )),
/// ));
/// ```
#[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
pub fn stack<VT: ViewTuple + 'static>(children: VT) -> Stack {
    create_stack(children.into_views(), None)
}

/// A stack which defaults to `FlexDirection::Row`. See also [`Stack::vertical`].
#[deprecated(since = "0.3.0", note = "use `Stack::horizontal().children(..)`")]
pub fn h_stack<VT: ViewTuple + 'static>(children: VT) -> Stack {
    create_stack(children.into_views(), Some(FlexDirection::Row))
}

/// A stack which defaults to `FlexDirection::Column`. See also [`Stack::horizontal`].
#[deprecated(since = "0.3.0", note = "use `Stack::vertical().children(..)`")]
pub fn v_stack<VT: ViewTuple + 'static>(children: VT) -> Stack {
    create_stack(children.into_views(), Some(FlexDirection::Column))
}

fn from_iter<V>(iterator: impl IntoIterator<Item = V>, direction: Option<FlexDirection>) -> Stack
where
    V: IntoView + 'static,
{
    create_stack(
        iterator
            .into_iter()
            .map(|v| -> Box<dyn View> { v.into_any() })
            .collect(),
        direction,
    )
}

/// Creates a stack from an iterator of views. See also [`Stack::vertical`] and [`Stack::horizontal`].
///
/// ## Example
/// ```rust
/// use floem::views::*;
/// use floem::ParentView;
/// Stack::new().children(vec![1, 1, 2, 2, 3, 4, 5, 6, 7, 8, 9].into_iter().map(Label::new));
/// ```
#[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
pub fn stack_from_iter<V>(iterator: impl IntoIterator<Item = V>) -> Stack
where
    V: IntoView + 'static,
{
    from_iter(iterator, None)
}

/// Creates a stack from an iterator of views. It defaults to `FlexDirection::Row`. See also [`Stack::vertical`].
#[deprecated(since = "0.3.0", note = "use `Stack::horizontal().children(..)`")]
pub fn h_stack_from_iter<V>(iterator: impl IntoIterator<Item = V>) -> Stack
where
    V: IntoView + 'static,
{
    from_iter(iterator, Some(FlexDirection::Row))
}

/// Creates a stack from an iterator of views. It defaults to `FlexDirection::Column`. See also [`Stack::horizontal`].
#[deprecated(since = "0.3.0", note = "use `Stack::vertical().children(..)`")]
pub fn v_stack_from_iter<V>(iterator: impl IntoIterator<Item = V>) -> Stack
where
    V: IntoView + 'static,
{
    from_iter(iterator, Some(FlexDirection::Column))
}

impl View for Stack {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<crate::style::Style> {
        self.direction
            .map(|direction| Style::new().flex_direction(direction))
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        match self.direction {
            Some(FlexDirection::Column) => "Vertical Stack".into(),
            Some(FlexDirection::Row) => "Horizontal Stack".into(),
            _ => "Stack".into(),
        }
    }
}

impl ParentView for Stack {}

impl Default for Stack {
    fn default() -> Self {
        Self::new()
    }
}

impl Stack {
    /// Creates a stack with no children and no direction of its own: a style sets it, and
    /// without one the children sit in a row.
    ///
    /// ## Example
    /// ```rust
    /// use floem::prelude::*;
    ///
    /// Stack::new().children((Label::new("a"), Label::new("b")));
    /// ```
    pub fn new() -> Self {
        Self::with_id(ViewId::new())
    }

    /// Creates a stack with no children on a `ViewId` made before it.
    ///
    /// ## Example
    /// ```rust
    /// use floem::{ViewId, prelude::*};
    ///
    /// let id = ViewId::new();
    /// Stack::with_id(id).children(("child 1", "child 2"));
    /// ```
    pub fn with_id(id: ViewId) -> Self {
        Stack {
            id,
            direction: None,
        }
    }

    /// Creates a stack whose children sit in a row unless a style sets another direction.
    ///
    /// ## Example
    /// ```rust
    /// use floem::prelude::*;
    ///
    /// Stack::horizontal().children(("left", "right"));
    /// ```
    pub fn horizontal() -> Self {
        Stack {
            id: ViewId::new(),
            direction: Some(FlexDirection::Row),
        }
    }

    /// Creates a stack whose children sit in a column unless a style sets another direction.
    ///
    /// ## Example
    /// ```rust
    /// use floem::prelude::*;
    ///
    /// Stack::vertical().children(("top", "bottom"));
    /// ```
    pub fn vertical() -> Self {
        Stack {
            id: ViewId::new(),
            direction: Some(FlexDirection::Column),
        }
    }

    /// Creates a stack holding `children`.
    #[deprecated(since = "0.3.0", note = "use `Stack::new().children(..)`")]
    #[allow(clippy::should_implement_trait)]
    pub fn from_iter<V: IntoView + 'static>(children: impl IntoIterator<Item = V>) -> Self {
        from_iter(children, None)
    }

    /// Creates a stack holding `children` on a `ViewId` made before it.
    #[deprecated(
        since = "0.3.0",
        note = "use `Stack::with_id(id).children(..)`, with a style for the direction"
    )]
    pub fn from_iter_with_id<V: IntoView + 'static>(
        id: ViewId,
        children: impl IntoIterator<Item = V>,
        direction: Option<FlexDirection>,
    ) -> Self {
        create_stack_with_id(
            id,
            children.into_iter().map(IntoView::into_any).collect(),
            direction,
        )
    }

    /// Creates a horizontal stack holding `children`.
    #[deprecated(since = "0.3.0", note = "use `Stack::horizontal().children(..)`")]
    pub fn horizontal_from_iter<V: IntoView + 'static>(
        children: impl IntoIterator<Item = V>,
    ) -> Self {
        from_iter(children, Some(FlexDirection::Row))
    }

    /// Creates a vertical stack holding `children`.
    #[deprecated(since = "0.3.0", note = "use `Stack::vertical().children(..)`")]
    pub fn vertical_from_iter<V: IntoView + 'static>(
        children: impl IntoIterator<Item = V>,
    ) -> Self {
        from_iter(children, Some(FlexDirection::Column))
    }
}

pub trait StackExt {
    #[deprecated(
        since = "0.3.0",
        note = "use `Stack::new().children(..)` with a `flex_direction` style"
    )]
    fn stack(self, direction: FlexDirection) -> Stack;
    #[deprecated(since = "0.3.0", note = "use `Stack::vertical().children(..)`")]
    fn v_stack(self) -> Stack
    where
        Self: Sized,
    {
        #[allow(deprecated)]
        StackExt::stack(self, FlexDirection::Column)
    }
    #[deprecated(since = "0.3.0", note = "use `Stack::horizontal().children(..)`")]
    fn h_stack(self) -> Stack
    where
        Self: Sized,
    {
        #[allow(deprecated)]
        StackExt::stack(self, FlexDirection::Row)
    }
}
impl<V: IntoView + 'static, T: IntoIterator<Item = V> + 'static> StackExt for T {
    fn stack(self, direction: FlexDirection) -> Stack {
        from_iter(self, Some(direction))
    }
}
