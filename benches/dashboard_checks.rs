//! Checks that each interaction the `dashboard` bench measures does what its name says.

#[path = "dashboard/mod.rs"]
mod dashboard;

use dashboard::{Dashboard, Filter, Page, Positioning, SECTION_ROWS, describe_views, origin};
use floem::ViewId;
use floem::prelude::*;
use floem::style::DisplayProp;
use floem::taffy::Display;
use serial_test::serial;

const ROWS: usize = 30;

fn shown(id: ViewId, d: &Dashboard) -> bool {
    d.harness.computed_style(id).get(DisplayProp) != Display::None
}

#[test]
#[serial]
fn hover_row_hovers_a_row() {
    let mut d = Dashboard::new(ROWS);
    let row = d.row(d.shown_order_ids()[2]).row;
    assert!(!d.harness.is_hovered(row));
    d.hover_row();
    assert!(d.harness.is_hovered(row));
}

#[test]
#[serial]
fn hover_nav_hovers_a_navigation_entry() {
    let mut d = Dashboard::new(ROWS);
    assert!(!d.harness.is_hovered(d.nav[2]));
    d.hover_nav();
    assert!(d.harness.is_hovered(d.nav[2]));
}

#[test]
#[serial]
fn toggle_flips_the_first_rows_status() {
    let mut d = Dashboard::new(ROWS);
    let first = d.shown_order_ids()[0];
    let before = d.orders[first].done.get_untracked();
    d.toggle();
    assert_eq!(d.orders[first].done.get_untracked(), !before);
}

#[test]
#[serial]
fn filter_shows_only_done_orders() {
    let mut d = Dashboard::new(ROWS);
    d.filter_done();
    assert_eq!(d.filter.get_untracked(), Filter::Done);
    let shown = d.shown_order_ids();
    let done: Vec<_> = (0..ROWS)
        .filter(|&i| d.orders[i].done.get_untracked())
        .collect();
    assert!(!shown.is_empty() && shown.len() < ROWS);
    let mut sorted = shown.clone();
    sorted.sort();
    assert_eq!(sorted, done);
}

#[test]
#[serial]
fn sort_reverses_the_order() {
    let mut d = Dashboard::new(ROWS);
    let before = d.shown_order_ids();
    d.sort();
    let mut after = d.shown_order_ids();
    after.reverse();
    assert_eq!(after, before);
}

#[test]
#[serial]
fn open_menu_shows_the_menu() {
    let mut d = Dashboard::new(ROWS);
    assert!(!shown(d.menu, &d));
    d.open_menu();
    assert!(shown(d.menu, &d));
}

#[test]
#[serial]
fn type_char_types_into_the_search_box() {
    let mut d = Dashboard::new(ROWS);
    d.focus_search();
    d.type_char();
    assert_eq!(d.search.get_untracked(), "a");
}

#[test]
#[serial]
fn search_hide_leaves_no_row_and_restore_brings_them_back() {
    let mut d = Dashboard::new(ROWS);
    d.search_hide();
    assert_eq!(d.shown_order_ids(), Vec::<usize>::new());
    d.search_restore();
    assert_eq!(d.shown_order_ids().len(), ROWS);
}

#[test]
#[serial]
fn scroll_moves_the_list() {
    let mut d = Dashboard::new(ROWS);
    let first = d.row(d.shown_order_ids()[0]).row;
    let before = origin(first).y;
    d.scroll();
    assert!(origin(first).y < before, "the first row moved up");
}

#[test]
#[serial]
fn a_frame_of_a_glide_moves_the_list_as_far_as_a_scroll_does() {
    let moved = |step: fn(&mut Dashboard), begin: fn(&mut Dashboard)| {
        // The glide needs a list longer than its way.
        let mut d = Dashboard::new(100);
        let first = d.row(d.shown_order_ids()[0]).row;
        begin(&mut d);
        let before = origin(first).y;
        step(&mut d);
        before - origin(first).y
    };
    let scrolled = moved(Dashboard::scroll, |_| {});
    let glided = moved(Dashboard::glide_frame, Dashboard::begin_glide);
    assert!((glided - scrolled).abs() <= 1.0, "{glided} {scrolled}");
}

