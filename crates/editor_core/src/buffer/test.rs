use super::{Buffer, RopeText};

mod editing {
    use floem_rope::Rope;

    use super::*;
    use crate::{cursor::CursorAffinity, editor::EditType, selection::Selection};

    #[test]
    fn is_pristine() {
        let mut buffer = Buffer::new("");
        buffer.init_content(Rope::from("abc"));
        buffer.edit(
            &[(Selection::caret(0, CursorAffinity::Backward), "d")],
            EditType::InsertChars,
        );
        buffer.edit(
            &[(Selection::caret(0, CursorAffinity::Backward), "e")],
            EditType::InsertChars,
        );
        buffer.do_undo();
        buffer.do_undo();
        assert!(buffer.is_pristine());
    }
}

mod saved {
    use floem_rope::{DeltaElement, Rope, RopeDelta};

    use super::Buffer;
    use crate::{cursor::CursorAffinity, editor::EditType, selection::Selection};

    fn put(
        buffer: &mut Buffer,
        from: usize,
        to: usize,
        text: &str,
        edit_type: EditType,
    ) -> RopeDelta {
        let selection = Selection::region(from, to, CursorAffinity::Backward);
        buffer.edit([(selection, text)], edit_type).1
    }

    /// A buffer that holds "abc" as saved, then "Xabc", then "XYabc", each a step to undo.
    fn edited_twice() -> Buffer {
        let mut buffer = Buffer::new("abc");
        put(&mut buffer, 0, 0, "X", EditType::Other);
        put(&mut buffer, 1, 1, "Y", EditType::Other);
        buffer
    }

    #[test]
    fn a_new_buffer_is_as_saved() {
        assert!(Buffer::new("abc").is_pristine());
        let mut buffer = Buffer::new("");
        assert!(buffer.is_pristine());
        buffer.init_content(Rope::from("abc"));
        assert!(buffer.is_pristine());
        put(&mut buffer, 0, 0, "X", EditType::Other);
        assert!(!buffer.is_pristine());
    }

    #[test]
    fn undo_goes_back_to_the_saved_text_and_redo_leaves_it() {
        let mut buffer = edited_twice();
        assert!(!buffer.is_pristine());
        buffer.do_undo();
        assert!(!buffer.is_pristine());
        buffer.do_undo();
        assert!(buffer.is_pristine());
        buffer.do_redo();
        assert!(!buffer.is_pristine());
    }

    #[test]
    fn another_edit_after_an_undo_loses_the_saved_text() {
        let mut buffer = edited_twice();
        buffer.set_pristine();
        buffer.do_undo();
        put(&mut buffer, 0, 0, "Z", EditType::Other);
        for _ in 0..4 {
            assert!(!buffer.is_pristine(), "{buffer}");
            buffer.do_undo();
        }
        assert_eq!(buffer.to_string(), "abc");
        assert!(!buffer.is_pristine());
    }

    #[test]
    fn a_save_between_undo_and_redo_holds_for_that_text_alone() {
        let mut buffer = edited_twice();
        buffer.do_undo();
        buffer.set_pristine();
        assert!(buffer.is_pristine());
        buffer.do_redo();
        assert!(!buffer.is_pristine());
        buffer.do_undo();
        assert!(buffer.is_pristine());
        buffer.do_undo();
        assert!(!buffer.is_pristine());
        buffer.do_redo();
        assert!(buffer.is_pristine());
    }

    #[test]
    fn a_reload_is_saved_only_when_it_says_so() {
        for saves in [true, false] {
            let mut buffer = Buffer::new("one\ntwo\n");
            buffer.reload(Rope::from("one\n2\n"), saves);
            assert_eq!(buffer.is_pristine(), saves);
            buffer.do_undo();
            assert_eq!(buffer.is_pristine(), !saves);
        }
    }

    #[test]
    fn a_letter_deleted_and_typed_again_is_not_as_saved() {
        let mut buffer = Buffer::new("abc");
        put(&mut buffer, 1, 2, "", EditType::Delete);
        put(&mut buffer, 1, 1, "b", EditType::InsertChars);
        assert_eq!(buffer.to_string(), "abc");
        assert!(!buffer.is_pristine());
    }

    /// A buffer beside its letters by number, each new one with a number of its own, so that the
    /// text is as saved if and only if the numbers are.
    struct Numbered {
        buffer: Buffer,
        /// The letters at each step that undo and redo go to.
        steps: Vec<Vec<usize>>,
        step: usize,
        next: usize,
        saved: Vec<usize>,
        last: EditType,
    }

