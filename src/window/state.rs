use crate::platform::Duration;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use crate::{
    inspector::CaptureState,
    platform::{Instant, menu_types::MenuId},
    style::{StyleCache, StyleSelectors, recalc::StyleReason},
    view::ViewStorage,
};

use peniko::kurbo::{Affine, Insets, Point, Rect, RoundedRect, Size, Vec2};

use crate::window::sticky::{StickyInsets, sticky_offset};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};
use taffy::{AvailableSpace, NodeId};
use ui_events::keyboard::Code;
use ui_events::pointer::{PointerButton, PointerId, PointerInfo};
use understory_event_state::{click::ClickState, focus::FocusState, hover::HoverState};
use understory_focus::{FocusEntry, FocusSpace};
use winit::cursor::CursorIcon;
use winit::window::Theme;

use std::rc::Rc;

use crate::{
    BoxTree, ElementId,
    context::FrameUpdate,
    event::{DragTracker, Event, WindowEvent, clear_hit_test_cache},
    layout::responsive::{GridBreakpoints, ScreenSizeBp},
    message::UpdateMessage,
    style::{CursorStyle, Style, StyleSelector, theme::window_theme},
    view::ContainingBlock,
    view::{LayoutNodeCx, MeasureCx, MeasureFnCx, VIEW_STORAGE, ViewId},
};

/// A small map from PointerId to ViewId, optimized for the common case of 1-2 pointers.
/// Most applications only have a mouse pointer or a few touch points active at once.
/// Uses linear search which is faster than HashMap for small N due to cache locality.
pub(crate) type PointerCaptureMap = SmallVec<[(PointerId, ElementId); 2]>;

#[derive(Default)]
pub(crate) struct FocusNavCache {
    built: bool,
    meta_revision: u64,
    entries: SmallVec<[FocusEntry<ElementId>; 128]>,
}

fn build_focus_space_for_scope<'a>(
    tree: &mut BoxTree,
    scope_root: ElementId,
    out: &'a mut SmallVec<[FocusEntry<ElementId>; 128]>,
) -> FocusSpace<'a, ElementId> {
    out.clear();

    if !tree.is_alive(scope_root.0) {
        return FocusSpace {
            nodes: &[],
            autofocus: None,
        };
    }

    walk_views(tree, scope_root, |tree, element, depth| {
        let id = element.0;
        if let (Some(flags), Some(bounds), Some(meta)) =
            (tree.flags(id), tree.world_bounds(id), tree.element_meta(id))
        {
            let focus = meta.focus;
            if flags.contains(understory_box_tree::NodeFlags::VISIBLE)
                && focus.is_keyboard_navigable()
                && focus.enabled
            {
                out.push(FocusEntry {
                    id: meta.element_id,
                    rect: bounds,
                    order: focus.order,
                    group: focus.group,
                    enabled: focus.enabled,
                    scope_depth: if focus.scope_depth == 0 {
                        depth
                    } else {
                        focus.scope_depth
                    },
                });
            }
        }
        true
    });

    FocusSpace {
        nodes: out.as_slice(),
        autofocus: None,
    }
}

/// Calls `visit` with each element from `root` down and how deep it is, a view before the views in
/// it, and those in the order they stand in. An overlay with a style parent comes right behind that
/// view and what is in it. It ends when `visit` returns `false`.
fn walk_views(
    tree: &mut BoxTree,
    root: ElementId,
    mut visit: impl FnMut(&mut BoxTree, ElementId, u8) -> bool,
) {
    let owned = VIEW_STORAGE.with_borrow(|storage| storage.children_with_style_parent(root));
    let mut stack = vec![(root, 0u8)];
    let mut children = SmallVec::<[ElementId; 16]>::new();
    while let Some((element, depth)) = stack.pop() {
        if !tree.is_alive(element.0) {
            continue;
        }
        if !visit(tree, element, depth) {
            return;
        }
        let overlays = owned.iter().rev().filter(|(owner, _)| *owner == element);
        stack.extend(overlays.map(|&(_, overlay)| (overlay, depth)));
        let next_depth = depth.saturating_add(1);
        children.clear();
        VIEW_STORAGE.with_borrow(|storage| storage.ordered_children(tree, element, &mut children));
        if element == root {
            children.retain(|child| owned.iter().all(|(_, overlay)| overlay != child));
        }
        stack.extend(children.iter().rev().map(|&child| (child, next_depth)));
    }
}

/// The elements of `element`'s window that come before it in the order of the views.
pub(crate) fn elements_before(tree: &mut BoxTree, element: ElementId) -> FxHashSet<ElementId> {
    let mut before = FxHashSet::default();
    let root = element.owning_id().root().element_id();
    walk_views(tree, root, |_, visited, _| {
        visited != element && before.insert(visited)
    });
    before
}

/// A focus change waiting for the update's style pass.
#[derive(Clone, Copy)]
pub(crate) enum PendingFocus {
    Focus(ElementId),
    Clear,
}

/// What had focus when it entered a restore scope from outside.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusScopeRecord {
    pub(crate) scope: ElementId,
    pub(crate) focus: Option<ElementId>,
    pub(crate) keyboard_navigation: bool,
}

/// A capture that a view has asked for.
pub(crate) struct PendingCapture {
    pointer_id: PointerId,
    target: ElementId,
    /// Whether it was asked for with the first button down. The release of another one does not
    /// give it up then. Not so for any other button, whose release may never come: on macOS the
    /// menu that a right press opens takes it.
    with_first_button: bool,
}

/// Encapsulates and owns the global state of the application,
pub struct WindowState {
    /// Restyles, layout passes and paints since the counts were last read.
    pub(crate) work: crate::automation::WorkCounts,
    /// How long the frame lasts that the window is in.
    pub(crate) frame: Duration,
    /// Whether the event that is handled scrolls to its end at once, for a test.
    pub(crate) wheel_jumps: bool,
    pub(crate) gestures: super::gesture::Gestures,
    pub(crate) layout_tree: Rc<RefCell<taffy::TaffyTree<LayoutNodeCx>>>,
    pub(crate) box_tree: Rc<RefCell<BoxTree>>,

    /// Per-pointer capture tracking inspired by Chromium's PointerEventManager.
    /// Maps pointer IDs to the view that has captured that pointer.
    /// Events for captured pointers are routed directly to the capture target.
    /// Uses SmallVec for O(1) stack allocation in the common 1-2 pointer case.
    pub(crate) pointer_capture_target: PointerCaptureMap,
    /// Pending pointer captures to be applied on the next event cycle.
    /// This two-phase approach (pending → active) ensures proper event ordering:
    /// lostpointercapture fires before gotpointercapture.
    /// Uses SmallVec for O(1) stack allocation in the common 1-2 pointer case.
    pub(crate) pending_pointer_capture_target: SmallVec<[PendingCapture; 2]>,
    /// The last press of a button that has not been released.
    pub(crate) last_press: Option<(PointerId, PointerButton)>,

    pub(crate) root_view_id: ViewId,
    /// The view the window's view function returned, below floem's wrappers. With nothing
    /// focused, key and IME events target it.
    pub(crate) app_view_id: Option<ViewId>,
    pub(crate) root_layout_node: NodeId,
    pub(crate) root_size: Size,
    /// Views whose position is `Static` or `Fixed`. While there are none, every box's containing
    /// block is its parent view and no box is placed elsewhere.
    pub(crate) static_or_fixed: FxHashSet<ViewId>,
    /// Views whose position is `Sticky`.
    pub(crate) sticky: FxHashSet<ViewId>,
    /// Views placed against a containing block other than their parent, as of the last layout.
    placed_boxes: Vec<ViewId>,
    /// The OS-provided DPI scale for this window.
    ///
    /// This comes from the platform/windowing backend and changes when the window
    /// moves between monitors with different DPI settings. It does not change layout
    /// coordinates directly. Instead, it affects:
    /// - rendering: converts logical units to physical pixels for the renderer/surface
    /// - events: converts incoming physical event coordinates into the window's logical space
    /// - layout: indirectly, because `root_size` is stored in OS-logical units derived from it
    pub(crate) os_scale: f64,
    /// The user-controlled zoom factor for the window.
    ///
    /// This is an window-level scale, distinct from DPI. It affects:
    /// - layout: the root layout space is divided by this value so views lay out in zoomed logical units
    /// - rendering: combines with `os_scale` to produce the renderer scale
    /// - events: combines with `os_scale` so pointer/file-drag coordinates resolve into the
    ///   same logical space used by layout and the box tree
    pub(crate) user_scale: f64,
    pub(crate) scheduled_updates: Vec<FrameUpdate>,
    pub(crate) style_dirty: FxHashMap<ViewId, StyleReason>,
    pub(crate) responsive_selector_views: FxHashMap<ViewId, ()>,
    pub(crate) disabled_selector_views: FxHashMap<ViewId, ()>,
    pub(crate) selected_selector_views: FxHashMap<ViewId, ()>,
    pub(crate) request_paint: bool,
    pub(crate) drag_tracker: DragTracker,
    pub(crate) screen_size_bp: ScreenSizeBp,
    pub(crate) grid_bps: GridBreakpoints,
    pub(crate) click_state: ClickState<SmallVec<[ElementId; 64]>>,
    // TODO: Track hover state per pointer
    pub(crate) hover_state: HoverState<ElementId>,
    pub(crate) key_trigger_state: bool,
    /// The keys that click and are down, each with what had the focus as it went down.
    pub(crate) trigger_presses: SmallVec<[(Code, ElementId); 1]>,
    pub(crate) focus_state: FocusState<ElementId>,
    pub(crate) last_focused_element: Option<ElementId>,
    /// The files dragged over the window from outside the app, and where they are.
    pub(crate) files_over: Option<(Rc<[std::path::PathBuf]>, Point)>,
    pub(crate) element_id_cursors: FxHashMap<ElementId, CursorStyle>,
    // whether the window is in light or dark mode
    /// Shared with [`Window::theme`](crate::Window::theme).
    pub(crate) light_dark_theme: Rc<Cell<Theme>>,
    // if `true`, then the window will not follow the os theme changes
    pub(crate) theme_overriden: bool,
    /// This keeps track of all views that have an animation,
    /// regardless of the status of the animation
    pub(crate) cursor: Option<CursorStyle>,
    pub(crate) needs_cursor_resolution: bool,
    pub(crate) last_cursor_icon: CursorIcon,
    pub(crate) last_pointer: (Point, PointerInfo),
    /// Whether the pointer is in the window. If not, nothing is under its last place.
    pub(crate) pointer_is_inside: bool,
    pub(crate) keyboard_navigation: bool,
    /// Whether the scroll that is asked for shows what a key gave the focus.
    pub(crate) scrolls_to_focus: bool,
    /// The last focus request or clear since the last style pass, applied after that pass.
    pub(crate) pending_focus: Option<PendingFocus>,
    /// Views whose style makes them a restore scope.
    pub(crate) restore_scopes: FxHashSet<ElementId>,
    /// One record for each restore scope on the focus path, outermost first.
    pub(crate) focus_scope_records: SmallVec<[FocusScopeRecord; 2]>,
    /// Views whose style makes them a contain scope.
    pub(crate) contain_scopes: FxHashSet<ElementId>,
    pub(crate) context_menu: HashMap<MenuId, Box<dyn Fn()>>,

