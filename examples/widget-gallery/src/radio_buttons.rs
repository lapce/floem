use std::fmt::Display;

use floem::{prelude::*, style_class};
use strum::IntoEnumIterator;

use crate::form::{form, form_item};

#[derive(PartialEq, Eq, Clone, Copy, strum::EnumIter)]
enum OperatingSystem {
    Windows,
    MacOS,
    Linux,
}

impl Display for OperatingSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            OperatingSystem::Windows => write!(f, "Windows"),
            OperatingSystem::MacOS => write!(f, "macOS"),
            OperatingSystem::Linux => write!(f, "Linux"),
        }
    }
}

style_class!(RadioButtonGroupClass);

pub fn radio_buttons_view() -> impl IntoView {
    // let width = 160.0;
    let operating_system = RwSignal::new(OperatingSystem::Windows);
    form((
        form_item(
            "Radio Buttons:",
            Stack::vertical()
                .children(
                    OperatingSystem::iter()
                        .map(move |os| RadioButton::new_rw(os, operating_system)),
                )
                .class(RadioButtonGroupClass),
        ),
        form_item(
            "Disabled Radio Buttons:",
            Stack::vertical()
                .children(OperatingSystem::iter().map(move |os| {
                    RadioButton::new(os, move || operating_system.get())
                        .style(|s| s.set_disabled(true))
                }))
                .class(RadioButtonGroupClass),
        ),
        form_item(
            "Labeled Radio Buttons:",
            Stack::vertical()
                .children(
                    OperatingSystem::iter()
                        .map(move |os| RadioButton::new_rw(os, operating_system).label(move || os)),
                )
                .class(RadioButtonGroupClass),
        ),
        form_item(
            "Disabled Labeled Radio Buttons:",
            Stack::vertical()
                .children(OperatingSystem::iter().map(move |os| {
                    RadioButton::new(os, move || operating_system.get())
                        .label(move || os)
                        .style(|s| s.set_disabled(true))
                }))
                .class(RadioButtonGroupClass),
        ),
    ))
    .style(|s| {
        s.class(RadioButtonGroupClass, |s| s.gap(10.).margin_left(5.))
            .class(LabelClass, |s| s.flex_shrink(0.0_f32))
    })
}