    impl Numbered {
        fn new(text: &str) -> Self {
            let letters: Vec<usize> = (0..text.len()).collect();
            Self {
                buffer: Buffer::new(text),
                steps: vec![letters.clone()],
                step: 0,
                next: text.len(),
                saved: letters,
                last: EditType::Other,
            }
        }

        fn edited(&mut self, delta: &RopeDelta, edit_type: EditType) {
            let before = &self.steps[self.step];
            let mut letters = Vec::new();
            for element in &delta.els {
                match element {
                    DeltaElement::Copy(from, to) => letters.extend(&before[*from..*to]),
                    DeltaElement::Insert(text) => {
                        letters.extend(self.next..self.next + text.len());
                        self.next += text.len();
                    }
                }
            }
            if edit_type.breaks_undo_group(self.last) {
                self.steps.truncate(self.step + 1);
                self.steps.push(letters);
                self.step += 1;
            } else {
                self.steps[self.step] = letters;
            }
            self.last = edit_type;
        }

        fn is_saved(&self) -> bool {
            self.steps[self.step] == self.saved
        }
    }

    #[test]
    fn a_buffer_edited_at_random_knows_when_it_is_as_saved() {
        let mut random = 1u64;
        let mut next = move |below: usize| {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (random >> 33) as usize % below
        };
        let mut as_saved = 0;
        for _ in 0..200 {
            let mut numbered = Numbered::new(&"ab\n".repeat(next(4)));
            for _ in 0..60 {
                let len = numbered.buffer.text.len();
                match next(10) {
                    0..=3 => {
                        let selections = (0..=next(2)).fold(Selection::new(), |mut all, _| {
                            let from = next(len + 1);
                            let to = (from + next(3)).min(len);
                            all.add_region(
                                Selection::region(from, to, CursorAffinity::Backward).regions()[0],
                            );
                            all
                        });
                        let (text, edit_type) = [
                            ("x", EditType::InsertChars),
                            ("", EditType::Delete),
                            ("y\nz", EditType::Other),
                        ][next(3)];
                        let (_, delta, _) = numbered.buffer.edit([(selections, text)], edit_type);
                        numbered.edited(&delta, edit_type);
                    }
                    4..=6 => {
                        let undone = numbered.buffer.do_undo().is_some();
                        assert_eq!(undone, numbered.step > 0);
                        if undone {
                            numbered.step -= 1;
                            numbered.last = EditType::Undo;
                        }
                    }
                    7 | 8 => {
                        if numbered.buffer.do_redo().is_some() {
                            numbered.step += 1;
                            numbered.last = EditType::Redo;
                        }
                    }
                    _ if next(3) == 0 => {
                        let text = numbered.buffer.to_string().replacen('a', "c\n", 1);
                        let (_, delta, _) = numbered.buffer.reload(Rope::from(text), false);
                        numbered.edited(&delta, EditType::Other);
                    }
                    _ => {
                        numbered.buffer.set_pristine();
                        numbered.saved.clone_from(&numbered.steps[numbered.step]);
                    }
                }
                assert_eq!(
                    numbered.buffer.text.len(),
                    numbered.steps[numbered.step].len()
                );
                assert_eq!(numbered.buffer.is_pristine(), numbered.is_saved());
                as_saved += usize::from(numbered.is_saved());

                // The answer takes no walk over the edits since the save.
                let mut without_edits = numbered.buffer.clone();
                without_edits.revs.clear();
                assert_eq!(without_edits.is_pristine(), numbered.is_saved());
            }
        }
        assert!((2_000..10_000).contains(&as_saved), "{as_saved} of 12,000");
    }
}

mod inserts {
    use floem_rope::{
        Delta,
        DeltaElement::{Copy, Insert},
        Rope,
    };

    use crate::buffer::InsertsValueIter;

    #[test]
    fn two_inserts_at_one_place_have_the_same_old_offset() {
        let insert = |text: &str| Insert(Rope::from(text));
        let delta = Delta {
            els: vec![
                insert("a"),
                Copy(0, 2),
                insert("bcd"),
                insert("ef"),
                Copy(2, 5),
                insert("g"),
            ],
            base_len: 5,
        };
        let inserts: Vec<_> = InsertsValueIter::new(&delta)
            .map(|insert| (insert.old_offset, insert.new_offset, insert.len))
            .collect();
        assert_eq!(inserts, [(0, 0, 1), (2, 3, 3), (2, 6, 2), (5, 11, 1)]);
    }
}

mod motion {
    use super::*;
    use crate::mode::Mode;

