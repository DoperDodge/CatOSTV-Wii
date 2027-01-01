//! Where the lists on CatosTV's pages are scrolled to.
//!
//! The arrows move the selection, and a list goes along so that the selection
//! gets to its place: with five apps in view, the sixth one comes in as the
//! last of them. Under a hand or a mouse a list must not do that. What they
//! pick would go off to its place, and something else would be under them. So
//! it stays as it is then, unless what they pick is only partly in view, and
//! the arrows go on from there. Whoever takes a list along moves the list.

/// What moved the selection last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum By {
    /// The arrows of a remote or a keyboard, or CatosTV itself.
    #[default]
    Arrows,
    /// A hand or a mouse that is on something.
    Pointing,
    /// A hand that takes the page along, or a wheel.
    Taking,
}

/// A list that may be longer than its place. Lengths are in design units, along
/// the way it scrolls.
pub struct List<'a> {
    pub selected: usize,
    pub count: usize,
    /// Where each thing in it begins.
    pub at: &'a dyn Fn(usize) -> f32,
    /// How long the selected one is.
    pub len: f32,
    /// How much of the list is in view.
    pub view: f32,
    /// Where the arrows scroll it to when that one is selected.
    pub to: &'a dyn Fn(usize) -> f32,
}

/// Where a list is, from one picture to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    pub at: f32,
    /// Where the arrows would have it, and where the selected one begins.
    to: f32,
    begins: f32,
}

impl List<'_> {
    /// Where it is scrolled to now.
    pub fn scroll(&self, before: Option<Scroll>, by: By) -> Scroll {
        let (to, begins) = ((self.to)(self.selected), (self.at)(self.selected));
        let at = match before {
            Some(b) if by != By::Arrows || b.at != b.to => {
                let taken = match by {
                    By::Taking => begins - b.begins,
                    _ => 0.0,
                };
                let ends = ((self.to)(0), (self.to)(self.count.saturating_sub(1)));
                let at = (b.at + taken).clamp(ends.0, ends.1.max(ends.0));
                let least = begins + self.len - self.view;
                match by {
                    By::Arrows if at < least => to,
                    _ => at.max(least).min(begins),
                }
            }
            _ => to,
        };
        Scroll { at, to, begins }
    }
}

#[cfg(test)]
mod tests {
    use super::By::{Arrows, Pointing, Taking};
    use super::*;

    /// Twenty apps of which five are in view, 10 apart and 9 wide.
    struct Row(Option<Scroll>, usize);

    impl Row {
        fn new() -> Self {
            let mut row = Row(None, 20);
            assert_eq!(row.select(0, Arrows), 0);
            row
        }

        /// Returns the first one in view.
        fn select(&mut self, selected: usize, by: By) -> i32 {
            let list = List {
                selected,
                count: self.1,
                at: &|i| i as f32 * 10.0,
                len: 9.0,
                view: 49.0,
                to: &|i| i.saturating_sub(4) as f32 * 10.0,
            };
            let now = list.scroll(self.0, by);
            assert_eq!(list.scroll(Some(now), by), now, "the next picture");
            self.0 = Some(now);
            (now.at / 10.0) as i32
        }

        fn each(&mut self, all: impl IntoIterator<Item = usize>, by: By) -> Vec<i32> {
            all.into_iter().map(|i| self.select(i, by)).collect()
        }
    }

    #[test]
    fn the_arrows_scroll_as_ever() {
        let mut row = Row::new();
        assert_eq!(row.each(1..=8, Arrows), [0, 0, 0, 0, 1, 2, 3, 4]);
        // Back: the selection stays the last one in view.
        assert_eq!(row.each((2..8).rev(), Arrows), [3, 2, 1, 0, 0, 0]);
    }

    #[test]
    fn a_hand_does_not_move_the_row_it_points_at() {
        let mut row = Row::new();
        assert_eq!(row.select(9, Arrows), 5);
        assert_eq!(row.each([9, 7, 5, 6, 8], Pointing), [5; 5]);
        // The next one peeks in at each end: that one comes in.
        assert_eq!(row.select(10, Pointing), 6);
        assert_eq!(row.select(5, Pointing), 5);
    }

    #[test]
    fn the_arrows_go_on_where_a_hand_was() {
        let mut row = Row::new();
        row.select(9, Arrows);
        row.select(7, Pointing);
        // Nothing jumps, until the selection gets to the end of what is seen.
        assert_eq!(row.each(8..=11, Arrows), [5, 5, 6, 7]);
        row.select(8, Pointing);
        assert_eq!(row.each((0..8).rev(), Arrows), [7, 6, 5, 4, 3, 2, 1, 0]);
        // And from the start as ever.
        assert_eq!(row.each(1..=6, Arrows), [0, 0, 0, 0, 1, 2]);
        assert_eq!(row.each((3..6).rev(), Arrows), [1, 0, 0]);
    }

    #[test]
    fn whoever_takes_a_row_along_moves_the_row() {
        let mut row = Row::new();
        row.select(9, Arrows);
        row.select(6, Pointing);
        assert_eq!(row.each([7, 8, 11], Taking), [6, 7, 10]);
        assert_eq!(row.each([9, 6], Taking), [8, 5]);
        // At the ends only the selection goes on.
        assert_eq!(row.each([1, 0], Taking), [0, 0]);
        row.select(3, Pointing);
        assert_eq!(row.each([17, 18, 19], Taking), [14, 15, 15]);
    }

    #[test]
    fn a_list_that_got_shorter_is_not_scrolled_past_its_end() {
        for by in [Arrows, Pointing, Taking] {
            let mut row = Row::new();
            row.select(19, Arrows);
            row.select(17, Pointing);
            row.1 = 7;
            assert_eq!(row.select(6, by), 2, "{by:?}");
            row.1 = 0;
            assert_eq!(row.select(0, by), 0, "{by:?}");
        }
    }

    #[test]
    fn a_page_of_tall_rows_shows_all_of_what_the_hand_is_on() {
        // Each 28 high, and the arrows bring it to the top of 37.
        let list = |selected| List {
            selected,
            count: 5,
            at: &|i| i as f32 * 28.0,
            len: 28.0,
            view: 37.0,
            to: &|i| i as f32 * 28.0,
        };
        let top = list(0).scroll(None, Arrows);
        let second = list(1).scroll(Some(top), Pointing);
        assert_eq!(
            second.at, 19.0,
            "down to the edge, and still under the hand"
        );
        assert_eq!(list(1).scroll(Some(second), Arrows), second);
        assert_eq!(list(2).scroll(Some(second), Arrows).at, 56.0);
        assert_eq!(list(0).scroll(Some(second), Arrows).at, 0.0);
    }

    #[test]
    fn a_row_that_is_centred_stays_as_well() {
        // The selected one in the middle: 46 apart, 42 long, 128 in view.
        let list = |selected| List {
            selected,
            count: 6,
            at: &|i| i as f32 * 46.0,
            len: 42.0,
            view: 128.0,
            to: &|i| i as f32 * 46.0 - 43.0,
        };
        let first = list(0).scroll(None, Arrows);
        assert_eq!(first.at, -43.0);
        // The neighbour is in view already.
        assert_eq!(list(1).scroll(Some(first), Pointing).at, -40.0);
        let third = list(2).scroll(Some(first), Arrows);
        assert_eq!(third.at, 49.0);
        assert_eq!(list(1).scroll(Some(third), Pointing).at, 46.0);
        assert_eq!(list(2).scroll(Some(third), Pointing), third);
    }
}