    /// This is set if we're currently capturing the window for the inspector.
    pub(crate) capture: Option<CaptureState>,

    /// Cache for style resolution results.
    /// Views with identical styles and interaction states can share resolved styles.
    pub(crate) style_cache: StyleCache,

    /// The default theme style containing class definitions for built-in components.
    /// This is used as the root style context for all views when no parent exists.
    /// Contains styling like `.class(SliderClass, |s| { s.class(BarClass, ...) })`.
    pub(crate) default_theme: Style,
    /// Whether [`Self::default_theme`] has the theme's look, or only its behaviour.
    apply_default_theme: bool,

    /// Cached inherited props from default_theme for root views.
    /// This avoids recomputing the inherited props from default_theme on every StyleCx::new().
    /// Updated when default_theme changes (on theme switch).
    pub(crate) default_theme_inherited: Style,

    /// Tracking for views that have a visual position listener
    pub(crate) listeners: FxHashMap<crate::event::listener::EventListenerKey, Vec<ViewId>>,
    /// Goes up once an event and all the messages it set off are through.
    pub(crate) turn: u64,
    /// Whether a view began to listen for something since the last layout: it may have no place
    /// yet.
    pub(crate) has_new_listeners: bool,
    pub(crate) needs_layout: bool,
    pub(crate) needs_box_tree_from_layout: bool,
    pub(crate) needs_box_tree_commit: bool,
    /// Views that need their box tree node updated (e.g., after transform or scroll changes).
    /// These are processed after layout and before commit.
    pub(crate) views_needing_box_tree_update: FxHashSet<ViewId>,
    pub(crate) focus_nav_cache: FocusNavCache,
    /// Timestamp captured once per frame, shared by all views during the style pass.
    /// Avoids per-view `Instant::now()` syscalls.
    pub(crate) frame_start: Instant,
}

