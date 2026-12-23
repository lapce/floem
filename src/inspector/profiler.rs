use super::header;
use crate::app::{AppUpdateEvent, add_app_update_event};
use crate::event::{EventPropagation, PointerScrollEventExt, listener};
use crate::style::CustomStylable;
use crate::theme::StyleThemeExt;
use crate::unit::UnitExt;
use crate::view::IntoView;
use crate::view::ParentView;
use crate::views::Empty;
use crate::views::resizable::Resizable;
use crate::views::{
    Button, Clip, Decorators, Label, RowClass, RowList, RowListClass, Scroll, Stack,
};
use floem_reactive::{RwSignal, Scope, SignalGet, SignalUpdate};
use std::fmt::Display;
use std::mem;
use std::rc::Rc;
use taffy::AlignItems;
use taffy::style::FlexDirection;
use winit::window::WindowId;

use crate::platform::{Duration, Instant};

#[derive(Clone)]
pub struct ProfileEvent {
    pub start: Instant,
    pub end: Instant,
    pub name: &'static str,
}

#[derive(Default)]
pub struct ProfileFrame {
    pub events: Vec<ProfileEvent>,
}

#[derive(Default)]
pub struct Profile {
    pub current: ProfileFrame,
    frames: Vec<ProfileFrame>,
}

impl Profile {
    pub fn next_frame(&mut self) {
        self.frames.push(mem::take(&mut self.current));
    }
}

struct ProfileFrameData {
    start: Option<Instant>,
    duration: Duration,
    sum: Duration,
    events: Vec<ProfileEvent>,
}

fn info(name: impl Display, value: String) -> impl IntoView {
    info_row(name.to_string(), Label::new(value))
}

fn info_row(name: String, view: impl IntoView + 'static) -> impl IntoView {
    Stack::new()
        .children((
            Stack::new()
                .children(Label::new(name).style(|s| {
                    s.margin_right(5.0)
                        .with_theme(|s, t| s.color(t.text_muted()))
                }))
                .style(|s| s.min_width(80.0).flex_direction(FlexDirection::RowReverse)),
            view,
        ))
        .style(|s| {
            s.padding(5.0)
                .with_theme(|s, t| s.hover(|s| s.background(t.bg_elevated())))
        })
}

