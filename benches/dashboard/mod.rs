//! A dashboard and a positioning scene built on floem's public API, driven headless through
//! [`HeadlessHarness`]. The `dashboard` bench measures their interactions, the
//! `dashboard_checks` tests check that each interaction does what its name says, and the
//! `dashboard` example prints their fingerprint and memory use.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::Duration;

use floem::ViewId;
use floem::event::{Event, ScrollDelta, ScrollPhase, ScrollSource};
use floem::headless::{HeadlessHarness, TestRoot};
use floem::kurbo::{Point, Rect};
use floem::peniko::Color;
use floem::peniko::color::palette::css;
use floem::prelude::*;
use floem::style::{Background, FontSize, Position, TextColor};
use floem::ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers};

/// The window the scenes are laid out in.
pub const WINDOW: (f64, f64) = (1200.0, 800.0);

const ROW_HEIGHT: f64 = 32.0;

/// A frame of a headless window.
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Overview,
    Orders,
    Messages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    All,
    Open,
    Done,
}

/// One order. Its status and note change at run time, so they are signals.
#[derive(Clone)]
pub struct Order {
    pub id: usize,
    pub customer: String,
    pub amount: u32,
    pub progress: RwSignal<f64>,
    pub done: RwSignal<bool>,
    pub note: RwSignal<String>,
}

/// The views of one row, recorded as the row is built.
#[derive(Clone, Copy, Debug)]
pub struct RowIds {
    pub row: ViewId,
    pub toggle: ViewId,
    pub note: ViewId,
    pub bar: ViewId,
}

const CUSTOMERS: [&str; 8] = [
    "Ada Lovelace",
    "Grace Hopper",
    "Alan Turing",
    "Edsger Dijkstra",
    "Barbara Liskov",
    "Donald Knuth",
    "Frances Allen",
    "John Backus",
];

const MESSAGE_WORDS: [&str; 12] = [
    "the",
    "shipment",
    "left",
    "our",
    "warehouse",
    "this",
    "morning",
    "and",
    "should",
    "arrive",
    "within",
    "days",
];

fn orders(rows: usize) -> Rc<Vec<Order>> {
    Rc::new(
        (0..rows)
            .map(|id| Order {
                id,
                customer: CUSTOMERS[id % CUSTOMERS.len()].to_string(),
                amount: ((id * 7919) % 10_000) as u32,
                progress: RwSignal::new(((id * 37) % 101) as f64),
                done: RwSignal::new(id % 3 == 0),
                note: RwSignal::new(format!("order {id}")),
            })
            .collect(),
    )
}

fn message(i: usize) -> String {
    let words = 18 + i % 23;
    (0..words)
        .map(|w| MESSAGE_WORDS[(i + w * 5) % MESSAGE_WORDS.len()])
        .collect::<Vec<_>>()
        .join(" ")
}

/// The dashboard: a sidebar, a top bar with search, sort, filters and a menu, and three pages.
pub struct Dashboard {
    pub harness: HeadlessHarness,
    pub rows: usize,
    pub page: RwSignal<Page>,
    pub search: RwSignal<String>,
    pub filter: RwSignal<Filter>,
    pub ascending: RwSignal<bool>,
    pub menu_open: RwSignal<bool>,
    pub kpi: RwSignal<u32>,
    pub orders: Rc<Vec<Order>>,
    pub row_ids: Rc<RefCell<HashMap<usize, RowIds>>>,
    pub nav: [ViewId; 3],
    pub search_box: ViewId,
    pub sort_button: ViewId,
    pub filter_buttons: [ViewId; 3],
    pub menu_button: ViewId,
    pub menu: ViewId,
    pub list: ViewId,
    pub overview: ViewId,
    pub messages: ViewId,
}