#[cfg(test)]
thread_local! {
    /// Views whose layout node `remove_view` had to take out of its parent's child list.
    static LAYOUT_NODES_TAKEN_FROM_A_PARENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Views whose layout node `remove_view` had to take out of its parent's child list, on this
/// thread so far.
#[cfg(test)]
pub(crate) fn layout_nodes_taken_from_a_parent() -> usize {
    LAYOUT_NODES_TAKEN_FROM_A_PARENT.with(|n| n.get())
}

/// The size [`View::measure`](crate::View::measure) gives the view of a leaf that has no measure
/// function.
fn measure_view(
    node: NodeId,
    input: &taffy::LayoutInput,
    style: &taffy::Style,
    available: taffy::Size<AvailableSpace>,
) -> taffy::Size<f32> {
    let view = VIEW_STORAGE.with_borrow(|s| {
        let view = s.taffy_to_view.get(&node)?;
        s.views.get(*view).cloned()
    });
    let size = view.and_then(|view| {
        view.borrow_mut()
            .measure(&mut MeasureCx::new(input, style, available))
    });
    size.map_or(taffy::Size::ZERO, |size| taffy::Size {
        width: size.width as f32,
        height: size.height as f32,
    })
}

impl WindowState {
    pub(crate) fn new(root_view_id: ViewId, os_theme: Option<Theme>, os_scale: f64) -> Self {
        let theme = window_theme(os_theme.unwrap_or(Theme::Light), true);
        let inherited = Self::extract_inherited_props(&theme);
        let box_tree = VIEW_STORAGE.with_borrow_mut(|s| s.box_tree(root_view_id));
        let layout_tree = VIEW_STORAGE.with_borrow_mut(|s| s.taffy.clone());
        let root_layout_node = root_view_id.taffy_node();

        Self {
            root_layout_node,
            root_view_id,
            app_view_id: None,
            layout_tree,
            box_tree,
            pointer_capture_target: PointerCaptureMap::new(),
            pending_pointer_capture_target: SmallVec::new(),
            last_press: None,
            frame: Duration::ZERO,
            wheel_jumps: false,
            gestures: Default::default(),
            os_scale,
            user_scale: 1.0,
            root_size: Size::ZERO,
            static_or_fixed: FxHashSet::default(),
            sticky: FxHashSet::default(),
            placed_boxes: Vec::new(),
            screen_size_bp: ScreenSizeBp::Xs,
            work: Default::default(),
            scheduled_updates: vec![FrameUpdate::Paint(root_view_id)],
            request_paint: true,
            style_dirty: Default::default(),
            responsive_selector_views: FxHashMap::default(),
            disabled_selector_views: FxHashMap::default(),
            selected_selector_views: FxHashMap::default(),
            drag_tracker: DragTracker::new(),
            focus_state: FocusState::new(),
            last_focused_element: None,
            key_trigger_state: false,
            trigger_presses: SmallVec::new(),
            click_state: ClickState::new(),
            hover_state: HoverState::new(),
            files_over: None,
            element_id_cursors: FxHashMap::default(),
            theme_overriden: false,
            light_dark_theme: Rc::new(Cell::new(os_theme.unwrap_or(Theme::Light))),
            cursor: None,
            needs_cursor_resolution: false,
            last_cursor_icon: CursorIcon::Default,
            last_pointer: (
                Point::new(-1., -1.),
                PointerInfo {
                    pointer_id: None,
                    persistent_device_id: None,
                    pointer_type: ui_events::pointer::PointerType::Unknown,
                },
            ),
            pointer_is_inside: false,
            keyboard_navigation: false,
            scrolls_to_focus: false,
            pending_focus: None,
            restore_scopes: FxHashSet::default(),
            focus_scope_records: SmallVec::new(),
            contain_scopes: FxHashSet::default(),
            grid_bps: GridBreakpoints::default(),
            context_menu: HashMap::new(),
            capture: None,
            style_cache: StyleCache::new(),
            default_theme: theme,
            apply_default_theme: true,
            default_theme_inherited: inherited,
            needs_layout: true,
            needs_box_tree_from_layout: true,
            needs_box_tree_commit: true,
            listeners: FxHashMap::default(),
            turn: 0,
            has_new_listeners: false,
            views_needing_box_tree_update: FxHashSet::default(),
            focus_nav_cache: FocusNavCache::default(),
            frame_start: root_view_id.now(),
        }
    }

    #[inline]
    pub(crate) fn invalidate_focus_nav_cache(&mut self) {
        self.focus_nav_cache.built = false;
        self.focus_nav_cache.entries.clear();
    }

    /// Returns the effective window scale used when converting between logical
    /// layout units and physical pixels.
    ///
    /// This is the scale that rendering and input coordinate conversion should use.
    /// It combines:
    /// - `os_scale`: platform DPI scaling
    /// - `user_scale`: application zoom
    ///
    /// Layout should usually not use this directly. Layout operates in logical
    /// coordinates and already accounts for user zoom by dividing the root layout
    /// space by `user_scale`.
    #[inline]
    pub fn effective_scale(&self) -> f64 {
        self.os_scale * self.user_scale
    }

    #[inline]
    fn focus_nav_cache_is_stale(&self) -> bool {
        if !self.focus_nav_cache.built {
            return true;
        }

        self.focus_nav_cache.meta_revision != crate::focus_nav_meta_revision()
    }

    pub(crate) fn keyboard_focus_space(&mut self) -> understory_focus::FocusSpace<'_, ElementId> {
        if self.focus_nav_cache_is_stale() {
            self.focus_nav_cache.entries.clear();
            let mut box_tree = self.box_tree.borrow_mut();
            let root = self.root_view_id.element_id();
            build_focus_space_for_scope(&mut box_tree, root, &mut self.focus_nav_cache.entries);

            self.focus_nav_cache.meta_revision = crate::focus_nav_meta_revision();
            self.focus_nav_cache.built = true;
        }

        understory_focus::FocusSpace {
            nodes: &self.focus_nav_cache.entries,
            autofocus: None,
        }
    }

    /// Extract inherited props from a theme style for root view initialization.
    pub(crate) fn extract_inherited_props(theme: &Style) -> Style {
        let mut inherited_style = Style::new();
        if theme.any_inherited() {
            let inherited_props = theme.entries().filter(|(k, _)| k.inherited());
            inherited_style.apply_iter(inherited_props, None);
        }
        inherited_style
    }

    /// Leaves the window the default theme's behaviour without its look, from now on.
    pub(crate) fn drop_default_look(&mut self) {
        self.apply_default_theme = false;
        self.update_default_theme(self.light_dark_theme.get());
    }

    /// Update the default theme when the OS theme changes.
    pub(crate) fn update_default_theme(&mut self, theme: Theme) {
        let new_theme = window_theme(theme, self.apply_default_theme);
        let inherited = Self::extract_inherited_props(&new_theme);
        self.default_theme = new_theme;
        self.default_theme_inherited = inherited;
        self.style_cache.clear();
    }

    /// Marks `scope` as a restore scope or not. A scope that stops restoring drops its record.
    pub(crate) fn set_restore_scope(&mut self, scope: ElementId, restore: bool) {
        if restore {
            self.restore_scopes.insert(scope);
        } else if self.restore_scopes.remove(&scope) {
            self.focus_scope_records
                .retain(|record| record.scope != scope);
        }
    }

    /// Marks `scope` as a contain scope or not.
    pub(crate) fn set_contain_scope(&mut self, scope: ElementId, contain: bool) {
        if contain {
            self.contain_scopes.insert(scope);
        } else {
            self.contain_scopes.remove(&scope);
        }
    }

    /// Brings the records in line with a focus path that just changed from `old_path`: a scope
    /// focus left drops its record, and a restore scope focus entered records `old_focus`.
    pub(crate) fn sync_focus_scope_records(
        &mut self,
        old_path: &[ElementId],
        old_focus: Option<ElementId>,
        old_keyboard_navigation: bool,
    ) {
        if self.restore_scopes.is_empty() && self.focus_scope_records.is_empty() {
            return;
        }
        let new_path = self.focus_state.current_path();
        self.focus_scope_records
            .retain(|record| new_path.contains(&record.scope));
        for &scope in new_path {
            if self.restore_scopes.contains(&scope) && !old_path.contains(&scope) {
                self.focus_scope_records.push(FocusScopeRecord {
                    scope,
                    focus: old_focus,
                    keyboard_navigation: old_keyboard_navigation,
                });
            }
        }
    }

    /// This removes a view from the app state.
    pub(crate) fn remove_view(&mut self, id: ViewId) {
        self.invalidate_focus_nav_cache();
        let exists = VIEW_STORAGE.with_borrow(|s| s.view_ids.contains_key(id));
        if !exists {
            return;
        }
        // Invalidate hit test cache since view tree is changing
        clear_hit_test_cache();

        for child in id.children().into_iter().chain(id.waiting_children()) {
            self.remove_view(child);
        }
        let view_state = id.state();
        if view_state.borrow().edits_text && self.is_focused(id) {
            crate::Window::of_root(self.root_view_id).set_ime_allowed(false);
        }

        let cleanup_listeners = view_state.borrow().cleanup_listeners.borrow().clone();
        for action in cleanup_listeners {
            action();
        }

        let node = view_state.borrow().layout_id;
        let taffy = id.taffy();
        let mut taffy = taffy.borrow_mut();

        let children = taffy.children(node);
        if let Ok(children) = children {
            for child in children {
                let _ = taffy.remove(child);
            }
        }
        #[cfg(test)]
        if taffy.parent(node).is_some() {
            LAYOUT_NODES_TAKEN_FROM_A_PARENT.with(|n| n.set(n.get() + 1));
        }
        let _ = taffy.remove(node);

        let box_tree = id.box_tree();
        // Remove from box tree first
        let this_element_id = id.element_id();
        box_tree.borrow_mut().remove(this_element_id.0);
        self.restore_scopes.remove(&this_element_id);
        self.contain_scopes.remove(&this_element_id);
        self.needs_box_tree_commit = true;
        id.remove();
        self.static_or_fixed.remove(&id);
        self.sticky.remove(&id);
        let keys = view_state.borrow().registered_listener_keys.clone();
        for key in keys {
            if let Some(ids) = self.listeners.get_mut(&key) {
                ids.retain(|&v| v != id);
            }
        }
        self.style_dirty.remove(&id);
        self.responsive_selector_views.remove(&id);
        self.disabled_selector_views.remove(&id);
        self.selected_selector_views.remove(&id);
        self.views_needing_box_tree_update.remove(&id);

        // Clean up pointer capture state for removed view
        self.pointer_capture_target
            .retain(|(_, v)| *v != this_element_id);
        self.pending_pointer_capture_target
            .retain(|capture| capture.target != this_element_id);
    }

    pub fn is_hovered(&self, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        self.files_over.is_none() && self.hover_state.current_path().contains(&id)
    }

    pub fn is_file_hover(&self, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        self.files_over.is_some() && self.hover_state.current_path().contains(&id)
    }

    pub fn is_focused(&self, id: impl Into<ElementId>) -> bool {
        self.focus_state.current_path().last() == Some(&id.into())
    }

    pub fn is_focus_within(&self, id: impl Into<ElementId>) -> bool {
        self.focus_state.current_path().contains(&id.into())
    }

    /// The view that owns the focused element in this window, or `None` when nothing is focused.
    ///
    /// With focus on a view's own element, [`is_focused`](Self::is_focused) holds for exactly this
    /// view. With focus on a child element the view owns, this is the owner, for which
    /// [`is_focus_within`](Self::is_focus_within) holds and `is_focused` does not.
    pub fn focused_view(&self) -> Option<ViewId> {
        self.focus_state
            .current_path()
            .last()
            .map(|element| element.owning_id())
    }

    /// Where key and IME events go: the focused element, or with nothing focused the app's view.
    pub(crate) fn key_target(&self) -> Option<ElementId> {
        self.focus_state
            .current_path()
            .last()
            .copied()
            .or_else(|| self.app_view_id.map(|id| id.element_id()))
    }

    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `WindowState::is_active`")]
    pub fn is_clicking(&self, id: impl Into<ElementId>) -> bool {
        self.is_active(id)
    }

    pub(crate) fn trigger_goes_down(&mut self, code: Code) {
        self.trigger_goes_up(code);
        let focus = self.focus_state.current_path().last();
        self.trigger_presses
            .extend(focus.map(|focus| (code, *focus)));
    }

    pub(crate) fn trigger_goes_up(&mut self, code: Code) {
        self.trigger_presses.retain(|(down, _)| *down != code);
    }

    pub(crate) fn trigger_is_used(&mut self, code: Code, by: ElementId) {
        self.trigger_presses.retain(|press| *press != (code, by));
    }

    /// Whether the press of `code` was one on `id`, and its click is still to come.
    pub(crate) fn is_trigger(&self, code: Code, id: ElementId) -> bool {
        self.trigger_presses.contains(&(code, id))
    }

    /// Whether `event` is of a key that clicks and went down while `id` had the focus. The focus may
    /// have come to `id` since, and then the release is no click on it.
    pub(crate) fn clicks_by_key(&self, id: impl Into<ElementId>, event: &Event) -> bool {
        let id = id.into();
        event.is_keyboard_trigger()
            && matches!(event, Event::Key(key) if self.is_trigger(key.code, id))
    }

    pub fn is_active(&self, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        self.pointer_capture_target.iter().any(|t| t.1 == id)
            || self.click_state.presses().any(|p| p.target.contains(&id))
            || (self.key_trigger_state && self.focus_state.current_path().contains(&id))
    }

    /// Check if a view has pointer capture for any pointer.
    pub fn has_capture(&self, id: impl Into<ElementId>) -> bool {
        self.has_any_capture(id)
    }

    pub(crate) fn build_style_traversal(
        &mut self,
        root: ViewId,
    ) -> SmallVec<[(ViewId, StyleReason); 16]> {
        let mut traversal: SmallVec<[(ViewId, StyleReason); 16]> =
            SmallVec::with_capacity(self.style_dirty.len());

        if self.capture.is_some() {
            // Capture mode always does a full traversal and should consume all dirty entries.
            self.style_dirty.clear();

            // Full traversal when capture active
            let mut stack: SmallVec<[ViewId; 8]> = smallvec![root];
            // stack.push(root);
            while let Some(view_id) = stack.pop() {
                traversal.push((view_id, StyleReason::full_recalc()));

                let children = VIEW_STORAGE
                    .with_borrow(|s| s.children.get(view_id).cloned().unwrap_or_default());

                for child in children.iter().rev() {
                    stack.push(*child);
                }
            }
        } else {
            // Number of dirty views we still need to collect
            let mut remaining = self.style_dirty.len();

            if remaining == 0 {
                return SmallVec::new();
            }

            // DFS collecting dirty views in tree order
            let mut stack: SmallVec<[ViewId; 8]> = smallvec![root];

            while let Some(view_id) = stack.pop() {
                if let Some(reason) = self.style_dirty.remove(&view_id) {
                    traversal.push((view_id, reason));
                    remaining -= 1;

                    // Early exit once all dirty views found
                    if remaining == 0 {
                        break;
                    }
                }

                let children = VIEW_STORAGE
                    .with_borrow(|s| s.children.get(view_id).cloned().unwrap_or_default());

                for child in children.iter().rev() {
                    stack.push(*child);
                }
            }

            if remaining > 0 {
                // Some dirty views were not reachable from this window root.
                // Keeping them would cause style/update loops to spin forever
                // because traversal can no longer make progress on them.
                self.style_dirty.clear();
            }
        }

        // Fix ordering for custom style parents
        let mut i = traversal.len();
        while i > 0 {
            i -= 1;

            let view_id = traversal[i].0;

            if let Some(style_parent) = view_id.state().borrow().style_cx_parent
                && let Some(parent_pos) =
                    traversal[..i].iter().position(|(v, _)| *v == style_parent)
            {
                let view = traversal.remove(i);
                traversal.insert(parent_pos + 1, view);
            }
        }

        traversal
    }

    pub fn is_dark_mode(&self) -> bool {
        self.light_dark_theme.get() == Theme::Dark
    }

    pub fn is_dragging(&self) -> bool {
        self.drag_tracker.is_dragging()
    }

    // =========================================================================
    // Pointer Capture API (inspired by Chromium's PointerEventManager)
    // =========================================================================

    /// Set pointer capture for a view.
    ///
    /// Following the W3C Pointer Events spec and Chromium's implementation:
    /// - Capture is queued in `pending_pointer_capture_target`
    /// - Applied on the next pointer event via `process_pending_pointer_capture`
    /// - Returns true if the capture was queued successfully
    ///
    /// Note: Unlike the web API, this doesn't validate that the pointer is active
    /// (has button pressed). The caller should ensure this constraint if needed.
    #[inline]
    pub(crate) fn set_pointer_capture(
        &mut self,
        pointer_id: PointerId,
        target: impl Into<ElementId>,
    ) -> bool {
        let target = target.into();
        let had_with_first_button = self
            .pending_pointer_capture_target
            .iter()
            .any(|c| c.pointer_id == pointer_id && c.target == target && c.with_first_button);
        self.remove_pending_capture(pointer_id);
        self.pending_pointer_capture_target.push(PendingCapture {
            pointer_id,
            target,
            with_first_button: had_with_first_button
                || self.last_press == Some((pointer_id, PointerButton::Primary)),
        });
        true
    }

    /// Release pointer capture for a specific view.
    ///
    /// Returns true if the view had capture and it was released.
    #[inline]
    pub(crate) fn release_pointer_capture(
        &mut self,
        pointer_id: PointerId,
        target: impl Into<ElementId>,
    ) -> bool {
        if self.has_pointer_capture(pointer_id, target) {
            self.remove_pending_capture(pointer_id);
            true
        } else {
            false
        }
    }

    /// Release pointer capture unconditionally.
    #[inline]
    pub(crate) fn release_pointer_capture_unconditional(&mut self, pointer_id: PointerId) {
        self.remove_pending_capture(pointer_id);
    }

    /// Forgets each press, and gives the pointers whose captures are to end.
    pub(crate) fn end_presses(&mut self) -> Vec<PointerId> {
        self.pending_pointer_capture_target.clear();
        self.last_press = None;
        self.click_state.clear();
        self.drag_tracker.drop_pending();
        let captures = self.pointer_capture_target.iter();
        captures.map(|(pointer_id, _)| *pointer_id).collect()
    }

    /// Whether a view has the capture for the first button and this is another.
    pub(crate) fn is_captured_by_another(
        &self,
        pointer_id: PointerId,
        button: Option<PointerButton>,
    ) -> bool {
        self.pending_pointer_capture_target.iter().any(|capture| {
            capture.pointer_id == pointer_id
                && capture.with_first_button
                && button != Some(PointerButton::Primary)
        })
    }

    /// Remove a pointer from the pending capture map.
    #[inline]
    fn remove_pending_capture(&mut self, pointer_id: PointerId) {
        if let Some(pos) = self
            .pending_pointer_capture_target
            .iter()
            .position(|capture| capture.pointer_id == pointer_id)
        {
            self.pending_pointer_capture_target.swap_remove(pos);
        }
    }

    /// Remove a pointer from the active capture map.
    #[inline]
    pub(crate) fn remove_active_capture(&mut self, pointer_id: PointerId) {
        if let Some(pos) = self
            .pointer_capture_target
            .iter()
            .position(|(id, _)| *id == pointer_id)
        {
            self.pointer_capture_target.swap_remove(pos);
        }
    }

    /// Set the active capture target for a pointer.
    #[inline]
    pub(crate) fn set_active_capture(
        &mut self,
        pointer_id: PointerId,
        target: impl Into<ElementId>,
    ) {
        if let Some(entry) = self
            .pointer_capture_target
            .iter_mut()
            .find(|(id, _)| *id == pointer_id)
        {
            entry.1 = target.into();
        } else {
            self.pointer_capture_target
                .push((pointer_id, target.into()));
        }
    }

    /// Check if a view has pointer capture (pending or active).
    ///
    /// Following Chromium's behavior, this checks the pending map since
    /// that represents the "intent" of the capture state.
    #[inline]
    pub(crate) fn has_pointer_capture(
        &self,
        pointer_id: PointerId,
        target: impl Into<ElementId>,
    ) -> bool {
        let target = target.into();
        self.pending_pointer_capture_target
            .iter()
            .any(|capture| capture.pointer_id == pointer_id && capture.target == target)
    }

    /// Get the pending capture target for a pointer.
    #[inline]
    pub(crate) fn get_pending_capture_target(&self, pointer_id: PointerId) -> Option<ElementId> {
        self.pending_pointer_capture_target
            .iter()
            .find(|capture| capture.pointer_id == pointer_id)
            .map(|capture| capture.target)
    }

    /// Get the effective target for a pointer event, considering capture.
    ///
    /// If the pointer has an active capture, returns the capture target.
    /// Otherwise returns None, indicating normal hit-testing should be used.
    #[inline]
    pub(crate) fn get_pointer_capture_target(&self, pointer_id: PointerId) -> Option<ElementId> {
        self.pointer_capture_target
            .iter()
            .find(|(id, _)| *id == pointer_id)
            .map(|(_, v)| *v)
    }

    /// Check if any pointer has active capture to the given view.
    #[inline]
    pub(crate) fn has_any_capture(&self, target: impl Into<ElementId>) -> bool {
        let target = target.into();
        self.pointer_capture_target
            .iter()
            .any(|(_, v)| *v == target)
    }

    /// Check if the pending capture map contains an entry for the given pointer.
    #[inline]
    #[expect(dead_code)]
    pub(crate) fn has_pending_capture(&self, pointer_id: PointerId) -> bool {
        self.pending_pointer_capture_target
            .iter()
            .any(|capture| capture.pointer_id == pointer_id)
    }

    pub(crate) fn set_root_size(&mut self, size: Size) {
        self.root_size = size;
    }

    /// The window's size in layout units: its size divided by the window scale.
    pub(crate) fn layout_size(&self) -> Size {
        self.root_size / self.user_scale
    }

    pub(crate) fn compute_layout(&mut self) {
        self.work.layouts += 1;
        let mut measure_context = MeasureFnCx::default();
        let _ = self.root_view_id.taffy().borrow_mut().set_style(
            self.root_layout_node,
            crate::style::Style::new().size_full().to_taffy_style(),
        );

        let _ = self
            .root_view_id
            .taffy()
            .borrow_mut()
            .compute_layout_with_measure(
                self.root_layout_node,
                taffy::prelude::Size {
                    width: AvailableSpace::Definite(self.layout_size().width as f32),
                    height: AvailableSpace::Definite(self.layout_size().height as f32),
                },
                |inputs, node_id, mut node_context, style| {
                    measure_context.leaf_input = Some(inputs);
                    measure_context.stays_in_box = false;
                    let mut output = taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known_dimensions, available_space| match node_context.as_deref_mut() {
                            Some(LayoutNodeCx::Custom { measure, .. }) => measure(
                                known_dimensions,
                                available_space,
                                node_id,
                                style,
                                &mut measure_context,
                            ),
                            None => measure_view(node_id, &inputs, style, available_space),
                        },
                    );
                    if measure_context.stays_in_box {
                        output.scrollable_overflow_rect = taffy::ScrollableOverflow::ZERO;
                    }
                    if inputs.run_mode == taffy::RunMode::PerformLayout
                        && let Some(LayoutNodeCx::Custom {
                            baseline: Some(baseline),
                            ..
                        }) = node_context.as_deref()
                    {
                        use taffy::ResolveOrZero;
                        let parent_width = inputs.parent_size.width;
                        let inset = style.padding.resolve_or_zero(parent_width, |_, _| 0.0)
                            + style.border.resolve_or_zero(parent_width, |_, _| 0.0);
                        let content = taffy::Size {
                            width: (output.size.width - inset.horizontal_axis_sum()).max(0.0),
                            height: (output.size.height - inset.vertical_axis_sum()).max(0.0),
                        };
                        output.baselines.first = Some(inset.top + baseline(style, content));
                    }
                    output
                },
            );

        self.needs_layout = false;

        // Finalize nodes that requested it
        let taffy = self.root_view_id.taffy();
        let taffy = taffy.borrow();
        for node_id in measure_context.needs_finalization {
            if let Ok(layout) = taffy.layout(node_id)
                && let Some(LayoutNodeCx::Custom {
                    finalize: Some(f), ..
                }) = taffy.get_node_context(node_id)
            {
                f(node_id, layout);
            }
        }
        drop(taffy);

        self.place_boxes_in_containing_blocks();
        self.needs_box_tree_commit = true;
    }

    /// Sets each sticky view's offset for its scroll container's current scroll, and returns the
    /// views whose offset changed.
    fn update_sticky_offsets(&mut self) -> SmallVec<[ViewId; 8]> {
        let mut moved = SmallVec::new();
        if self.sticky.is_empty() {
            return moved;
        }
        let taffy = self.layout_tree.borrow();
        VIEW_STORAGE.with_borrow(|s| {
            // An inner sticky box reads its sticky ancestors' offsets, so ancestors go first.
            let depth = |mut v: ViewId| {
                let mut depth = 0usize;
                while let Some(parent) = s.parent.get(v).copied().flatten() {
                    depth += 1;
                    v = parent;
                }
                depth
            };
            let mut ordered: SmallVec<[(usize, ViewId); 16]> =
                self.sticky.iter().map(|&v| (depth(v), v)).collect();
            ordered.sort_unstable_by_key(|&(depth, _)| depth);
            for (_, view) in ordered {
                let offset = sticky_offset_of(s, &taffy, view).unwrap_or_default();
                let Some(state) = s.states.get(view) else {
                    continue;
                };
                let mut state = state.borrow_mut();
                if state.sticky_offset != offset {
                    state.sticky_offset = offset;
                    moved.push(view);
                }
            }
        });
        moved
    }

    /// Records, for each view taffy placed against a containing block other than its parent,
    /// where that block is, and moves the view's box under the block's box.
    ///
    /// Reads taffy's lists of the boxes each node placed, which are only right straight after
    /// a layout: a removed node stays in its containing block's list until the next one.
    fn place_boxes_in_containing_blocks(&mut self) {
        if self.static_or_fixed.is_empty() && self.placed_boxes.is_empty() {
            return;
        }
        let taffy = self.root_view_id.taffy();
        let taffy = taffy.borrow();
        let placed = VIEW_STORAGE.with_borrow(|s| {
            find_boxes_placed_away_from_their_parent(s, &taffy, self.root_layout_node)
        });
        drop(taffy);

        let mut box_tree = self.box_tree.borrow_mut();
        VIEW_STORAGE.with_borrow(|s| {
            let element = |view: ViewId| s.states.get(view).map(|state| state.borrow().element_id);
            let mut touched: SmallVec<[ViewId; 8]> = SmallVec::new();
            for &view in &self.placed_boxes {
                let Some(state) = s.states.get(view) else {
                    continue;
                };
                let block = state.borrow().containing_block.as_deref().map(|b| b.view);
                if let Some(block) = block {
                    if let Some(block_state) = s.states.get(block) {
                        block_state.borrow_mut().placed_here.clear();
                    }
                    touched.push(block);
                }
                if placed.iter().any(|&(placed_view, _)| placed_view == view) {
                    continue;
                }
                state.borrow_mut().containing_block = None;
                let parent = s.parent.get(view).copied().flatten();
                if let Some(parent) = parent
                    && let (Some(own), Some(parent_element)) = (element(view), element(parent))
                    && box_tree.parent_of(own.0) != Some(parent_element.0)
                {
                    box_tree.reparent(own.0, Some(parent_element.0));
                    touched.push(parent);
                }
            }
            self.placed_boxes.clear();
            for (view, block) in placed {
                let (Some(own), Some(block_element)) = (element(view), element(block.view)) else {
                    continue;
                };
                if let Some(block_state) = s.states.get(block.view) {
                    block_state.borrow_mut().placed_here.push(view);
                }
                if let Some(state) = s.states.get(view) {
                    state.borrow_mut().containing_block = Some(Box::new(block));
                }
                if box_tree.parent_of(own.0) != Some(block_element.0) {
                    box_tree.reparent(own.0, Some(block_element.0));
                }
                touched.push(block.view);
                self.placed_boxes.push(view);
            }
            touched.sort_unstable();
            touched.dedup();
            for view in touched {
                order_box_children(s, &mut box_tree, view);
            }
        });
    }

    // =========================================================================
    // Box Tree Update System
    // =========================================================================
    //
    // The box tree update system is intentionally split into two phases:
    // 1) local-space sync (cheap to batch)
    // 2) commit-time world-space resolution (global/cross-parent corrections)
    //
    // 1. update_box_tree_from_layout() - Full tree walk after layout
    //    - Called automatically after layout completes
    //    - Writes local bounds/clip/local transforms for every view
    //    - Uses logical layout parent semantics (taffy/view tree)
    //
    // 2. update_box_tree_for_view(view_id) - Single view update (non-recursive)
    //    - Used when a specific view changes (transform, scroll offset, etc.)
    //    - More efficient than full tree walk
    //    - Also writes only local-space properties
    //
    // 3. commit_box_tree() - Commit and handle damage
    //    - Must run after any local update operation
    //    - Applies commit-time corrections that require global context:
    //      - overlay logical-parent world offset remap
    //    - Computes world transforms and damage regions
    //    - Updates hover state if pointer is in damaged area
    //
    // Keeping commit separate lets us coalesce many local updates into one global
    // world-space resolve. The `needs_box_tree_commit` flag tracks whether commit
    // is still required.

    /// Update the box tree from the layout tree by walking the entire tree.
    ///
    /// This pass performs a full local-space sync from layout/view state into the box tree.
    /// It recursively updates every view's:
    /// - local bounds (from layout size)
    /// - local clip (from style transform props)
    /// - local transform (layout position + parent scroll + view/style transforms)
    ///
    /// Important: this does **not** finalize world-space behavior for features that
    /// intentionally diverge from logical parentage (e.g. overlays reparented to root).
    /// Those are resolved in `commit_box_tree()` via `apply_overlay_parent_transforms()`.
    ///
    /// Call this after layout completes; then run `commit_box_tree()` to finalize world
    /// transforms, damage, and hit-testing consistency.
    pub(crate) fn update_box_tree_from_layout(&mut self) {
        self.invalidate_focus_nav_cache();
        self.update_sticky_offsets();
        let box_tree = self.box_tree.clone();
        let layout_tree = self.layout_tree.clone();
        VIEW_STORAGE.with_borrow(|s| {
            compute_absolute_transforms_and_boxes(
                s,
                layout_tree,
                box_tree,
                self.root_layout_node,
                Vec2::ZERO, // parent_scroll - root has no parent scroll
            );
        });
        // Clear pending individual updates since the full tree walk handled everything
        self.views_needing_box_tree_update.clear();
        self.needs_box_tree_from_layout = false;
        self.needs_box_tree_commit = true;
    }

    /// Update the box tree for a specific view only (non-recursive).
    /// This is efficient for updating a single view's transform, scroll offset, or clip
    /// without walking the layout tree. Children's transforms are not recalculated here;
    /// they'll be handled by the box tree's hierarchical transform system during commit.
    pub(crate) fn update_box_tree_for_view(&mut self, view_id: ViewId) {
        self.invalidate_focus_nav_cache();
        VIEW_STORAGE.with_borrow(|s| {
            let state = s.states.get(view_id);

            if let Some(state) = state {
                let layout_node = state.borrow().layout_id;
                let layout = self.layout_tree.borrow().layout(layout_node).ok().copied();

                if let Some(layout) = layout {
                    // Get parent's scroll offset and scroll_ctx
                    let parent_scroll =
                        if let Some(parent_id) = s.parent.get(view_id).and_then(|p| *p) {
                            s.states
                                .get(parent_id)
                                .map(|p| {
                                    let p = p.borrow();
                                    p.child_translation
                                })
                                .unwrap_or(Vec2::ZERO)
                        } else {
                            Vec2::ZERO
                        };

                    let props = compute_view_box_properties(s, view_id, layout, parent_scroll);

                    // Update box tree
                    let mut box_tree = self.box_tree.borrow_mut();
                    box_tree.set_local_bounds(props.element_id.0, props.local_rect);
                    box_tree.set_local_clip(props.element_id.0, props.clip);
                    box_tree.set_local_transform(props.element_id.0, props.local_transform);
                }
            }
        });
        self.needs_box_tree_commit = true;
    }

    /// Process all pending individual box tree updates.
    /// This should be called after layout and before commit.
    pub(crate) fn process_pending_box_tree_updates(&mut self) {
        let moved = self.update_sticky_offsets();
        self.views_needing_box_tree_update.extend(moved);
        let views = std::mem::take(&mut self.views_needing_box_tree_update);
        for view_id in views {
            self.update_box_tree_for_view(view_id);
        }
    }

    /// Ends a drag that has been let go, with the dragged view back at its place in the layout.
    pub(crate) fn end_drag_in_place(&mut self) {
        let Some(dragging) = self.drag_tracker.active_drag.take() else {
            return;
        };
        if let Some(preview) = dragging.dragging_preview {
            self.box_tree
                .borrow_mut()
                .set_world_position(preview.element_id.0, None);
        }
        self.views_needing_box_tree_update
            .insert(dragging.element_id.owning_id());
    }

    /// Finalize box-tree state for this frame and produce damage.
    ///
    /// `commit_box_tree` is the world-space resolution boundary of the update pipeline.
    /// After local-space updates (`update_box_tree_from_layout` and/or
    /// `update_box_tree_for_view`), this method applies global adjustments and then
    /// commits the underlying box tree so transforms, clipping, and spatial indexing are
    /// consistent for paint + hit testing.
    ///
    /// Order of operations:
    /// 1. Apply drag-preview world position override (if an active drag preview exists)
    /// 2. Apply overlay parent-space remap (`apply_overlay_parent_transforms`)
    /// 3. Commit the box tree, producing dirty/damage regions
    /// 4. If pointer lies in damaged region, clear hit-test cache and refresh under-cursor routing
    ///
    /// Why this happens at commit time:
    /// - Overlay positioning depends on global/world context, not only local layout.
    /// - Separating local updates from commit allows batching many updates into one world
    ///   resolve + one damage computation.
    ///
    /// Call this after any box-tree local update before relying on paint order, hit-test
    /// correctness, or damage-driven cursor/hover updates.
    pub(crate) fn commit_box_tree(&mut self) {
        self.invalidate_focus_nav_cache();
        // Only for a drag: the time read here is the earliest that the next frame can have.
        let is_dragging = self.drag_tracker.is_dragging();
        let now = is_dragging.then(|| self.root_view_id.now());
        if let Some(now) = now
            && let Some(dragging) = &mut self.drag_tracker.active_drag
            && let Some(dragging_preview) = dragging.dragging_preview.clone()
        {
            let local_bounds = self
                .box_tree
                .borrow()
                .local_bounds(dragging_preview.element_id.0)
                .unwrap_or_default();

            // Get current world transform and update natural position (detects layout changes)
            let current_transform = self
                .box_tree
                .borrow_mut()
                .world_transform(dragging_preview.element_id.0)
                .unwrap_or(Affine::IDENTITY);

            let natural_position = dragging.update_and_get_natural_position(current_transform);

            // Calculate the drag point offset (where user grabbed within the element)
            let drag_point_offset = Point::new(
                local_bounds.width() * (dragging_preview.drag_point_pct.0.0 / 100.0),
                local_bounds.height() * (dragging_preview.drag_point_pct.1.0 / 100.0),
            );

            // Calculate and apply position
            let new_point = dragging.calculate_position(natural_position, drag_point_offset, now);
            dragging.record_applied_position(new_point);

            self.box_tree
                .borrow_mut()
                .set_world_position(dragging_preview.element_id.0, Some(new_point));

            // Schedule next animation frame if needed
            if dragging.should_schedule_animation_frame(now) {
                let timer = crate::Timer::next_frame(move || {
                    crate::message::add_update_message(UpdateMessage::RequestBoxTreeCommit);
                });
                dragging.animation_timer = Some(timer);
            }
        }

        // Clean up completed animations
        if let Some(now) = now
            && let Some(dragging) = &self.drag_tracker.active_drag
            && dragging.released_at.is_some()
            && dragging.is_animation_complete(now)
        {
            self.end_drag_in_place();
        }

        let mut dirty_rects = Vec::new();

        // Upstream drops zero-area damage rects, so a commit with changes can report none.
        let mut changed = false;
        let mut commit = |tree: &mut BoxTree| {
            changed |= tree.needs_commit();
            dirty_rects.extend(tree.commit().dirty_rects);
        };
        commit(&mut self.box_tree.borrow_mut());

        self.apply_overlay_parent_transforms();

        commit(&mut self.box_tree.borrow_mut());
        if changed {
            clear_hit_test_cache();
        }

        for damage_rect in &dirty_rects {
            if self.hovers_at().is_some_and(|at| damage_rect.contains(at)) {
                let root_element_id = self.root_view_id.element_id();
                crate::event::GlobalEventCx::new(
                    self,
                    root_element_id,
                    Event::Window(WindowEvent::ChangeUnderCursor),
                )
                .route_window_event();
            }
        }
        if changed {
            self.invalidate_focus_nav_cache();
            self.request_paint = true;
        }
        self.needs_box_tree_commit = false;
    }

    /// Where files are dragged over the window, or else the pointer is in it.
    pub(crate) fn hovers_at(&self) -> Option<Point> {
        let files = self.files_over.as_ref().map(|(_, at)| *at);
        files.or(self.pointer_is_inside.then_some(self.last_pointer.0))
    }

    /// Reconcile overlay local transforms after box-tree reparenting.
    ///
    /// Overlays are kept in the logical view/layout tree under their declarative parent,
    /// but in the box tree they are reparented under the window root so they can stack
    /// above regular content. That creates a parent-space mismatch:
    /// - layout computes overlay `local_transform` relative to the logical parent
    /// - box tree interprets `local_transform` relative to the root
    ///
    /// This method remaps each overlay transform into root-child space at commit time:
    /// 1. Build the overlay's base local transform from layout + style/scroll (logical-parent space)
    /// 2. Compute the logical parent's world transform from the box tree
    /// 3. Set overlay local transform to `parent_world * base_local_transform`
    ///
    /// Running this in `commit_box_tree` keeps behavior correct for both full-tree updates
    /// (`update_box_tree_from_layout`) and targeted updates (`update_box_tree_for_view`).
    fn apply_overlay_parent_transforms(&self) {
        let overlay_data: SmallVec<[(ElementId, ElementId, Affine); 16]> = VIEW_STORAGE
            .with_borrow(|s| {
                s.overlays
                    .iter()
                    .filter_map(|(overlay_id, &overlay_root)| {
                        if overlay_root != self.root_view_id {
                            return None;
                        }
                        Some(overlay_id)
                    })
                    .filter_map(|overlay_id| {
                        let overlay_state = s.states.get(overlay_id)?;
                        let overlay_state_borrow = overlay_state.borrow();
                        let overlay_element_id = overlay_state_borrow.element_id;
                        let overlay_layout_id = overlay_state_borrow.layout_id;
                        let overlay_transform = overlay_state_borrow.transform;
                        let font_size_cx = overlay_state_borrow.layout_props.font_size_cx();
                        let style_transform_props =
                            overlay_state_borrow.view_transform_props.clone();
                        drop(overlay_state_borrow);

                        let logical_parent_id = s.parent.get(overlay_id).and_then(|p| *p)?;
                        let parent_state = s.states.get(logical_parent_id)?;
                        let parent_state_borrow = parent_state.borrow();
                        let logical_parent_element_id = parent_state_borrow.element_id;
                        let parent_scroll = parent_state_borrow.child_translation;
                        drop(parent_state_borrow);

                        let layout = self
                            .layout_tree
                            .borrow()
                            .layout(overlay_layout_id)
                            .ok()
                            .copied()?;
                        let size = Size::new(layout.size.width as f64, layout.size.height as f64);
                        let local_pos =
                            Point::new(layout.location.x as f64, layout.location.y as f64);

                        let style_transform = style_transform_props.affine(size, &font_size_cx);
                        let view_local_transform = style_transform * overlay_transform;
                        let base_local_transform = Affine::translate(-parent_scroll)
                            * Affine::translate(local_pos.to_vec2())
                            * view_local_transform;

                        Some((
                            overlay_element_id,
                            logical_parent_element_id,
                            base_local_transform,
                        ))
                    })
                    .collect()
            });

        let mut tree = self.box_tree.borrow_mut();
        // Resolve every overlay before writing any: a read after a write commits again, and an
        // overlay whose logical parent is another overlay would see that overlay's new transform.
        let resolved: SmallVec<[_; 8]> = overlay_data
            .into_iter()
            .map(
                |(overlay_element_id, logical_parent_element_id, base_local_transform)| {
                    let parent_world = tree
                        .world_transform(logical_parent_element_id.0)
                        .unwrap_or(Affine::IDENTITY);
                    (overlay_element_id, parent_world * base_local_transform)
                },
            )
            .collect();
        for (overlay_element_id, transform) in resolved {
            tree.set_local_transform(overlay_element_id.0, transform);
        }
    }

    /// Requests that the style pass will run for `id` on the next frame, and ensures new frame is
    /// scheduled to happen.
    pub fn schedule_style(&mut self, id: ViewId, reason: StyleReason) {
        self.schedule_style_with_target(id.element_id(), reason);
    }

    /// Requests that the style pass will run for a specific element target on the next frame.
    ///
    /// Use this when a style update should be scoped to a sub-element owned by a view,
    /// rather than always targeting the owning view element.
    pub fn schedule_style_with_target(&mut self, element_id: ElementId, reason: StyleReason) {
        self.scheduled_updates
            .push(FrameUpdate::Style(element_id, reason));
    }

    /// Requests that the layout pass will run for `id` on the next frame, and ensures new frame is
    /// scheduled to happen.
    pub fn schedule_layout(&mut self) {
        self.scheduled_updates.push(FrameUpdate::Layout);
    }

    /// Requests that the paint pass will run for `id` on the next frame, and ensures new frame is
    /// scheduled to happen.
    pub fn schedule_paint(&mut self, id: ViewId) {
        self.scheduled_updates.push(FrameUpdate::Paint(id));
    }

    // `Id` is unused currently, but could be used to calculate damage regions.
    pub fn request_paint(&mut self, _id: impl Into<ElementId>) {
        self.request_paint = true;
    }

    pub(crate) fn update_screen_size_bp(&mut self) {
        let bp = self.grid_bps.get_width_bp(self.layout_size().width);
        if bp != self.screen_size_bp {
            self.screen_size_bp = bp;
            self.style_cache.clear();
            self.root_view_id.request_style(StyleReason::with_selectors(
                StyleSelectors::empty().responsive(),
            ));
        }
    }

    pub(crate) fn has_style_for_sel(&self, id: ViewId, selector_kind: StyleSelector) -> bool {
        let view_state = id.state();
        let view_state = view_state.borrow();

        view_state
            .has_style_selectors
            .is_some_and(|s| s.has(selector_kind))
    }

    pub(crate) fn update_selector_interest(
        &mut self,
        id: ViewId,
        selectors: Option<StyleSelectors>,
    ) {
        let has_responsive = selectors.is_some_and(StyleSelectors::has_responsive);
        let has_disabled = selectors.is_some_and(|s| s.has(StyleSelector::Disabled));
        let has_selected = selectors.is_some_and(|s| s.has(StyleSelector::Selected));

        Self::set_selector_interest_entry(&mut self.responsive_selector_views, id, has_responsive);
        Self::set_selector_interest_entry(&mut self.disabled_selector_views, id, has_disabled);
        Self::set_selector_interest_entry(&mut self.selected_selector_views, id, has_selected);
    }

    fn set_selector_interest_entry(
        index: &mut FxHashMap<ViewId, ()>,
        id: ViewId,
        interested: bool,
    ) {
        if interested {
            index.insert(id, ());
        } else {
            index.remove(&id);
        }
    }

    fn is_descendant_of(descendant: ViewId, ancestor: ViewId) -> bool {
        let mut current = descendant.parent();
        while let Some(parent) = current {
            if parent == ancestor {
                return true;
            }
            current = parent.parent();
        }
        false
    }

    pub(crate) fn mark_descendants_with_selector_dirty(
        &mut self,
        ancestor: ViewId,
        selector: StyleSelector,
    ) {
        let candidates: Vec<ViewId> = match selector {
            StyleSelector::Disabled => self.disabled_selector_views.keys().copied().collect(),
            StyleSelector::Selected => self.selected_selector_views.keys().copied().collect(),
            _ => return,
        };

        for view_id in candidates {
            if Self::is_descendant_of(view_id, ancestor) {
                self.mark_style_dirty_with(
                    view_id.element_id(),
                    StyleReason::with_selector(selector),
                );
            }
        }
    }

    pub(crate) fn mark_descendants_with_responsive_selector_dirty(&mut self, ancestor: ViewId) {
        let candidates: Vec<ViewId> = self.responsive_selector_views.keys().copied().collect();

        for view_id in candidates {
            if Self::is_descendant_of(view_id, ancestor) {
                self.mark_style_dirty_with(
                    view_id.element_id(),
                    StyleReason::with_selectors(StyleSelectors::empty().responsive()),
                );
            }
        }
    }

    pub(crate) fn update_context_menu(
        &mut self,
        actions: HashMap<MenuId, Box<dyn Fn() + 'static>>,
    ) {
        self.context_menu = actions;
    }

    /// returns the previously set cursor if there was one
    pub fn set_cursor(
        &mut self,
        id: impl Into<ElementId>,
        cursor: CursorStyle,
    ) -> Option<CursorStyle> {
        self.needs_cursor_resolution = true;
        self.element_id_cursors.insert(id.into(), cursor)
    }

    /// returns the previously set cursor if there was one
    pub fn clear_cursor(&mut self, id: impl Into<ElementId>) -> Option<CursorStyle> {
        self.needs_cursor_resolution = true;
        self.element_id_cursors.remove(&id.into())
    }
}

