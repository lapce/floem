use floem::text::FONT_CONTEXT;
use floem::views::Label;
use floem::window::WindowConfig;
use floem::ParentView;
use floem::{
    reactive::{RwSignal, SignalGet, SignalUpdate},
    views::{ButtonClass, Decorators, Stack},
    Application, IntoView,
};
use fontique::GenericFamily;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

const FIRA_MONO: &[u8] = include_bytes!("../fonts/FiraMono-Medium.ttf");
const FIRA_SANS: &[u8] = include_bytes!("../fonts/FiraSans-Medium.ttf");
const DEJAVU_SERIF: &[u8] = include_bytes!("../fonts/DejaVuSerif.ttf");

pub fn app_view() -> impl IntoView {
    // Create a reactive signal with a counter value, defaulting to 0
    let counter = RwSignal::new(0);

    // Create a vertical layout
    Stack::new()
        .children((
            // The counter value updates automatically, thanks to reactivity
            Label::new(move || format!("Value: {}", counter.get())),
            // Create a horizontal layout
            Stack::new().children((
                "Increment".class(ButtonClass).on_click(move |_| {
                    counter.update(|value| *value += 1);
                }),
                "Decrement".class(ButtonClass).on_click(move |_| {
                    counter.update(|value| *value -= 1);
                }),
            )),
        ))
        .style(|s| s.flex_col())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen(start))]
pub fn run() {
    #[cfg(target_family = "wasm")]
    console_error_panic_hook::set_once();

    {
        // A browser gives no access to the fonts of the system, so the generic families are empty.
        let fonts = &mut FONT_CONTEXT.lock().collection;
        for (font, generic) in [
            (FIRA_SANS, GenericFamily::SansSerif),
            (FIRA_MONO, GenericFamily::Monospace),
            (DEJAVU_SERIF, GenericFamily::Serif),
        ] {
            let families = fonts.register_fonts(font.to_vec().into(), None);
            fonts.append_generic_families(generic, families.into_iter().map(|(id, _)| id));
        }
    }

    let window_config = WindowConfig::default().web_config(|w| w.canvas_id("the-canvas"));

    Application::new()
        .open_window(move |_| app_view(), Some(window_config))
        .run()
}
