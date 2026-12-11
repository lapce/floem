use std::path::PathBuf;

use dpi::PhysicalPosition;
use winit::{data_transfer::DataTransferId, event_loop::DndAction};

/// What a winit drag event asks of the event loop and of the window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FileDragStep {
    /// Set the valid drop actions for the transfer; an empty list rejects the drag.
    ValidActions(DataTransferId, Vec<DndAction>),
    /// Request the transfer's URI list.
    FetchUriList(DataTransferId),
    Enter {
        paths: Vec<PathBuf>,
        position: PhysicalPosition<f64>,
    },
    Move(PhysicalPosition<f64>),
    Leave,
    Drop {
        paths: Vec<PathBuf>,
        position: PhysicalPosition<f64>,
    },
}

/// Turns winit's drag events and data arrivals into floem's file drag sequence.
#[derive(Debug, Default)]
pub(crate) struct FileDrag {}

impl FileDrag {
    pub(crate) fn entered(
        &mut self,
        id: DataTransferId,
        position: Option<PhysicalPosition<f64>>,
        offers_uri_list: bool,
    ) -> Vec<FileDragStep> {
        let _ = (id, position, offers_uri_list);
        Vec::new()
    }

    pub(crate) fn moved(
        &mut self,
        id: DataTransferId,
        position: PhysicalPosition<f64>,
    ) -> Vec<FileDragStep> {
        let _ = (id, position);
        Vec::new()
    }

    pub(crate) fn dropped(&mut self, id: DataTransferId) -> Vec<FileDragStep> {
        let _ = id;
        Vec::new()
    }

    pub(crate) fn left(&mut self, id: DataTransferId) -> Vec<FileDragStep> {
        let _ = id;
        Vec::new()
    }

    pub(crate) fn uris_received(
        &mut self,
        id: DataTransferId,
        uris: &[String],
    ) -> Vec<FileDragStep> {
        let _ = (id, uris);
        Vec::new()
    }
}

