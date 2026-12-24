use floem::prelude::*;
use localization::*;

fn main() {
    Application::launch(counter_view);
}

fn counter_view() -> impl IntoView {
    let localizations = LocaleMap::from_resources([
        ("en-US", include_str!("../locales/en-US/app.ftl")),
        ("pl-PL", include_str!("../locales/pl-PL/app.ftl")),
    ])
    .unwrap();

    let langauge = RwSignal::new(None);

    let mut counter = RwSignal::new(0);

    let lang_tabs = Stack::horizontal()
        .children((
            "System Default"
                .class(TabSelectorClass)
                .style(move |s| s.apply_if(langauge.get().is_none(), |s| s.set_selected(true)))
                .on_click(move |_| langauge.set(None)),
            "pl-PL"
                .class(TabSelectorClass)
                .style(move |s| {
                    s.apply_opt(langauge.get(), |s, l| {
                        s.apply_if(l == "pl-PL", |s| s.set_selected(true))
                    })
                })
                .on_click(move |_| langauge.set(Some("pl-PL"))),
            "en-US"
                .class(TabSelectorClass)
                .style(move |s| {
                    s.apply_opt(langauge.get(), |s, l| {
                        s.apply_if(l == "en-US", |s| s.set_selected(true))
                    })
                })
                .on_click(move |_| langauge.set(Some("en-US"))),
        ))
        .style(|s| s.width_full().padding_top(30.).justify_center().gap(10.));

    let value_controls = Stack::horizontal()
        .children((
            Button::new()
                .children(L10n::new("inc").fallback(|| "increment"))
                .on_click(move |_| counter += 1),
            L10n::new("val")
                .fallback(move || format!("{counter}"))
                .arg("counter", move || counter.get()),
            Button::new()
                .children(L10n::new("dec").fallback(|| "decrement"))
                .on_click(move |_| counter -= 1),
        ))
        .style(|s| s.size_full().items_center().justify_center().gap(10.));

    Stack::vertical()
        .children((lang_tabs, value_controls))
        .style(move |s| {
            s.size_full()
                .items_center()
                .justify_center()
                .custom(|ls: L10nCustomStyle| {
                    ls.bundle(localizations.clone())
                        .apply_opt(langauge.get(), |ls, locale| {
                            ls.locale(locale.parse::<LanguageIdentifier>().unwrap())
                        })
                })
        })
        .on_event_stop(
            listener::KeyUp,
            |_,
             KeyEvent {
                 event: KeyboardEvent { key, .. },
                 ..
             }| {
                if *key == Key::Named(NamedKey::F11) {
                    Window::current().open_inspector();
                }
            },
        )
}
