use floem::ParentView;
use floem::{
    animate::Animation,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    views::*,
    Application, IntoView,
};

#[derive(Clone, Copy, PartialEq)]
enum ViewSwitcher {
    One,
    Two,
}
impl ViewSwitcher {
    fn toggle(&mut self) {
        *self = match self {
            ViewSwitcher::One => ViewSwitcher::Two,
            ViewSwitcher::Two => ViewSwitcher::One,
        };
    }

    fn view(&self, state: RwSignal<Self>) -> impl IntoView {
        Clip::new().children(
            match self {
                ViewSwitcher::One => view_one().into_any(),
                ViewSwitcher::Two => view_two(state).into_any(),
            }
            .animation(Animation::scale_effect),
        )
    }
}

fn main() {
    Application::launch(app_view);
}

fn app_view() -> impl IntoView {
    let view = RwSignal::new(ViewSwitcher::One);

    Stack::vertical()
        .children((
            Button::new()
                .children("Switch views")
                .on_click(move |_| view.update(|which| which.toggle())),
            Stack::new()
                .stateful_children(move || view.get(), move |which| which.view(view))
                .style(|s| s.border(1.).border_radius(5)),
        ))
        .style(|s| {
            s.width_full()
                .height_full()
                .items_center()
                .justify_center()
                .gap(20)
        })
}

fn view_one() -> impl IntoView {
    // container used to make the text clip evenly on both sides while animating
    Stack::new()
        .children("A view")
        .style(|s| s.size(100, 100).items_center().justify_center())
}

fn view_two(view: RwSignal<ViewSwitcher>) -> impl IntoView {
    Stack::vertical()
        .children((
            "Another view",
            Button::new()
                .children("Switch back")
                .on_click(move |_| view.set(ViewSwitcher::One)),
        ))
        .style(|s| {
            s.row_gap(10.0)
                .size(150, 100)
                .items_center()
                .justify_center()
        })
}