// ─────────────────────────────────────────────────────────────────────
// Style dirty map
// ─────────────────────────────────────────────────────────────────────
impl WindowState {
    /// Resolve an ElementId to the dirty map entry key (always a ViewId) and
    /// wrap the reason in a TARGET if the element is a sub-element rather than
    /// the view's primary element.
    fn resolve_dirty_reason(
        &mut self,
        element_id: ElementId,
        reason: StyleReason,
    ) -> (ViewId, StyleReason) {
        let view_id = element_id.owning_id();
        if element_id.is_view() {
            (view_id, reason)
        } else {
            (view_id, StyleReason::with_target(element_id, reason))
        }
    }

    pub(crate) fn mark_style_dirty_with(&mut self, element_id: ElementId, reason: StyleReason) {
        use std::collections::hash_map::Entry;
        let (view_id, reason) = self.resolve_dirty_reason(element_id, reason);
        match self.style_dirty.entry(view_id) {
            Entry::Occupied(mut e) => e.get_mut().merge(reason),
            Entry::Vacant(e) => {
                e.insert(reason);
            }
        }
    }

    pub(crate) fn mark_style_dirty_selector(
        &mut self,
        element_id: ElementId,
        selector: StyleSelector,
    ) {
        self.mark_style_dirty_with(
            element_id,
            StyleReason::with_selectors(StyleSelectors::empty().set_selector(selector, true)),
        );
    }
}

