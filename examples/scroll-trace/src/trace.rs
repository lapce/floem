//! What happened while the list scrolled, and how smooth that was.

use std::fmt;

use floem::event::{ScrollPhase, ScrollSource};

/// A frame: when it was painted, in milliseconds, and the offset it showed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub at: f64,
    pub offset: f64,
}

/// A wheel event's delta as it came.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delta {
    Pixels(f64, f64),
    Lines(f64, f64),
    Pages(f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// `kind` is the event's phase and source.
    Wheel {
        at: f64,
        delta: Delta,
        kind: (ScrollPhase, ScrollSource),
    },
    Frame(Frame),
    Summary(String),
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Entry::Wheel { at, delta, kind } => {
                let (x, y, unit) = match delta {
                    Delta::Pixels(x, y) => (x, y, "pixels"),
                    Delta::Lines(x, y) => (x, y, "lines"),
                    Delta::Pages(x, y) => (x, y, "pages"),
                };
                let kind = format!("{:?} {:?}", kind.0, kind.1).to_lowercase();
                write!(f, "{at:.3} wheel {x} {y} {unit} {kind}")
            }
            Entry::Frame(Frame { at, offset }) => write!(f, "{at:.3} frame {offset}"),
            Entry::Summary(summary) => write!(f, "# {summary}"),
        }
    }
}

/// The middle of some figures, what 95 % of them are not above, and the largest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub median: f64,
    pub most: f64,
    pub longest: f64,
}

