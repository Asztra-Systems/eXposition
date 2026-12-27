//! Where the reader has been. Only deliberate jumps are remembered.

const KEPT: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct History<T> {
    back: Vec<T>,
    forward: Vec<T>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self { back: Vec::new(), forward: Vec::new() }
    }
}

impl<T> History<T> {
    /// Leave `here` by a jump. The way forward from here is given up.
    pub fn leave(&mut self, here: T) {
        self.forward.clear();
        self.back.push(here);
        if self.back.len() > KEPT {
            self.back.remove(0);
        }
    }

    pub fn back(&mut self, here: T) -> Option<T> {
        let place = self.back.pop()?;
        self.forward.push(here);
        Some(place)
    }

    pub fn forward(&mut self, here: T) -> Option<T> {
        let place = self.forward.pop()?;
        self.back.push(here);
        Some(place)
    }

    pub fn forget_forward(&mut self) {
        self.forward.clear();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Move every place to a new version of the paper. Those that have none
    /// there are forgotten.
    pub fn carry_over(&mut self, place: impl Fn(&T) -> Option<T>) {
        self.back = self.back.iter().filter_map(&place).collect();
        self.forward = self.forward.iter().filter_map(&place).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_return_to_where_each_was_left() {
        let mut history = History::default();
        history.leave("page 84");
        // Scrolled a little on page 16 before going back.
        assert_eq!(history.back("page 16, lower"), Some("page 84"));
        assert_eq!(history.forward("page 84"), Some("page 16, lower"));
        assert_eq!(history.back("page 16, lower"), Some("page 84"));
        assert_eq!(history.back("page 84"), None);
        assert!(history.can_go_forward());
    }

    #[test]
    fn a_new_jump_replaces_the_way_forward() {
        let mut history = History::default();
        history.leave("84");
        assert_eq!(history.back("16"), Some("84"));
        history.leave("84");
        assert!(!history.can_go_forward());
        assert_eq!(history.forward("8"), None);
        assert_eq!(history.back("8"), Some("84"));
    }

    #[test]
    fn places_that_a_new_version_lacks_are_forgotten() {
        let mut history = History::default();
        for page in 1..=4 {
            history.leave(page);
        }
        history.back(5);
        history.carry_over(|page| (page % 2 == 1).then_some(page * 10));
        assert_eq!((history.back(0), history.back(0), history.back(0)), (Some(30), Some(10), None));
    }

    #[test]
    fn it_does_not_grow_without_end() {
        let mut history = History::default();
        (0..1000).for_each(|page| history.leave(page));
        assert_eq!(history.back.len(), KEPT);
    }
}