impl Dashboard {
    /// Builds the dashboard with `rows` orders and messages, on the orders page, laid out once.
    pub fn new(rows: usize) -> Self {
        let root = TestRoot::new();
        let page = RwSignal::new(Page::Orders);
        let search = RwSignal::new(String::new());
        let filter = RwSignal::new(Filter::All);
        let ascending = RwSignal::new(true);
        let menu_open = RwSignal::new(false);
        let kpi = RwSignal::new(1200);
        let orders = orders(rows);
        let row_ids: Rc<RefCell<HashMap<usize, RowIds>>> = Rc::default();

        let nav_button = |name: &'static str, to: Page| {
            Label::new(name)
                .on_click(move |_| page.set(to))
                .style(move |s| {
                    s.padding(8.0)
                        .width_full()
                        .apply_if(page.get() == to, |s| s.background(css::LIGHT_BLUE))
                        .hover(|s| s.background(css::LIGHT_GRAY))
                })
        };
        let nav = [
            nav_button("Overview", Page::Overview),
            nav_button("Orders", Page::Orders),
            nav_button("Messages", Page::Messages),
        ];
        let nav_ids = [nav[0].view_id(), nav[1].view_id(), nav[2].view_id()];
        let [overview_nav, orders_nav, messages_nav] = nav;
        let sidebar = Stack::new()
            .children((overview_nav, orders_nav, messages_nav))
            .style(|s| {
                s.flex_col()
                    .width(180.0)
                    .height_full()
                    .background(css::WHITE_SMOKE)
            });