impl Spread {
    fn of(mut figures: Vec<f64>) -> Option<Self> {
        figures.sort_by(f64::total_cmp);
        let rank = |part: f64| {
            let rank = (figures.len() as f64 * part).ceil() as usize;
            figures.get(rank.saturating_sub(1)).copied()
        };
        Some(Self {
            median: rank(0.5)?,
            most: rank(0.95)?,
            longest: rank(1.0)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    /// From the first event, or the first frame if there is none, to the last frame.
    pub length: f64,
    pub events: usize,
    pub frames: usize,
    /// Between one frame and the next.
    pub gaps: Option<Spread>,
    /// The fewest and the most events since the frame before.
    pub events_in_a_frame: (usize, usize),
    /// The smallest and the largest move from one frame to the next.
    pub steps: (f64, f64),
    /// From an event to the first frame after it.
    pub delays: Option<Spread>,
}

/// Sums up one scroll from the times of its events and the frames from then on. `before` is the
/// frame that showed when it began. The scroll ends with the last frame that moved, or with the
/// one after the last event if that is later.
pub fn summarize(events: &[f64], before: Option<Frame>, frames: &[Frame]) -> Summary {
    let shown = |event: f64| frames.iter().position(|frame| frame.at >= event);
    let mut previous = before.or(frames.first().copied());
    let mut steps = Vec::new();
    for frame in frames {
        steps.push((frame.offset - previous.unwrap_or(*frame).offset).abs());
        previous = Some(*frame);
    }
    let moved = steps.iter().rposition(|step| *step > 0.0);
    let last = moved.max(events.last().and_then(|event| shown(*event)));
    let count = last.map_or(0, |last| last + 1);
    let (frames, steps) = (&frames[..count], &steps[..count]);

    let mut since = f64::NEG_INFINITY;
    let mut events_in = Vec::new();
    for frame in frames {
        let new = events.iter().filter(|at| since < **at && **at <= frame.at);
        events_in.push(new.count());
        since = frame.at;
    }
    let range = |figures: &[f64]| {
        let least = figures.iter().copied().reduce(f64::min);
        let most = figures.iter().copied().reduce(f64::max);
        (least.unwrap_or(0.0), most.unwrap_or(0.0))
    };
    let start = events.first().copied().or(frames.first().map(|f| f.at));
    let end = frames.last().map(|f| f.at).or(events.last().copied());
    let delays = events.iter().filter_map(|event| {
        let frame = frames.iter().find(|frame| frame.at >= *event)?;
        Some(frame.at - event)
    });
    Summary {
        length: end.zip(start).map_or(0.0, |(end, start)| end - start),
        events: events.len(),
        frames: frames.len(),
        gaps: Spread::of(frames.windows(2).map(|two| two[1].at - two[0].at).collect()),
        events_in_a_frame: (
            events_in.iter().copied().min().unwrap_or(0),
            events_in.iter().copied().max().unwrap_or(0),
        ),
        steps: range(steps),
        delays: Spread::of(delays.collect()),
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self { events, frames, .. } = self;
        let seconds = self.length / 1000.0;
        write!(f, "{seconds:.2} s, {events} events, {frames} frames.")?;
        if let Some(gaps) = self.gaps {
            let Spread {
                median,
                most,
                longest,
            } = gaps;
            write!(
                f,
                " Between frames {median:.1} ms, 95 % up to {most:.1}, longest {longest:.1}."
            )?;
        }
        if self.events > 0 && self.frames > 0 {
            let (fewest, most) = self.events_in_a_frame;
            write!(f, " {fewest} to {most} events in a frame.")?;
        }
        let (smallest, largest) = self.steps;
        write!(f, " Steps {smallest:.1} to {largest:.1} px.")?;
        if let Some(Spread { median, most, .. }) = self.delays {
            write!(
                f,
                " From event to frame {median:.1} ms, 95 % up to {most:.1}."
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(frames: &[(f64, f64)]) -> Vec<Frame> {
        let frame = |&(at, offset): &(f64, f64)| Frame { at, offset };
        frames.iter().map(frame).collect()
    }

    const BEFORE: Option<Frame> = Some(Frame {
        at: 0.0,
        offset: 100.0,
    });

    #[test]
    fn a_dropped_frame_is_the_longest_gap() {
        let events = [1000.0, 1008.0, 1016.0, 1024.0, 1032.0];
        let frames = frames(&[
            (1001.0, 110.0),
            (1009.0, 120.0),
            (1017.0, 130.0),
            (1033.0, 150.0),
            // The window painted once more, and nothing moved.
            (1400.0, 150.0),
        ]);
        let summary = summarize(&events, BEFORE, &frames);
        assert_eq!(
            summary,
            Summary {
                length: 33.0,
                events: 5,
                frames: 4,
                gaps: Some(Spread {
                    median: 8.0,
                    most: 16.0,
                    longest: 16.0
                }),
                events_in_a_frame: (1, 2),
                steps: (10.0, 20.0),
                delays: Some(Spread {
                    median: 1.0,
                    most: 9.0,
                    longest: 9.0
                }),
            }
        );
        assert_eq!(
            summary.to_string(),
            "0.03 s, 5 events, 4 frames. Between frames 8.0 ms, 95 % up to 16.0, longest 16.0. \
             1 to 2 events in a frame. Steps 10.0 to 20.0 px. From event to frame 1.0 ms, 95 % \
             up to 9.0."
        );
    }

    #[test]
    fn two_events_in_a_frame_and_a_frame_without_one_are_counted() {
        let frames = frames(&[(12.0, 104.0), (20.0, 106.0), (28.0, 107.0)]);
        let summary = summarize(&[10.0, 11.0, 28.0], BEFORE, &frames);
        assert_eq!(summary.events_in_a_frame, (0, 2));
        assert_eq!(summary.steps, (1.0, 4.0));
        assert_eq!(summary.delays.unwrap().longest, 2.0);
    }

    #[test]
    fn a_scroll_at_the_end_of_the_range_does_not_move() {
        // The first event moves the list to its end. The others paint nothing.
        let frames = frames(&[(12.0, 103.0)]);
        let summary = summarize(&[10.0, 30.0, 50.0], BEFORE, &frames);
        assert_eq!((summary.events, summary.frames), (3, 1));
        assert_eq!(summary.steps, (3.0, 3.0));
        assert_eq!(summary.gaps, None);
        assert_eq!(summary.delays.unwrap().longest, 2.0);

        let still = summarize(&[10.0, 30.0], BEFORE, &[]);
        assert_eq!((still.events, still.frames), (2, 0));
        assert_eq!(still.length, 20.0);
        assert_eq!(
            still.to_string(),
            "0.02 s, 2 events, 0 frames. Steps 0.0 to 0.0 px."
        );
    }

    #[test]
    fn a_motion_without_events_has_its_gaps() {
        let frames = frames(&[(8.0, 104.0), (16.0, 108.0), (24.0, 112.0)]);
        let summary = summarize(&[], BEFORE, &frames);
        assert_eq!((summary.length, summary.frames), (16.0, 3));
        assert_eq!(summary.gaps.unwrap().median, 8.0);
        assert_eq!(summary.steps, (4.0, 4.0));
        assert_eq!(summary.delays, None);
    }
}