/// Walks the layout tree from `root`, and returns each view taffy placed against a containing
/// block other than its parent view, with that block's place.
fn find_boxes_placed_away_from_their_parent(
    s: &ViewStorage,
    taffy: &taffy::TaffyTree<LayoutNodeCx>,
    root: NodeId,
) -> Vec<(ViewId, ContainingBlock)> {
    // Each node's origin in the root's space, from the locations taffy gives relative to each
    // node's containing block.
    let mut origin: FxHashMap<NodeId, Vec2> = FxHashMap::default();
    let mut block_of: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    let mut found = Vec::new();
    origin.insert(root, Vec2::ZERO);
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let node_origin = origin[&node];
        if let Ok(hoisted) = taffy.hoisted_children(node) {
            for &boxed in hoisted {
                block_of.insert(boxed, node);
            }
        }
        let Ok(children) = taffy.children(node) else {
            continue;
        };
        for &child in children.iter().rev() {
            let block = block_of.get(&child).copied().unwrap_or(node);
            let location = taffy
                .layout(child)
                .map_or(taffy::Point::ZERO, |l| l.location);
            let block_origin = if block == node {
                node_origin
            } else {
                origin[&block]
            };
            origin.insert(
                child,
                block_origin + Vec2::new(location.x as f64, location.y as f64),
            );
            if block != node {
                found.push((child, block));
            }
            stack.push(child);
        }
    }

    found
        .into_iter()
        .filter_map(|(node, block)| {
            let view = *s.taffy_to_view.get(&node)?;
            if s.overlays.contains_key(view) {
                return None;
            }
            let parent = s.parent.get(view).copied().flatten()?;
            let block_view = nearest_view(s, taffy, block)?;
            if block_view == parent {
                return None;
            }
            let block_view_node = s.states.get(block_view)?.borrow().layout_id;
            let parent_node = s.states.get(parent)?.borrow().layout_id;
            Some((
                view,
                ContainingBlock {
                    view: block_view,
                    offset_in_block: origin[&block] - origin[&block_view_node],
                    offset_in_parent: origin[&block] - origin[&parent_node],
                },
            ))
        })
        .collect()
}