#[test]
#[serial]
fn page_switches_show_the_other_page() {
    let mut d = Dashboard::new(ROWS);
    assert_eq!(d.page.get_untracked(), Page::Orders);
    assert!(!shown(d.overview, &d));
    d.page_overview();
    assert!(shown(d.overview, &d));
    assert!(!shown(d.messages, &d));
    d.page_messages();
    assert!(shown(d.messages, &d));
    assert!(!shown(d.overview, &d));
}

#[test]
#[serial]
fn relayout_noop_changes_nothing() {
    let mut d = Dashboard::new(ROWS);
    let mut before = String::new();
    describe_views(d.harness.root_id(), &d.harness, &mut before);
    d.relayout_noop();
    let mut after = String::new();
    describe_views(d.harness.root_id(), &d.harness, &mut after);
    assert_eq!(after, before);
}

#[test]
#[serial]
fn relayout_leaf_changes_the_first_rows_note() {
    let mut d = Dashboard::new(ROWS);
    let first = d.shown_order_ids()[0];
    let before = d.orders[first].note.get_untracked();
    d.relayout_leaf();
    assert_ne!(d.orders[first].note.get_untracked(), before);
}

#[test]
#[serial]
fn relayout_row_resizes_the_first_rows_progress_bar() {
    let mut d = Dashboard::new(ROWS);
    let bar = d.row(d.shown_order_ids()[0]).bar;
    let before = bar.layout_rect_in_parent().width();
    d.relayout_row();
    assert_ne!(bar.layout_rect_in_parent().width(), before);
}

#[test]
#[serial]
fn relayout_kpi_widens_the_kpi_values() {
    let mut d = Dashboard::new(ROWS);
    d.page_overview();
    let value = d.overview.children()[0].children()[1];
    let before = value.layout_rect_in_parent().width();
    d.relayout_kpi();
    assert!(
        value.layout_rect_in_parent().width() > before,
        "a value four digits longer is wider"
    );
}

#[test]
#[serial]
fn positioning_builds_every_row() {
    let p = Positioning::new(ROWS);
    assert_eq!(p.rows_ids.len(), ROWS);
    assert!(
        p.rows_ids
            .iter()
            .all(|r| r.layout_rect_in_parent().height() > 0.0)
    );
    assert_eq!(p.headers.len(), ROWS.div_ceil(SECTION_ROWS));
}

#[test]
#[serial]
fn positioning_scroll_leaves_a_header_stuck() {
    let mut p = Positioning::new(ROWS);
    let top = origin(p.scroll).y;
    p.scroll();
    assert_eq!(
        origin(p.headers[0]).y,
        top,
        "the first section's header sits at the top"
    );
    assert!(
        origin(p.rows_ids[0]).y < top + 24.0,
        "its rows scrolled under it"
    );
}

#[test]
#[serial]
fn positioning_relayout_row_changes_that_row() {
    let mut p = Positioning::new(ROWS);
    let label = p.rows_ids[0].children()[0].children()[0];
    let before = label.layout_rect_in_parent().width();
    p.relayout_row();
    assert!(label.layout_rect_in_parent().width() > before);
}

#[test]
#[serial]
fn positioning_toggle_moves_each_badge_from_its_row_to_its_wrapper() {
    let mut p = Positioning::new(ROWS);
    let edge = |p: &Positioning, i: usize| p.badges[i].visual_rect_no_clip().x1;
    let row_right = |p: &Positioning, i: usize| p.rows_ids[i].visual_rect_no_clip().x1;
    let wrapper_right =
        |p: &Positioning, i: usize| p.rows_ids[i].children()[0].visual_rect_no_clip().x1;
    for i in 0..ROWS {
        assert!(
            (edge(&p, i) - (row_right(&p, i) - 4.0)).abs() < 0.01,
            "badge {i} placed against its row, past its Static wrapper: right edge {}",
            edge(&p, i)
        );
    }
    p.toggle_wrappers();
    for i in 0..ROWS {
        assert!(
            (edge(&p, i) - (wrapper_right(&p, i) - 4.0)).abs() < 0.01,
            "badge {i} placed against its wrapper: right edge {}",
            edge(&p, i)
        );
    }
}
