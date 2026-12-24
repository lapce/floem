//! Instruction counts of the dashboard's interactions under callgrind, through gungraun.
//!
//! Each benchmark's setup builds the scene and gets it to the interaction's starting state; only
//! the interaction is measured. Run with `cargo bench --bench dashboard` on Linux, with valgrind
//! and `gungraun-runner` installed (see benches/README.md).

#[cfg(target_os = "linux")]
#[path = "dashboard/mod.rs"]
mod dashboard;

#[cfg(target_os = "linux")]
mod benches {
    use std::hint::black_box;

    use gungraun::{library_benchmark, library_benchmark_group};

    use crate::dashboard::{Dashboard, Positioning};

    fn built(rows: usize) -> Dashboard {
        Dashboard::new(rows)
    }

    fn focused(rows: usize) -> Dashboard {
        let mut d = Dashboard::new(rows);
        d.focus_search();
        d
    }

    fn hidden(rows: usize) -> Dashboard {
        let mut d = Dashboard::new(rows);
        d.search_hide();
        d
    }

    fn gliding(rows: usize) -> Dashboard {
        let mut d = Dashboard::new(rows);
        d.begin_glide();
        d
    }

    fn positioned(rows: usize) -> Positioning {
        Positioning::new(rows)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn hover_row(mut d: Dashboard) -> Dashboard {
        d.hover_row();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn hover_nav(mut d: Dashboard) -> Dashboard {
        d.hover_nav();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn toggle(mut d: Dashboard) -> Dashboard {
        d.toggle();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn filter(mut d: Dashboard) -> Dashboard {
        d.filter_done();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn sort(mut d: Dashboard) -> Dashboard {
        d.sort();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn menu(mut d: Dashboard) -> Dashboard {
        d.open_menu();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = focused)]
    #[bench::rows_3000(args = (3000), setup = focused)]
    pub fn type_char(mut d: Dashboard) -> Dashboard {
        d.type_char();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn search_hide(mut d: Dashboard) -> Dashboard {
        d.search_hide();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = hidden)]
    #[bench::rows_3000(args = (3000), setup = hidden)]
    pub fn search_restore(mut d: Dashboard) -> Dashboard {
        d.search_restore();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn scroll(mut d: Dashboard) -> Dashboard {
        d.scroll();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = gliding)]
    #[bench::rows_3000(args = (3000), setup = gliding)]
    pub fn glide_frame(mut d: Dashboard) -> Dashboard {
        d.glide_frame();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn page_overview(mut d: Dashboard) -> Dashboard {
        d.page_overview();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn page_messages(mut d: Dashboard) -> Dashboard {
        d.page_messages();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn relayout_noop(mut d: Dashboard) -> Dashboard {
        d.relayout_noop();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn relayout_leaf(mut d: Dashboard) -> Dashboard {
        d.relayout_leaf();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn relayout_row(mut d: Dashboard) -> Dashboard {
        d.relayout_row();
        black_box(d)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = built)]
    #[bench::rows_3000(args = (3000), setup = built)]
    pub fn relayout_kpi(mut d: Dashboard) -> Dashboard {
        d.relayout_kpi();
        black_box(d)
    }

    library_benchmark_group!(
        name = dashboard,
        benchmarks = [
            hover_row,
            hover_nav,
            toggle,
            filter,
            sort,
            menu,
            type_char,
            search_hide,
            search_restore,
            scroll,
            glide_frame,
            page_overview,
            page_messages,
            relayout_noop,
            relayout_leaf,
            relayout_row,
            relayout_kpi
        ]
    );

    #[library_benchmark]
    #[bench::rows_300(300)]
    #[bench::rows_3000(3000)]
    pub fn positioning_build(rows: usize) -> Positioning {
        black_box(Positioning::new(rows))
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = positioned)]
    #[bench::rows_3000(args = (3000), setup = positioned)]
    pub fn positioning_scroll(mut p: Positioning) -> Positioning {
        p.scroll();
        black_box(p)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = positioned)]
    #[bench::rows_3000(args = (3000), setup = positioned)]
    pub fn positioning_relayout_row(mut p: Positioning) -> Positioning {
        p.relayout_row();
        black_box(p)
    }

    #[library_benchmark]
    #[bench::rows_300(args = (300), setup = positioned)]
    #[bench::rows_3000(args = (3000), setup = positioned)]
    pub fn positioning_toggle(mut p: Positioning) -> Positioning {
        p.toggle_wrappers();
        black_box(p)
    }

    library_benchmark_group!(
        name = positioning,
        benchmarks = [
            positioning_build,
            positioning_scroll,
            positioning_relayout_row,
            positioning_toggle
        ]
    );
}

#[cfg(target_os = "linux")]
use benches::{dashboard as dashboard_group, positioning};

#[cfg(target_os = "linux")]
gungraun::main!(library_benchmark_groups = dashboard_group, positioning);

#[cfg(not(target_os = "linux"))]
fn main() {}