/// The view that owns `node`, or the nearest view above it.
fn nearest_view(
    s: &ViewStorage,
    taffy: &taffy::TaffyTree<LayoutNodeCx>,
    mut node: NodeId,
) -> Option<ViewId> {
    loop {
        if let Some(&view) = s.taffy_to_view.get(&node) {
            return Some(view);
        }
        node = taffy.parent(node)?;
    }
}

type PaintSlot = (usize, usize, usize, usize);

/// Puts `view`'s box children in paint order: its child views in view order, each followed by
/// the boxes placed against `view` from inside that child. A sub-element keeps its place after
/// the box before it.
fn order_box_children(s: &ViewStorage, box_tree: &mut BoxTree, view: ViewId) {
    let Some(element) = s.states.get(view).map(|state| state.borrow().element_id) else {
        return;
    };
    let children = s.children.get(view).map_or(&[][..], |c| c.as_slice());
    let placed_here = s
        .states
        .get(view)
        .map(|state| state.borrow().placed_here.clone())
        .unwrap_or_default();
    let holder_index = |mut inner: ViewId| -> Option<usize> {
        loop {
            let parent = s.parent.get(inner).copied().flatten()?;
            if parent == view {
                return children.iter().position(|&c| c == inner);
            }
            inner = parent;
        }
    };
    let current = box_tree.children_of(element.0).to_vec();
    // (child slot, 0 for the child itself or 1 for a box placed from inside it, place among
    // those boxes, place of a sub-element after them); child slots count from 1, so a
    // sub-element before every child stays first.
    let mut keyed: SmallVec<[(PaintSlot, understory_box_tree::NodeId); 16]> = SmallVec::new();
    let mut last = (0, 0, 0, 0);
    for (position, &node) in current.iter().enumerate() {
        let key = box_tree
            .element_id_of(node)
            .filter(|child| child.is_view())
            .and_then(|child| {
                let child_view = child.owning_id();
                if let Some(at) = placed_here.iter().position(|&p| p == child_view) {
                    holder_index(child_view).map(|holder| (holder + 1, 1, at, 0))
                } else {
                    children
                        .iter()
                        .position(|&c| c == child_view)
                        .map(|index| (index + 1, 0, 0, 0))
                }
            })
            .unwrap_or((last.0, last.1, last.2, position + 1));
        last = key;
        keyed.push((key, node));
    }
    keyed.sort_by_key(|&(key, _)| key);
    if keyed
        .iter()
        .map(|&(_, node)| node)
        .eq(current.iter().copied())
    {
        return;
    }
    for (_, node) in keyed {
        box_tree.reparent(node, Some(element.0));
    }
}