    #[test]
    fn cannot_move_in_empty_buffer() {
        let buffer = Buffer::new("");
        assert_eq!(buffer.move_word_forward(0), 0);
        assert_eq!(buffer.move_n_words_forward(0, 2), 0);

        assert_eq!(buffer.move_word_backward(0, Mode::Insert), 0);
        assert_eq!(buffer.move_n_words_backward(0, 2, Mode::Insert), 0);

        assert_eq!(buffer.move_n_wordends_forward(0, 2, false), 0);
        assert_eq!(buffer.move_n_wordends_forward(0, 2, true), 0);
    }

    #[test]
    fn on_word_boundary_in_either_direction() {
        let buffer = Buffer::new("one two three  four  ");
        //                      ->012345678901234567890<-

        // 0 count does not move.
        assert_eq!(buffer.move_n_words_forward(0, 0), 0);
        assert_eq!(buffer.move_n_words_backward(0, 0, Mode::Insert), 0);

        for offset in 0..4 {
            assert_eq!(buffer.move_word_forward(offset), 4);
            assert_eq!(buffer.move_word_backward(offset, Mode::Insert), 0);
        }

        assert_eq!(buffer.move_word_forward(4), 8);
        assert_eq!(buffer.move_word_backward(4, Mode::Insert), 0);

        let end = buffer.len() - 1;
        for offset in 0..4 {
            assert_eq!(buffer.move_n_words_forward(offset, 2), 8);
        }
        assert_eq!(buffer.move_n_words_forward(4, 2), 15);
        for offset in 0..5 {
            assert_eq!(
                buffer.move_n_words_backward(end - offset, 2, Mode::Insert),
                8
            )
        }
        assert_eq!(buffer.move_n_words_backward(end - 6, 2, Mode::Insert), 4);

        assert_eq!(buffer.move_n_words_forward(0, 2), 8);
        assert_eq!(buffer.move_n_words_forward(0, 3), 15);
        assert_eq!(buffer.move_n_words_backward(end, 2, Mode::Insert), 8);
        assert_eq!(buffer.move_n_words_backward(end, 3, Mode::Insert), 4);

        // FIXME: see #501 for possible issues in WordCursor::next_boundary()
        //
        // Trying to move beyond the buffer end.  The cursor will stay there.
        for offset in 0..end {
            assert_eq!(buffer.move_n_words_forward(offset, 100), end + 1);
        }

        // In the other direction.
        for offset in 0..end {
            assert_eq!(
                buffer.move_n_words_backward(end - offset, 100, Mode::Insert),
                0
            );
        }
    }

    mod on_word_end_forward {
        use super::*;

        #[test]
        fn non_insertion_mode() {
            // To save some keystrokes.
            fn v(buf: &Buffer, off: usize, n: usize, end: usize) {
                assert_eq!(buf.move_n_wordends_forward(off, n, false), end);
            }

            let buffer = Buffer::new("one two three  four  ");
            //                      ->012345678901234567890<-

            // 0 count does not move.
            v(&buffer, 0, 0, 0);

            for offset in 0..2 {
                v(&buffer, offset, 1, 2);
                v(&buffer, offset, 2, 6);
                v(&buffer, offset, 3, 12);
            }

            let end = buffer.len() - 1;
            // Trying to move beyond the buffer end.
            for offset in 0..end {
                v(&buffer, offset, 100, 21);
            }

            v(&buffer, 2, 1, 6);
            v(&buffer, 2, 2, 12);
            v(&buffer, 2, 3, 18);
            v(&buffer, 2, 10, 21);

            let buffer = Buffer::new("one\n\ntwo\n\n\nthree\n\n\n");
            //                      ->0123 4 5678 9 0 123456 7 8 <-

            v(&buffer, 0, 2, 7);
            v(&buffer, 0, 3, 15);
            v(&buffer, 0, 4, 19);
        }

        #[test]
        fn insertion_mode() {
            fn v(buf: &Buffer, off: usize, n: usize, end: usize) {
                assert_eq!(buf.move_n_wordends_forward(off, n, true), end);
            }

            let buffer = Buffer::new("one two three  four  ");
            //                      ->012345678901234567890<-

            // 0 count does not move.
            v(&buffer, 0, 0, 0);

            for offset in 0..2 {
                // In Mode::Insert, returns 1 pass the word end.
                v(&buffer, offset, 1, 3);
                v(&buffer, offset, 2, 7);
                v(&buffer, offset, 3, 13);
            }

            let end = buffer.len() - 1;
            // Trying to move beyond the buffer end.
            for offset in 0..end {
                v(&buffer, offset, 100, 21);
            }

            v(&buffer, 2, 1, 7);
            v(&buffer, 2, 2, 13);
            v(&buffer, 2, 3, 19);
            v(&buffer, 2, 10, 21);

            let buffer = Buffer::new("one\n\ntwo\n\n\nthree\n\n\n");
            //                      ->0123 4 5678 9 0 123456 7 8 <-

            v(&buffer, 0, 2, 8);
            v(&buffer, 0, 3, 16);
            v(&buffer, 0, 4, 19);
        }
    }
}