        let search_box = TextInput::new_rw(search).style(|s| s.width(240.0));
        let search_box_id = search_box.view_id();
        let sort_button = Label::new(move || {
            if ascending.get() {
                "Amount up"
            } else {
                "Amount down"
            }
        })
        .on_click(move |_| ascending.update(|a| *a = !*a))
        .style(|s| s.padding(6.0).hover(|s| s.background(css::LIGHT_GRAY)));
        let sort_button_id = sort_button.view_id();
        let filter_button = |name: &'static str, to: Filter| {
            Label::new(name)
                .on_click(move |_| filter.set(to))
                .style(move |s| {
                    s.padding(6.0)
                        .apply_if(filter.get() == to, |s| s.background(css::LIGHT_BLUE))
                })
        };
        let filters = [
            filter_button("All", Filter::All),
            filter_button("Open", Filter::Open),
            filter_button("Done", Filter::Done),
        ];
        let filter_ids = [
            filters[0].view_id(),
            filters[1].view_id(),
            filters[2].view_id(),
        ];
        let [all, open, done] = filters;
        let menu_button = Label::new("Menu")
            .on_click(move |_| menu_open.update(|o| *o = !*o))
            .style(|s| s.padding(6.0));
        let menu_button_id = menu_button.view_id();
        let menu = Stack::new()
            .children((
                Label::new("Export"),
                Label::new("Print"),
                Label::new("Settings"),
            ))
            .style(move |s| {
                s.flex_col()
                    .absolute()
                    .inset_top(40.0)
                    .inset_right(0.0)
                    .width(160.0)
                    .padding(6.0)
                    .background(css::WHITE)
                    .border(1.0)
                    .z_index(10)
                    .apply_if(!menu_open.get(), |s| s.hide())
            });
        let menu_id = menu.view_id();
        let topbar = Stack::new()
            .children((search_box, sort_button, all, open, done, menu_button, menu))
            .style(|s| {
                s.items_center()
                    .gap(8.0)
                    .padding(8.0)
                    .height(48.0)
                    .width_full()
            });

        let kpi_card = move |name: &'static str, scale: u32| {
            Stack::new()
                .children((
                    Label::new(name).style(|s| s.font_size(12.0).color(css::GRAY)),
                    Label::new(move || kpi.get() * scale).style(|s| s.font_size(24.0)),
                ))
                .style(|s| {
                    s.flex_col()
                        .items_start()
                        .padding(12.0)
                        .width(200.0)
                        .background(css::WHITE)
                        .border(1.0)
                })
        };
        let overview = Stack::new()
            .children((
                kpi_card("Revenue", 3),
                kpi_card("Orders", 1),
                kpi_card("Customers", 2),
                kpi_card("Refunds", 1),
            ))
            .style(move |s| {
                s.gap(12.0)
                    .padding(12.0)
                    .apply_if(page.get() != Page::Overview, |s| s.hide())
            });
        let overview_id = overview.view_id();

        let shown_orders = orders.clone();
        let rows_for_view = row_ids.clone();
        let list = Stack::new()
            .keyed_children(
                move || {
                    let query = search.get();
                    let filter = filter.get();
                    let mut shown: Vec<Order> = shown_orders
                        .iter()
                        .filter(|o| query.is_empty() || o.customer.contains(query.as_str()))
                        .filter(|o| match filter {
                            Filter::All => true,
                            Filter::Open => !o.done.get(),
                            Filter::Done => o.done.get(),
                        })
                        .cloned()
                        .collect();
                    shown.sort_by_key(|o| (o.amount, o.id));
                    if !ascending.get() {
                        shown.reverse();
                    }
                    shown
                },
                |order| order.id,
                move |order| order_row(order, &rows_for_view),
            )
            .style(|s| s.flex_col().width_full());
        let list_id = list.view_id();
        let orders_page = Scroll::new(list).style(move |s| {
            s.flex_grow(1.0)
                .width_full()
                .apply_if(page.get() != Page::Orders, |s| s.hide())
        });

        let messages = Scroll::new(
            Stack::new()
                .children(
                    (0..rows)
                        .map(|i| Label::new(message(i)).style(|s| s.padding(6.0).width_full())),
                )
                .style(|s| s.flex_col().width(600.0)),
        )
        .style(move |s| {
            s.flex_grow(1.0)
                .apply_if(page.get() != Page::Messages, |s| s.hide())
        });
        let messages_id = messages.view_id();

        let main = Stack::new()
            .children((topbar, overview, orders_page, messages))
            .style(|s| s.flex_col().flex_grow(1.0).height_full());
        let view = Stack::new()
            .children((sidebar, main))
            .style(|s| s.size_full());

        let mut harness = HeadlessHarness::new_with_size(root, view, WINDOW.0, WINDOW.1);
        harness.set_painting(false);
        harness.rebuild();
        Dashboard {
            harness,
            rows,
            page,
            search,
            filter,
            ascending,
            menu_open,
            kpi,
            orders,
            row_ids,
            nav: nav_ids,
            search_box: search_box_id,
            sort_button: sort_button_id,
            filter_buttons: filter_ids,
            menu_button: menu_button_id,
            menu: menu_id,
            list: list_id,
            overview: overview_id,
            messages: messages_id,
        }
    }

    /// The orders the list shows, top to bottom.
    pub fn shown_order_ids(&self) -> Vec<usize> {
        let rows = self.row_ids.borrow();
        let by_row: HashMap<ViewId, usize> = rows.iter().map(|(&id, r)| (r.row, id)).collect();
        self.list
            .children()
            .into_iter()
            .filter_map(|row| by_row.get(&row).copied())
            .collect()
    }

    pub fn row(&self, order: usize) -> RowIds {
        self.row_ids.borrow()[&order]
    }

    fn click_view(&mut self, id: ViewId) {
        let at = id.visual_rect().center();
        self.harness.click(at.x, at.y);
        self.harness.rebuild();
    }

    pub fn hover_row(&mut self) {
        let first = self.shown_order_ids()[2];
        let at = self.row(first).row.visual_rect().center();
        self.harness.pointer_move(at.x, at.y);
        self.harness.rebuild();
    }

    pub fn hover_nav(&mut self) {
        let at = self.nav[2].visual_rect().center();
        self.harness.pointer_move(at.x, at.y);
        self.harness.rebuild();
    }

    pub fn toggle(&mut self) {
        let first = self.shown_order_ids()[0];
        self.click_view(self.row(first).toggle);
    }

    pub fn filter_done(&mut self) {
        self.click_view(self.filter_buttons[2]);
    }

    pub fn sort(&mut self) {
        self.click_view(self.sort_button);
    }

    pub fn open_menu(&mut self) {
        self.click_view(self.menu_button);
    }

    /// Focuses the search box. Not part of a measured interaction.
    pub fn focus_search(&mut self) {
        self.click_view(self.search_box);
    }

    /// Types one character into the focused search box.
    pub fn type_char(&mut self) {
        let key = |state| {
            Event::Key(
                KeyboardEvent {
                    key: Key::Character("a".into()),
                    code: Code::KeyA,
                    modifiers: Modifiers::default(),
                    location: Location::Standard,
                    is_composing: false,
                    repeat: false,
                    state,
                }
                .into(),
            )
        };
        self.harness.dispatch_event(key(KeyState::Down));
        self.harness.dispatch_event(key(KeyState::Up));
        self.harness.rebuild();
    }

    pub fn search_hide(&mut self) {
        self.search.set("no customer has this name".to_string());
        self.harness.rebuild();
    }

    pub fn search_restore(&mut self) {
        self.search.set(String::new());
        self.harness.rebuild();
    }

    /// Turns the wheel and lets the first frame of its glide pass, so that the next one,
    /// [`Self::glide_frame`], moves the list about as far as [`Self::scroll`] does.
    pub fn begin_glide(&mut self) {
        let at = self.list.visual_rect().center();
        let lines = ScrollDelta::LineDelta(0.0, -9.5);
        let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
        let y = at.y.min(WINDOW.1 / 2.0);
        self.harness.wheel(at.x, y, lines, phase, source);
        self.harness.advance_clock(Duration::from_nanos(1));
    }

    pub fn glide_frame(&mut self) {
        self.harness.advance_clock(FRAME);
    }

    pub fn scroll(&mut self) {
        let at = self.list.visual_rect().center();
        self.harness
            .scroll_down(at.x, at.y.min(WINDOW.1 / 2.0), ROW_HEIGHT * 3.0);
        self.harness.rebuild();
    }

    pub fn page_overview(&mut self) {
        self.click_view(self.nav[0]);
    }

    pub fn page_messages(&mut self) {
        self.click_view(self.nav[2]);
    }

    pub fn relayout_noop(&mut self) {
        self.list.request_layout();
        self.harness.rebuild();
    }

    pub fn relayout_leaf(&mut self) {
        let first = self.shown_order_ids()[0];
        self.orders[first]
            .note
            .set(format!("order {first}, checked"));
        self.harness.rebuild();
    }

    pub fn relayout_row(&mut self) {
        let first = self.shown_order_ids()[0];
        self.orders[first]
            .progress
            .update(|p| *p = (*p + 50.0) % 101.0);
        self.harness.rebuild();
    }

    pub fn relayout_kpi(&mut self) {
        self.kpi.update(|k| *k += 1_000_000);
        self.harness.rebuild();
    }
}