/// The local path a `file:` URI names (RFC 8089), or `None` for any other URI.
pub(crate) fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let _ = uri;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: DataTransferId = DataTransferId::from_raw(7);
    const OTHER: DataTransferId = DataTransferId::from_raw(8);

    fn pos(x: f64, y: f64) -> PhysicalPosition<f64> {
        PhysicalPosition::new(x, y)
    }

    fn accept() -> FileDragStep {
        FileDragStep::ValidActions(ID, vec![DndAction::Copy])
    }

    fn reject() -> FileDragStep {
        FileDragStep::ValidActions(ID, vec![])
    }

    #[cfg(unix)]
    fn file_uris() -> (Vec<String>, Vec<PathBuf>) {
        (
            vec!["file:///tmp/a.txt".into(), "file:///tmp/b.txt".into()],
            vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()],
        )
    }

    #[cfg(windows)]
    fn file_uris() -> (Vec<String>, Vec<PathBuf>) {
        (
            vec!["file:///C:/a.txt".into(), "file:///C:/b.txt".into()],
            vec![r"C:\a.txt".into(), r"C:\b.txt".into()],
        )
    }

    #[test]
    fn enter_with_a_position_then_paths_move_and_drop() {
        let (uris, paths) = file_uris();
        let mut drag = FileDrag::default();
        assert_eq!(
            drag.entered(ID, Some(pos(1.0, 2.0)), true),
            vec![accept(), FileDragStep::FetchUriList(ID)],
            "entered: accept and request the URI list"
        );
        assert_eq!(
            drag.uris_received(ID, &uris),
            vec![FileDragStep::Enter {
                paths: paths.clone(),
                position: pos(1.0, 2.0)
            }],
            "paths arrive: Enter at the entered position"
        );
        assert_eq!(
            drag.moved(ID, pos(3.0, 4.0)),
            vec![FileDragStep::Move(pos(3.0, 4.0))]
        );
        assert_eq!(
            drag.dropped(ID),
            vec![FileDragStep::Drop {
                paths,
                position: pos(3.0, 4.0)
            }],
            "Drop at the last move's position"
        );
        assert_eq!(
            drag.left(ID),
            vec![],
            "a leave after the drop fires nothing"
        );
    }

    #[test]
    fn enter_without_a_position_fires_at_the_latest_move() {
        let (uris, paths) = file_uris();
        let mut drag = FileDrag::default();
        assert_eq!(
            drag.entered(ID, None, true),
            vec![accept(), FileDragStep::FetchUriList(ID)]
        );
        assert_eq!(
            drag.moved(ID, pos(5.0, 6.0)),
            vec![],
            "a move before the paths only updates the position"
        );
        assert_eq!(
            drag.uris_received(ID, &uris),
            vec![FileDragStep::Enter {
                paths,
                position: pos(5.0, 6.0)
            }]
        );
    }

    #[test]
    fn a_drop_before_the_paths_fires_enter_then_drop_on_arrival() {
        let (uris, paths) = file_uris();
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        assert_eq!(drag.moved(ID, pos(2.0, 2.0)), vec![]);
        assert_eq!(drag.dropped(ID), vec![], "no paths yet: nothing fires");
        assert_eq!(
            drag.uris_received(ID, &uris),
            vec![
                FileDragStep::Enter {
                    paths: paths.clone(),
                    position: pos(2.0, 2.0)
                },
                FileDragStep::Drop {
                    paths,
                    position: pos(2.0, 2.0)
                },
            ]
        );
        assert_eq!(
            drag.uris_received(ID, &file_uris().0),
            vec![],
            "the drag is over after the drop"
        );
    }

    #[test]
    fn a_leave_before_the_paths_fires_nothing_and_ignores_a_late_arrival() {
        let (uris, _) = file_uris();
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        assert_eq!(drag.left(ID), vec![]);
        assert_eq!(drag.uris_received(ID, &uris), vec![]);
    }

    #[test]
    fn a_leave_after_enter_fires_leave() {
        let (uris, _) = file_uris();
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        drag.uris_received(ID, &uris);
        assert_eq!(drag.left(ID), vec![FileDragStep::Leave]);
        assert_eq!(drag.moved(ID, pos(2.0, 2.0)), vec![], "the drag has ended");
    }

    #[test]
    fn a_transfer_without_a_uri_list_is_rejected_and_fires_nothing() {
        let mut drag = FileDrag::default();
        assert_eq!(drag.entered(ID, Some(pos(1.0, 1.0)), false), vec![reject()]);
        assert_eq!(drag.moved(ID, pos(2.0, 2.0)), vec![]);
        assert_eq!(drag.dropped(ID), vec![]);
        assert_eq!(drag.left(ID), vec![]);
    }

    #[test]
    fn a_uri_list_without_file_paths_is_rejected_on_arrival() {
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        assert_eq!(
            drag.uris_received(ID, &["https://example.com/a".into()]),
            vec![reject()]
        );
        assert_eq!(drag.moved(ID, pos(2.0, 2.0)), vec![]);
        assert_eq!(drag.dropped(ID), vec![]);
    }

    #[test]
    fn a_uri_list_without_file_paths_after_the_drop_fires_nothing() {
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        drag.dropped(ID);
        assert_eq!(
            drag.uris_received(ID, &["https://example.com/a".into()]),
            vec![]
        );
    }

    #[test]
    fn a_non_file_uri_is_dropped_from_a_mixed_list() {
        let (mut uris, paths) = file_uris();
        uris.insert(1, "https://example.com/a".into());
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        assert_eq!(
            drag.uris_received(ID, &uris),
            vec![FileDragStep::Enter {
                paths,
                position: pos(1.0, 1.0)
            }]
        );
    }

    #[test]
    fn events_for_another_transfer_are_ignored() {
        let (uris, _) = file_uris();
        let mut drag = FileDrag::default();
        drag.entered(ID, Some(pos(1.0, 1.0)), true);
        assert_eq!(drag.uris_received(OTHER, &uris), vec![]);
        assert_eq!(drag.moved(OTHER, pos(2.0, 2.0)), vec![]);
        assert_eq!(drag.dropped(OTHER), vec![]);
        assert_eq!(drag.left(OTHER), vec![]);
        assert_eq!(
            drag.uris_received(ID, &uris).len(),
            1,
            "the drag in progress is unaffected"
        );
    }

    #[test]
    fn non_file_uris_name_no_path() {
        for uri in [
            "https://example.com/path/to/file",
            "mailto:someone@example.com",
            "",
            "/path/to/file",
        ] {
            assert_eq!(file_uri_to_path(uri), None, "{uri:?}");
        }
    }

    // RFC 8089 Appendix B and E.2.
    #[cfg(unix)]
    #[test]
    fn file_uris_name_local_paths() {
        for (uri, path) in [
            ("file:///path/to/file", "/path/to/file"),
            ("file:/path/to/file", "/path/to/file"),
            ("file://localhost/path/to/file", "/path/to/file"),
            ("FILE:///path/to/file", "/path/to/file"),
            ("file:///home/me/My%20File.txt", "/home/me/My File.txt"),
            ("file:///tmp/%E4%BD%A0%E5%A5%BD", "/tmp/你好"),
        ] {
            assert_eq!(file_uri_to_path(uri), Some(PathBuf::from(path)), "{uri:?}");
        }
        assert_eq!(
            file_uri_to_path("file://host.example.com/path/to/file"),
            None,
            "a remote host names no local path"
        );
    }

    #[cfg(windows)]
    #[test]
    fn file_uris_name_windows_paths() {
        for (uri, path) in [
            ("file:///c:/path/to/file", r"c:\path\to\file"),
            ("file:/c:/path/to/file", r"c:\path\to\file"),
            ("file:c:/path/to/file", r"c:\path\to\file"),
            ("file://localhost/c:/path/to/file", r"c:\path\to\file"),
            ("file:///C:/My%20Files/a.txt", r"C:\My Files\a.txt"),
            (
                "file://host.example.com/path/to/file",
                r"\\host.example.com\path\to\file",
            ),
        ] {
            assert_eq!(file_uri_to_path(uri), Some(PathBuf::from(path)), "{uri:?}");
        }
    }
}