mod amending {
    use super::*;
    use crate::{
        cursor::CursorAffinity,
        editor::EditType::{self, InsertChars, InsertNewline, Paste},
        selection::Selection,
    };

    /// Edits, or amends with no type: `new` in place of what is from `start` to `end`.
    fn put(buffer: &mut Buffer, start: usize, end: usize, new: &str, as_a: Option<EditType>) {
        let at = Selection::region(start, end, CursorAffinity::Backward);
        match as_a {
            Some(edit_type) => buffer.edit([(at, new)], edit_type),
            None => buffer.amend([(at, new)]),
        };
    }

    /// The texts that undo goes back over, and then those that redo comes back over.
    fn undone_and_redone(buffer: &mut Buffer) -> [Vec<String>; 2] {
        let back = std::iter::from_fn(|| buffer.do_undo().map(|(text, ..)| text.to_string()));
        let mut back: Vec<_> = back.collect();
        back.push(buffer.to_string());
        let forth = std::iter::from_fn(|| buffer.do_redo().map(|(text, ..)| text.to_string()));
        let mut forth: Vec<_> = forth.collect();
        forth.push(buffer.to_string());
        [back, forth]
    }

    #[test]
    fn letters_typed_and_amended_are_one_step() {
        let mut buffer = Buffer::new("");
        for (at, typed, capital) in [(0, "a", "A"), (1, "b", "B"), (2, "c", "C")] {
            put(&mut buffer, at, at, typed, Some(InsertChars));
            put(&mut buffer, at, at + 1, capital, None);
        }
        assert_eq!(
            undone_and_redone(&mut buffer),
            [vec!["ABC", ""], vec!["", "ABC"]]
        );
    }

    #[test]
    fn an_amendment_joins_the_last_step_alone() {
        let mut buffer = Buffer::new("");
        put(&mut buffer, 0, 0, "one", Some(Paste));
        put(&mut buffer, 3, 3, "\n", Some(InsertNewline));
        put(&mut buffer, 0, 4, "ONE", None);
        assert_eq!(
            undone_and_redone(&mut buffer),
            [vec!["ONE", "one", ""], vec!["", "one", "ONE"]]
        );
    }

    #[test]
    fn an_amendment_is_a_step_of_its_own_with_no_step_to_join() {
        let mut buffer = Buffer::new("one");
        put(&mut buffer, 0, 3, "ONE", None);
        assert_eq!(
            undone_and_redone(&mut buffer),
            [["ONE", "one"], ["one", "ONE"]],
            "nothing to undo"
        );

        put(&mut buffer, 3, 3, "!", None);
        assert_eq!(
            undone_and_redone(&mut buffer)[0],
            ["ONE!", "ONE", "one"],
            "after a redo"
        );

        let mut buffer = Buffer::new("");
        put(&mut buffer, 0, 0, "a", Some(Paste));
        put(&mut buffer, 1, 1, "b", Some(Paste));
        buffer.do_undo();
        put(&mut buffer, 1, 1, "c", None);
        assert_eq!(
            undone_and_redone(&mut buffer),
            [["ac", "a", ""], ["", "a", "ac"]],
            "after an undo"
        );
        buffer.do_undo();
        buffer.reset_edit_type();
        put(&mut buffer, 1, 1, "d", None);
        assert_eq!(
            undone_and_redone(&mut buffer)[0],
            ["ad", "a", ""],
            "after an undo and a move of the caret"
        );
    }

    #[test]
    fn letters_typed_after_an_amendment_of_its_own_are_another_step() {
        let mut buffer = Buffer::new("one");
        put(&mut buffer, 0, 3, "ONE", None);
        put(&mut buffer, 3, 3, "a", Some(InsertChars));
        put(&mut buffer, 4, 4, "b", Some(InsertChars));
        assert_eq!(undone_and_redone(&mut buffer)[0], ["ONEab", "ONE", "one"]);
    }
}