fn order_row(order: Order, rows: &Rc<RefCell<HashMap<usize, RowIds>>>) -> impl IntoView + use<> {
    let Order {
        id,
        customer,
        amount,
        progress,
        done,
        note,
    } = order;
    let toggle = Checkbox::new_rw(done).style(|s| s.margin_right(8.0));
    let toggle_id = toggle.view_id();
    let note_label = Label::new(move || note.get()).style(|s| s.width(140.0));
    let note_id = note_label.view_id();
    let bar = Empty::new().style(move |s| {
        s.height_full()
            .width(progress.get().pct())
            .background(if done.get() {
                css::SEA_GREEN
            } else {
                css::STEEL_BLUE
            })
    });
    let bar_id = bar.view_id();
    let row = Stack::new()
        .children((
            toggle,
            Label::new(format!("#{id}")).style(|s| s.width(60.0)),
            Label::new(customer).style(|s| s.width(160.0)),
            Label::new(format!("${amount}")).style(|s| s.width(80.0)),
            note_label,
            Stack::new()
                .children(bar)
                .style(|s| s.width(120.0).height(8.0).background(css::GAINSBORO)),
        ))
        .style(|s| {
            s.items_center()
                .height(ROW_HEIGHT)
                .padding_horiz(8.0)
                .hover(|s| s.background(css::ALICE_BLUE))
        });
    rows.borrow_mut().insert(
        id,
        RowIds {
            row: row.view_id(),
            toggle: toggle_id,
            note: note_id,
            bar: bar_id,
        },
    );
    row
}