fn profile_view(profile: &Rc<Profile>) -> impl IntoView {
    let mut frames: Vec<_> = profile
        .frames
        .iter()
        .map(|frame| {
            let start = frame.events.first().map(|event| event.start);
            let end = frame.events.last().map(|event| event.end);
            let sum = frame
                .events
                .iter()
                .map(|event| event.end.saturating_duration_since(event.start))
                .sum();
            let duration = start
                .and_then(|start| end.map(|end| end.saturating_duration_since(start)))
                .unwrap_or_default();
            Rc::new(ProfileFrameData {
                start,
                duration,
                sum,
                events: frame.events.clone(),
            })
        })
        .collect();
    frames.sort_by_key(|frame| std::cmp::Reverse(frame.sum));
    let frames: Rc<[_]> = frames.into();

    let selected = RwSignal::new((!frames.is_empty()).then_some(0));

    let zoom = RwSignal::new(1.0);

    let frame_views: Vec<_> = frames
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, frame)| {
            let frame = frame.clone();
            Stack::horizontal()
                .children((
                    Label::new(format!("Frame #{i}")).style(|s| s.flex_grow(1.0_f32)),
                    Label::new(format!("{:.4} ms", frame.sum.as_secs_f64() * 1000.0))
                        .style(|s| s.margin_right(16)),
                ))
                .style(move |s| s.selectable(false).padding(5.0))
                .class(RowClass)
        })
        .collect();

    let hovered_event: RwSignal<Option<ProfileEvent>> = RwSignal::new(None);

    let event_tooltip = Stack::new()
        .stateful_children(
            move || hovered_event.get(),
            move |hovered_event| {
                if let Some(event) = hovered_event {
                    let len = event
                        .end
                        .saturating_duration_since(event.start)
                        .as_secs_f64();
                    Stack::vertical()
                        .children((
                            info("Name", event.name.to_string()).style(|s| s.width_full()),
                            info("Time", format!("{:.4} ms", len * 1000.0))
                                .style(|s| s.width_full()),
                        ))
                        .style(|s| s.width_full())
                        .into_any()
                } else {
                    Label::new("No hovered event")
                        .style(|s| s.padding(5.0).width_full())
                        .into_any()
                }
            },
        )
        .style(|s| s.width_full());

    let all_frames = frames;
    let frames = Stack::vertical()
        .children((
            header("Frames"),
            Scroll::new(
                RowList::new(frame_views, selected, |_| {})
                    .class(RowListClass)
                    .style(|s| s.width_full()),
            )
            .style(|s| {
                s.flex_basis(0)
                    .min_height(0)
                    .flex_grow(1.0_f32)
                    .with_theme(|s, t| s.background(t.bg_base()))
            }),
            header("Event").style(|s| {
                s.border_top(1)
                    .with_theme(|s, t| s.border_top_color(t.border()).color(t.primary()))
            }),
            event_tooltip,
        ))
        .style(|s| s.min_width(230.0).flex_grow(1.0_f32));

    let timeline = Stack::new()
        .stateful_children(
            move || selected.get().and_then(|row| all_frames.get(row)).cloned(),
            move |selected_frame| {
                if let Some(frame) = selected_frame {
                    let list = frame.events.iter().map(|event| {
                        let len = event
                            .end
                            .saturating_duration_since(event.start)
                            .as_secs_f64();
                        let left = event
                            .start
                            .saturating_duration_since(frame.start.unwrap())
                            .as_secs_f64()
                            / frame.duration.as_secs_f64();
                        let width = len / frame.duration.as_secs_f64();
                        let event_ = event.clone();
                        Clip::new()
                            .children(
                                Label::new(format!("{} ({:.4} ms)", event.name, len * 1000.0))
                                    .style(|s| {
                                        s.selectable(false)
                                            .padding(5.0)
                                            .text_clip()
                                            .align_self(AlignItems::CENTER)
                                    }),
                            )
                            .style(move |s| {
                                s.min_width(0)
                                    .min_height(50.pt())
                                    .width((width * 100.0).pct())
                                    .absolute()
                                    .inset_left((left * 100.0).pct())
                                    .border(0.5)
                                    .border_radius(2.)
                                    .text_clip()
                                    .with_theme(|s, t| {
                                        s.border_color(t.border())
                                            .background(t.primary_muted())
                                            .hover(|s| {
                                                s.background(t.map(|t| t.primary().with_alpha(0.5)))
                                            })
                                    })
                            })
                            .on_event_cont(listener::PointerEnter, move |_, _| {
                                hovered_event.set(Some(event_.clone()))
                            })
                    });
                    Scroll::new(
                        Stack::vertical()
                            .children(list.collect::<Vec<_>>())
                            .style(move |s| s.min_width((zoom.get() * 100.0).pct()).height_full()),
                    )
                    .custom_style(|s| s.vertical_bar_inset(5.).show_bars_when_idle(false))
                    .style(|s| {
                        s.height_full()
                            .min_width(0)
                            .flex_basis(0)
                            .flex_grow(1.0_f32)
                    })
                    .on_event(listener::PointerWheel, move |_cx, se| {
                        let delta = se.resolve_to_points(None, None);
                        zoom.set(zoom.get() * (1.0 - delta.y / 400.0));
                        EventPropagation::Stop
                    })
                    .into_any()
                } else {
                    Label::new("No selected frame")
                        .style(|s| s.padding(5.0))
                        .into_any()
                }
            },
        )
        .style(|s| {
            s.width_full()
                .min_height(0)
                .flex_basis(0)
                .flex_grow(1.0_f32)
                .with_theme(|s, t| s.background(t.bg_base()))
        });

    let timeline = Stack::vertical()
        .children((header("Timeline"), timeline))
        .style(|s| s.min_width(0).flex_basis(0).flex_grow(1.0_f32));

    Resizable::new()
        .children((frames, timeline))
        .style(|s| s.height_full().width_full().max_width_full())
}

thread_local! {
    pub(crate) static PROFILE: RwSignal<Option<Rc<Profile>>> = {
        Scope::new().create_rw_signal(None)
    };
}

pub fn profiler(window_id: WindowId) -> impl IntoView {
    let profiling = RwSignal::new(false);
    let profile = PROFILE.with(|c| *c);

    let button = Stack::horizontal()
        .children((
            Button::new()
                .children(Label::new(move || {
                    if profiling.get() {
                        "Stop Profiling"
                    } else {
                        "Start Profiling"
                    }
                }))
                .on_click(move |_| {
                    add_app_update_event(AppUpdateEvent::ProfileWindow {
                        window_id,
                        end_profile: if profiling.get() {
                            Some(profile.write_only())
                        } else {
                            None
                        },
                    });
                    profiling.set(!profiling.get());
                })
                .style(|s| s.margin(5.0)),
            Label::new(move || if profiling.get() { "Profiling..." } else { "" }),
        ))
        .style(|s| s.items_center());

    let separator = Empty::new().style(move |s| {
        s.width_full()
            .min_height(1.0)
            .with_theme(|s, t| s.background(t.border()))
    });

    let lower = Stack::new()
        .stateful_children(
            move || profile.get(),
            move |profile| {
                if let Some(profile) = profile {
                    profile_view(&profile).into_any()
                } else {
                    Label::new("No profile")
                        .style(|s| s.padding(5.0))
                        .into_any()
                }
            },
        )
        .style(|s| {
            s.width_full()
                .min_height(0)
                .flex_basis(0)
                .flex_grow(1.0_f32)
        });

    // FIXME: This needs an extra `container` or the `Stack::vertical` ends up horizontal.
    Stack::new()
        .children(
            Stack::vertical()
                .children((button, separator, lower))
                .style(|s| s.size_full()),
        )
        .style(|s| s.size_full())
        .on_event_cont(listener::WindowClosed, move |_, _| {
            if profiling.get() {
                add_app_update_event(AppUpdateEvent::ProfileWindow {
                    window_id,
                    end_profile: Some(profile.write_only()),
                });
            }
        })
}
