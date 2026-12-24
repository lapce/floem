//! Drives its own window from a second thread through an `AutomationHandle`: lists the window,
//! presses the button by its semantics node, reads the change back and takes a screenshot.
//! Then checks that a call made after the app exits fails. Exits 0 when every step saw what it
//! expected. With the argument `off-thread` it makes the handle on another thread, which the app
//! refuses with a panic when it starts.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use floem::accesskit::{
    Action, ActionRequest, Affine, Node, NodeId, Rect, Role, TreeId, TreeUpdate,
};
use floem::automation::{AutomationError, AutomationHandle, WindowInfo};
use floem::peniko::Color;
use floem::prelude::*;
use futures::executor::block_on;

const BUTTON_COLOUR: Color = Color::from_rgb8(30, 144, 255);

static PASSED: AtomicBool = AtomicBool::new(false);

fn app_view() -> impl IntoView {
    let presses = RwSignal::new(0);
    Stack::new()
        .children((
            Button::new()
                .children(Empty::new())
                .on_click(move |_| presses.update(|n| *n += 1))
                .accessible_label("Press")
                .style(|s| {
                    s.size(160.0, 80.0)
                        .background(BUTTON_COLOUR)
                        .hover(|s| s.background(BUTTON_COLOUR))
                        .active(|s| s.background(BUTTON_COLOUR))
                }),
            Label::new(move || format!("pressed {}", presses.get())),
        ))
        .style(|s| s.flex_col().gap(20.0).padding(40.0))
}

fn find(tree: &TreeUpdate, matches: impl Fn(&Node) -> bool) -> Option<(NodeId, &Node)> {
    tree.nodes
        .iter()
        .find(|(_, node)| matches(node))
        .map(|(id, node)| (*id, node))
}

/// The node's bounds in window logical coordinates: through its own and its ancestors'
/// transforms, not the root's.
fn window_bounds(tree: &TreeUpdate, id: NodeId) -> Option<Rect> {
    let root = tree.tree.as_ref()?.root;
    let parent_of = |child: NodeId| {
        tree.nodes
            .iter()
            .find(|(_, node)| node.children().contains(&child))
            .map(|(id, _)| *id)
    };
    let node_of = |id: NodeId| tree.nodes.iter().find(|(node, _)| *node == id);
    let bounds = node_of(id)?.1.bounds()?;
    let mut transform = Affine::IDENTITY;
    let mut current = id;
    while current != root {
        if let Some(own) = node_of(current)?.1.transform() {
            transform = *own * transform;
        }
        current = parent_of(current)?;
    }
    Some(transform.transform_rect_bbox(bounds))
}

fn drive(
    handle: AutomationHandle,
    early: impl Future<Output = Result<Vec<WindowInfo>, AutomationError>>,
) -> Result<(), String> {
    let windows = block_on(early).map_err(|e| format!("windows: {e}"))?;
    println!("sent before the loop ran: {} window(s)", windows.len());
    let window = windows.first().ok_or("no window")?.clone();
    println!("window: {window:?}");

    let tree = block_on(handle.tree(window.id)).map_err(|e| format!("tree: {e}"))?;
    let (button, _) =
        find(&tree, |node| node.role() == Role::Button).ok_or("no button in the tree")?;
    let bounds = window_bounds(&tree, button).ok_or("the button has no bounds")?;
    // Sent before the click's reply, so the tree shows the click only if the click's own
    // update passes ran before the reply.
    let click = handle.perform_action(
        window.id,
        ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: button,
            data: None,
        },
    );
    let next = handle.tree(window.id);
    let delivered = block_on(click).map_err(|e| format!("perform_action: {e}"))?;
    println!("click delivered: {delivered}");

    let tree = block_on(next).map_err(|e| format!("tree: {e}"))?;
    let pressed = find(&tree, |node| node.value() == Some("pressed 1")).is_some();
    println!("next tree shows \"pressed 1\": {pressed}");

    let shot = block_on(handle.screenshot(window.id)).map_err(|e| format!("screenshot: {e}"))?;
    let expected = (
        (window.size.width * window.scale).round() as u32,
        (window.size.height * window.scale).round() as u32,
    );
    println!(
        "screenshot: {}x{}, window {}x{}",
        shot.width, shot.height, expected.0, expected.1
    );
    let x = ((bounds.x0 + bounds.x1) / 2.0 * window.scale) as usize;
    let y = ((bounds.y0 + bounds.y1) / 2.0 * window.scale) as usize;
    let at = (y * shot.width as usize + x) * 4;
    let pixel = &shot.data[at..at + 4];
    let colour = BUTTON_COLOUR.to_rgba8().to_u8_array();
    println!("pixel at the button's centre ({x}, {y}): {pixel:?}, button colour {colour:?}");

    if !delivered || !pressed || (shot.width, shot.height) != expected || pixel != colour {
        return Err("a check failed".into());
    }
    Ok(())
}

fn main() {
    let handle = if std::env::args().nth(1).as_deref() == Some("off-thread") {
        std::thread::spawn(AutomationHandle::new).join().unwrap()
    } else {
        AutomationHandle::new()
    };
    let after_exit = handle.clone();
    let (sent, wait_for_sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let early = handle.windows();
        sent.send(()).unwrap();
        match drive(handle, early) {
            Ok(()) => {
                PASSED.store(true, Ordering::SeqCst);
                Application::quit();
            }
            Err(error) => {
                eprintln!("failed: {error}");
                std::process::exit(1);
            }
        }
    });
    wait_for_sent.recv().unwrap();
    Application::launch(app_view);

    let closed = std::thread::spawn(move || block_on(after_exit.windows()))
        .join()
        .unwrap();
    println!("a call after the app exited: {closed:?}");
    if PASSED.load(Ordering::SeqCst) && closed == Err(AutomationError::Closed) {
        println!("ok");
    } else {
        std::process::exit(1);
    }
}