#[derive(Debug, Clone)]
struct ViewBoxProperties {
    element_id: ElementId,
    local_rect: Rect,
    local_transform: Affine,
    scroll_offset: Vec2,
    clip: Option<RoundedRect>,
}

/// A sticky view's offset from its laid-out place, from its nearest scroll container and that
/// container's current scroll. The scroll container is the nearest view whose overflow is
/// hidden or scroll, else the root, along the containing-block chain: a view placed against a
/// containing block other than its parent steps to that block.
fn sticky_offset_of(
    s: &ViewStorage,
    taffy: &taffy::TaffyTree<LayoutNodeCx>,
    view: ViewId,
) -> Option<Vec2> {
    let layout_of = |v: ViewId| {
        let node = s.states.get(v)?.borrow().layout_id;
        taffy.layout(node).ok().copied()
    };
    let parent_of = |v: ViewId| s.parent.get(v).copied().flatten();
    let is_scroller = |v: ViewId| {
        let Some(node) = s.states.get(v).map(|st| st.borrow().layout_id) else {
            return false;
        };
        taffy.style(node).is_ok_and(|style| {
            [style.overflow.x, style.overflow.y]
                .iter()
                .any(|o| matches!(o, taffy::Overflow::Hidden | taffy::Overflow::Scroll))
        })
    };
    // The view `v`'s box is placed against, and where it sits in that view's space, moved by
    // its own sticky offset.
    let step_up = |v: ViewId| {
        let layout = layout_of(v)?;
        let state = s.states.get(v)?.borrow();
        let at =
            Vec2::new(layout.location.x as f64, layout.location.y as f64) + state.sticky_offset;
        match state.containing_block.as_deref() {
            Some(block) => Some((block.view, at + block.offset_in_block)),
            None => Some((parent_of(v)?, at)),
        }
    };

    let parent = parent_of(view)?;
    let mut parent_at = Vec2::ZERO;
    let mut scroller = parent;
    while !is_scroller(scroller) {
        let Some((up, at)) = step_up(scroller) else {
            break;
        };
        parent_at += at;
        scroller = up;
    }

    let layout = layout_of(view)?;
    let at = parent_at + Vec2::new(layout.location.x as f64, layout.location.y as f64);
    let border_box = Rect::from_origin_size(
        at.to_point(),
        (layout.size.width as f64, layout.size.height as f64),
    );
    let margin = Insets::new(
        layout.margin.left as f64,
        layout.margin.top as f64,
        layout.margin.right as f64,
        layout.margin.bottom as f64,
    );

    let containing_block = if parent == scroller {
        Rect::new(
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::INFINITY,
        )
    } else {
        let parent_layout = layout_of(parent)?;
        let inner = |edge: fn(&taffy::Rect<f32>) -> f32| {
            (edge(&parent_layout.border) + edge(&parent_layout.padding)) as f64
        };
        Rect::new(
            parent_at.x + inner(|r| r.left),
            parent_at.y + inner(|r| r.top),
            parent_at.x + parent_layout.size.width as f64 - inner(|r| r.right),
            parent_at.y + parent_layout.size.height as f64 - inner(|r| r.bottom),
        )
    };

    let scroller_layout = layout_of(scroller)?;
    let scroll = s.states.get(scroller)?.borrow().child_translation;
    // The scrollport is the scroller's padding box (CSS Overflow 3, section 2.1).
    let border = scroller_layout.border;
    let scrollport = Rect::new(
        scroll.x + border.left as f64,
        scroll.y + border.top as f64,
        scroll.x + (scroller_layout.size.width - border.right) as f64,
        scroll.y + (scroller_layout.size.height - border.bottom) as f64,
    );

    let state = s.states.get(view)?.borrow();
    let props = &state.layout_props;
    let font_size_cx = props.font_size_cx();
    let insets = StickyInsets {
        top: props
            .inset_top()
            .resolve(scrollport.height(), &font_size_cx),
        right: props
            .inset_right()
            .resolve(scrollport.width(), &font_size_cx),
        bottom: props
            .inset_bottom()
            .resolve(scrollport.height(), &font_size_cx),
        left: props
            .inset_left()
            .resolve(scrollport.width(), &font_size_cx),
    };
    Some(sticky_offset(
        border_box,
        margin,
        containing_block,
        scrollport,
        insets,
    ))
}

// New helper function to compute view's box tree properties
fn compute_view_box_properties(
    s: &ViewStorage,
    view_id: ViewId,
    layout: taffy::Layout,
    parent_scroll: Vec2,
) -> ViewBoxProperties {
    let size = Size::new(layout.size.width as f64, layout.size.height as f64);
    let local_rect = Rect::from_origin_size(Point::ZERO, size);
    let mut local_pos = Point::new(layout.location.x as f64, layout.location.y as f64);
    let mut parent_scroll = parent_scroll;

    let state = s.states.get(view_id).unwrap();
    let state_borrow = state.borrow();
    local_pos += state_borrow.sticky_offset;
    if let Some(block) = state_borrow.containing_block.as_deref() {
        local_pos += block.offset_in_block;
        parent_scroll = s
            .states
            .get(block.view)
            .map_or(Vec2::ZERO, |block| block.borrow().child_translation);
    }

    let font_size_cx = state_borrow.layout_props.font_size_cx();
    let style_transform = state_borrow
        .view_transform_props
        .affine(size, &font_size_cx);
    let view_local_transform = style_transform * state_borrow.transform;
    let scroll_offset = state_borrow.child_translation;
    let clip = state_borrow
        .view_transform_props
        .clip_rect(local_rect, &font_size_cx);
    let element_id = state_borrow.element_id;

    drop(state_borrow);

    // Compute local transform
    let parent_transform_for_children = Affine::translate(-parent_scroll);
    let local_transform = parent_transform_for_children
        * Affine::translate(local_pos.to_vec2())
        * view_local_transform;

    ViewBoxProperties {
        element_id,
        local_rect,
        local_transform,
        scroll_offset,
        clip,
    }
}