/// A list whose rows each hold a badge placed against a farther containing block, under a fixed
/// toolbar, with a sticky header for each section of rows.
pub struct Positioning {
    pub harness: HeadlessHarness,
    pub rows: usize,
    pub wrappers_static: RwSignal<bool>,
    pub labels: Vec<RwSignal<String>>,
    pub scroll: ViewId,
    pub rows_ids: Vec<ViewId>,
    pub badges: Vec<ViewId>,
    pub headers: Vec<ViewId>,
    pub toolbar: ViewId,
}

/// Rows per sticky section in [`Positioning`].
pub const SECTION_ROWS: usize = 10;

impl Positioning {
    pub fn new(rows: usize) -> Self {
        let root = TestRoot::new();
        let wrappers_static = RwSignal::new(true);
        let labels: Vec<_> = (0..rows)
            .map(|i| RwSignal::new(format!("item {i}")))
            .collect();
        let mut rows_ids = Vec::new();
        let mut badges = Vec::new();
        let mut headers = Vec::new();
        let mut sections = Vec::new();
        for section in 0..rows.div_ceil(SECTION_ROWS) {
            let header = Label::new(format!("Section {section}")).style(|s| {
                s.position(Position::Sticky)
                    .inset_top(0.0)
                    .height(24.0)
                    .width_full()
                    .background(css::LIGHT_STEEL_BLUE)
                    .flex_shrink(0.0)
            });
            headers.push(header.view_id());
            let mut items: Vec<Box<dyn View>> = vec![header.into_any()];
            let end = ((section + 1) * SECTION_ROWS).min(rows);
            for &text in &labels[section * SECTION_ROWS..end] {
                let badge = Label::new("new").style(|s| {
                    s.absolute()
                        .inset_right(4.0)
                        .inset_top(4.0)
                        .padding_horiz(4.0)
                        .background(css::ORANGE)
                });
                badges.push(badge.view_id());
                let wrapper = Stack::new()
                    .children((Label::new(move || text.get()), badge))
                    .style(move |s| {
                        s.position(if wrappers_static.get() {
                            Position::Static
                        } else {
                            Position::Relative
                        })
                        .padding(4.0)
                        .width(200.0)
                    });
                let row = Stack::new().children((wrapper,)).style(|s| {
                    s.height(ROW_HEIGHT)
                        .width_full()
                        .flex_shrink(0.0)
                        .items_center()
                });
                rows_ids.push(row.view_id());
                items.push(row.into_any());
            }
            sections.push(
                Stack::new()
                    .children(items)
                    .style(|s| s.flex_col().width_full().flex_shrink(0.0))
                    .into_any(),
            );
        }
        let list = Stack::new()
            .children(sections)
            .style(|s| s.flex_col().width_full());
        let scroll = Scroll::new(list).style(|s| s.size_full().position(Position::Relative));
        let scroll_id = scroll.view_id();
        let toolbar = Stack::new().children((Label::new("Toolbar"),)).style(|s| {
            s.fixed()
                .inset_left(0.0)
                .inset_bottom(0.0)
                .height(40.0)
                .width_full()
                .background(css::DARK_SLATE_GRAY)
                .color(css::WHITE)
        });
        let toolbar_id = toolbar.view_id();
        let view = Stack::new()
            .children((scroll, toolbar))
            .style(|s| s.size_full().flex_col());
        let mut harness = HeadlessHarness::new_with_size(root, view, WINDOW.0, WINDOW.1);
        harness.set_painting(false);
        harness.rebuild();
        Positioning {
            harness,
            rows,
            wrappers_static,
            labels,
            scroll: scroll_id,
            rows_ids,
            badges,
            headers,
            toolbar: toolbar_id,
        }
    }