fn compute_absolute_transforms_and_boxes(
    s: &ViewStorage,
    layout_tree: Rc<RefCell<taffy::TaffyTree<LayoutNodeCx>>>,
    box_tree: Rc<RefCell<BoxTree>>,
    node: NodeId,
    parent_scroll: Vec2,
) {
    let taffy = layout_tree.borrow();
    let layout = *taffy.layout(node).unwrap();
    let children = taffy.children(node).ok().map(|c| c.to_vec());
    drop(taffy);

    if let Some(&view_id) = s.taffy_to_view.get(&node) {
        let props = compute_view_box_properties(s, view_id, layout, parent_scroll);

        // Update box tree
        {
            let mut box_tree = box_tree.borrow_mut();
            box_tree.set_local_bounds(props.element_id.0, props.local_rect);
            box_tree.set_local_clip(props.element_id.0, props.clip);
            box_tree.set_local_transform(props.element_id.0, props.local_transform);
        }

        // Recurse with this view's scroll offset
        if let Some(children) = children {
            for &child in &children {
                compute_absolute_transforms_and_boxes(
                    s,
                    layout_tree.clone(),
                    box_tree.clone(),
                    child,
                    props.scroll_offset,
                );
            }
        }
    } else {
        // No view for this layout node, just recurse with parent's values
        if let Some(children) = children {
            for &child in &children {
                compute_absolute_transforms_and_boxes(
                    s,
                    layout_tree.clone(),
                    box_tree.clone(),
                    child,
                    parent_scroll,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use crate::views::Stack;
    use peniko::kurbo::Affine;

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::{Decorators, Empty};
    use crate::{HasViewId, IntoView};

    /// A told time that moves takes the next frame off its point.
    #[test]
    fn a_commit_with_no_drag_leaves_the_told_time_alone() {
        use peniko::kurbo::{Rect, Size};

        let root = crate::ViewId::new_root();
        crate::window::current::set_current_root(root);
        let view = Empty::new().style(|s| s.size(20.0, 20.0));
        let node = view.view_id().element_id().0;
        let size = Size::new(100.0, 100.0);
        let mut window = crate::window::handle::WindowHandle::new_headless(root, view, size, 1.0);
        root.keep_told_time();
        let told = root.now();
        std::thread::sleep(std::time::Duration::from_millis(3));

        window.window_state.request_paint = false;
        let wider = Rect::new(0.0, 0.0, 40.0, 20.0);
        root.box_tree().borrow_mut().set_local_bounds(node, wider);
        window.window_state.commit_box_tree();
        assert!(window.window_state.request_paint, "the width changed");
        assert_eq!(root.told_time(), Some(told));
        window.close_dropped();
    }

    #[test]
    fn a_frame_that_only_moves_a_zero_size_view_requests_a_paint() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(0.0, 0.0));
        let child_id = child.view_id();
        let view = Stack::new()
            .children(child)
            .style(|s| s.size(100.0, 100.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.clear_paint_request();

        let box_tree = child_id.box_tree();
        let node = child_id.element_id().0;
        box_tree
            .borrow_mut()
            .set_local_transform(node, Affine::translate((40.0, 0.0)));
        harness.process_update_no_paint();
        assert!(!box_tree.borrow().needs_commit(), "the frame committed");
        assert_eq!(
            box_tree.borrow_mut().world_transform(node),
            Some(Affine::translate((40.0, 0.0))),
            "the frame committed the move"
        );
        assert!(
            harness.paint_requested(),
            "a view painting outside empty bounds, such as a shadow, moved"
        );
    }

    #[test]
    fn a_frame_that_changes_nothing_requests_no_paint() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(0.0, 0.0));
        let child_id = child.view_id();
        let view = Stack::new()
            .children(child)
            .style(|s| s.size(100.0, 100.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        harness.clear_paint_request();

        let box_tree = child_id.box_tree();
        let node = child_id.element_id().0;
        let current = box_tree
            .borrow()
            .local_transform(node)
            .expect("a live node");
        assert!(!box_tree.borrow_mut().set_local_transform(node, current));
        crate::message::add_update_message(crate::message::UpdateMessage::RequestBoxTreeCommit);
        harness.process_update_no_paint();
        assert!(
            !harness.paint_requested(),
            "a commit with no change requested a paint"
        );
    }
}

#[cfg(test)]
mod focused_view_tests {
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::Rect;
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use understory_box_tree::NodeFlags;

    use crate::{
        HasViewId,
        headless::{HeadlessHarness, TestRoot},
        style::FocusScope,
        view::{ParentView, ViewId},
        views::{Decorators, Empty, Stack},
    };

    fn focused_view(harness: &HeadlessHarness) -> Option<ViewId> {
        harness.with_window(|window| window.window_state.focused_view())
    }

    fn navigable() -> Empty {
        Empty::new().style(|s| s.size(10., 10.).keyboard_navigable())
    }

    /// A focusable row of `a` and `b`, the restore scope holding `c`, the focusable `holder`
    /// holding `d`, and the focusable `owner`.
    struct Scene {
        harness: HeadlessHarness,
        root: ViewId,
        a: ViewId,
        b: ViewId,
        scope: ViewId,
        c: ViewId,
        holder: ViewId,
        d: ViewId,
        owner: ViewId,
        show_scope: RwSignal<bool>,
        show_d: RwSignal<bool>,
    }

    impl Scene {
        fn new() -> Scene {
            let root = TestRoot::new();
            let show_scope = RwSignal::new(true);
            let show_d = RwSignal::new(true);
            let (a, b, c) = (navigable(), navigable(), navigable());
            let (a_id, b_id, c_id) = (a.view_id(), b.view_id(), c.view_id());
            let scope = Stack::new().children((c,)).style(move |s| {
                s.size(20., 20.)
                    .focus_scope(FocusScope::new().restore_focus(true))
                    .apply_if(!show_scope.get(), |s| s.hide())
            });
            let scope_id = scope.view_id();
            let d = Empty::new().style(move |s| {
                s.size(10., 10.)
                    .focusable()
                    .apply_if(!show_d.get(), |s| s.hide())
            });
            let d_id = d.view_id();
            let holder = Stack::new()
                .children((d,))
                .style(|s| s.size(20., 20.).focusable());
            let holder_id = holder.view_id();
            let owner = Empty::new().style(|s| s.size(30., 30.).focusable());
            let owner_id = owner.view_id();
            let view = Stack::new()
                .children((a, b, scope, holder, owner))
                .style(|s| s.flex_row().gap(10.).focusable());
            let root_id = view.view_id();
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
            harness.rebuild();
            Scene {
                harness,
                root: root_id,
                a: a_id,
                b: b_id,
                scope: scope_id,
                c: c_id,
                holder: holder_id,
                d: d_id,
                owner: owner_id,
                show_scope,
                show_d,
            }
        }

        fn views(&self) -> [ViewId; 8] {
            [
                self.root,
                self.a,
                self.b,
                self.scope,
                self.c,
                self.holder,
                self.d,
                self.owner,
            ]
        }

        #[track_caller]
        fn assert_focused_view(&self, expected: ViewId, after: &str) {
            let found = focused_view(&self.harness);
            assert_eq!(found, Some(expected), "after {after}");
            for v in self.views() {
                assert_eq!(
                    self.harness.is_focused(v),
                    found == Some(v),
                    "after {after}, is_focused({v:?}) agrees with focused_view() = {found:?}"
                );
            }
        }

        fn press(&mut self, id: ViewId) {
            let centre = id.visual_rect().center();
            self.harness.pointer_down(centre.x, centre.y);
            self.harness.pointer_up(centre.x, centre.y);
            self.harness.rebuild();
        }
    }

    #[test]
    fn nothing_focused_then_a_requested_view_then_nothing_after_a_clear() {
        let mut scene = Scene::new();
        assert_eq!(focused_view(&scene.harness), None, "at the start");

        scene.a.request_focus();
        scene.harness.rebuild();
        scene.assert_focused_view(scene.a, "request_focus on a");

        scene.a.clear_focus();
        scene.harness.rebuild();
        assert_eq!(focused_view(&scene.harness), None, "after clear_focus");
    }

    #[test]
    fn a_pointer_down_moves_it_to_the_pressed_view() {
        let mut scene = Scene::new();
        scene.a.request_focus();
        scene.harness.rebuild();

        scene.press(scene.b);
        scene.assert_focused_view(scene.b, "a press on b");
    }

    #[test]
    fn tab_moves_it_to_the_next_navigable_view() {
        let mut scene = Scene::new();
        scene.a.request_focus();
        scene.harness.rebuild();

        scene
            .harness
            .key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        scene.harness.rebuild();
        scene.assert_focused_view(scene.b, "Tab from a");
    }

    #[test]
    fn an_accessibility_focus_action_moves_it_to_the_target() {
        use accesskit::{Action, ActionRequest, TreeId};
        let mut scene = Scene::new();
        scene.a.request_focus();
        scene.harness.rebuild();

        let delivered = crate::accessibility::perform_action(
            scene.b,
            ActionRequest {
                action: Action::Focus,
                target_tree: TreeId::ROOT,
                target_node: scene.b.accesskit_id(),
                data: None,
            },
        );
        assert!(delivered, "the focus action is delivered");
        scene.harness.rebuild();
        scene.assert_focused_view(scene.b, "a focus action on b");
    }

    #[test]
    fn hiding_the_focused_view_moves_it_to_the_focusable_ancestor() {
        let mut scene = Scene::new();
        scene.d.request_focus();
        scene.harness.rebuild();
        scene.assert_focused_view(scene.d, "request_focus on d");

        scene.show_d.set(false);
        scene.harness.rebuild();
        scene.assert_focused_view(scene.holder, "hiding d");
    }

    #[test]
    fn closing_a_restore_scope_moves_it_back_to_the_recorded_view() {
        let mut scene = Scene::new();
        scene.a.request_focus();
        scene.harness.rebuild();
        scene.c.request_focus();
        scene.harness.rebuild();
        scene.assert_focused_view(scene.c, "request_focus on c");

        scene.show_scope.set(false);
        scene.harness.rebuild();
        scene.assert_focused_view(scene.a, "hiding the restore scope");
    }

    #[test]
    fn focus_on_a_child_element_gives_its_owner() {
        let mut scene = Scene::new();
        let owner = scene.owner;
        let element = owner.create_child_element_id(1);
        {
            let box_tree = owner.box_tree();
            let mut box_tree = box_tree.borrow_mut();
            box_tree.set_local_bounds(element.0, Rect::new(0., 0., 10., 10.));
            box_tree.set_flags(element.0, NodeFlags::VISIBLE | NodeFlags::PICKABLE);
        }
        assert!(owner.set_focusable_for_element(element, true));
        scene.harness.rebuild();

        let corner = owner.visual_rect().origin();
        scene.harness.pointer_down(corner.x + 5., corner.y + 5.);
        scene.harness.pointer_up(corner.x + 5., corner.y + 5.);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(element),
            "the press focuses the child element"
        );
        assert_eq!(focused_view(&scene.harness), Some(owner));
        assert!(
            !scene.harness.is_focused(owner),
            "the owner's own element is not focused"
        );
        assert!(
            scene
                .harness
                .with_window(|window| window.window_state.is_focus_within(owner)),
            "focus is within the owner"
        );
    }
}