    pub fn scroll(&mut self) {
        let at = self.scroll.visual_rect().center();
        self.harness.scroll_down(at.x, at.y, ROW_HEIGHT * 3.0);
        self.harness.rebuild();
    }

    pub fn relayout_row(&mut self) {
        self.labels[0].update(|l| l.push_str(" and a longer label"));
        self.harness.rebuild();
    }

    pub fn toggle_wrappers(&mut self) {
        self.wrappers_static.update(|s| *s = !*s);
        self.harness.rebuild();
    }
}

/// A line per view under `root`, depth first: its layout rect, window rect, background, text
/// colour and font size.
pub fn describe_views(root: ViewId, harness: &HeadlessHarness, out: &mut String) {
    fn rect(r: Rect) -> String {
        format!("{:.1},{:.1},{:.1},{:.1}", r.x0, r.y0, r.x1, r.y1)
    }
    let mut stack = vec![(root, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        let style = harness.computed_style(id);
        let colour =
            |c: Option<Color>| c.map(|c| format!("{:?}", c.to_rgba8())).unwrap_or_default();
        let background = match style.get(Background) {
            Some(floem::peniko::Brush::Solid(c)) => colour(Some(c)),
            Some(other) => format!("{other:?}"),
            None => String::new(),
        };
        let _ = writeln!(
            out,
            "{:depth$}{} {} | {} | {} | {}",
            "",
            rect(id.layout_rect_in_parent()),
            rect(id.visual_rect_no_clip()),
            background,
            colour(style.get(TextColor)),
            style.get(FontSize),
        );
        for child in id.children().into_iter().rev() {
            stack.push((child, depth + 1));
        }
    }
}

/// A named interaction, as the fingerprint and the quick timings run them.
pub type Step<T> = (&'static str, fn(&mut T));

/// The fingerprint's text: every view after building each scene and after each step of a fixed
/// sequence of interactions.
pub fn fingerprint_text(rows: usize) -> String {
    let mut out = String::new();
    let mut d = Dashboard::new(rows);
    let snapshot = |name: &str, d: &Dashboard, out: &mut String| {
        let _ = writeln!(out, "== dashboard {name}");
        describe_views(d.harness.root_id(), &d.harness, out);
    };
    snapshot("build", &d, &mut out);
    let steps: [Step<Dashboard>; 10] = [
        ("hover_row", Dashboard::hover_row),
        ("toggle", Dashboard::toggle),
        ("filter", Dashboard::filter_done),
        ("sort", Dashboard::sort),
        ("menu", Dashboard::open_menu),
        ("search_hide", Dashboard::search_hide),
        ("search_restore", Dashboard::search_restore),
        ("scroll", Dashboard::scroll),
        ("page_overview", Dashboard::page_overview),
        ("page_messages", Dashboard::page_messages),
    ];
    for (name, step) in steps {
        step(&mut d);
        snapshot(name, &d, &mut out);
    }
    let mut p = Positioning::new(rows);
    let snapshot = |name: &str, p: &Positioning, out: &mut String| {
        let _ = writeln!(out, "== positioning {name}");
        describe_views(p.harness.root_id(), &p.harness, out);
    };
    snapshot("build", &p, &mut out);
    let steps: [Step<Positioning>; 3] = [
        ("scroll", Positioning::scroll),
        ("relayout_row", Positioning::relayout_row),
        ("toggle_wrappers", Positioning::toggle_wrappers),
    ];
    for (name, step) in steps {
        step(&mut p);
        snapshot(name, &p, &mut out);
    }
    out
}

/// A short hash of [`fingerprint_text`], and how many lines it hashed.
/// FNV-1a over the fingerprint text, so the hash does not change with the Rust release.
pub fn fingerprint(rows: usize) -> (u64, usize) {
    let text = fingerprint_text(rows);
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    (hash, text.lines().count())
}

/// The window position of a view's top-left corner.
pub fn origin(id: ViewId) -> Point {
    id.visual_rect_no_clip().origin()
}
