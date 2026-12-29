//! Pure tab strip state: ordering, selection, moving, and closing.

#[derive(Debug, Clone)]
pub struct TabList<T> {
    items: Vec<T>,
    active: Option<usize>,
}

impl<T> Default for TabList<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> TabList<T> {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            active: None,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut [T] {
        &mut self.items
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&T> {
        self.active.and_then(|ix| self.items.get(ix))
    }

    pub fn active_mut(&mut self) -> Option<&mut T> {
        self.active.and_then(|ix| self.items.get_mut(ix))
    }

    pub fn push(&mut self, item: T) -> usize {
        self.items.push(item);
        let idx = self.items.len() - 1;
        self.active = Some(idx);
        idx
    }

    pub fn select(&mut self, index: usize) {
        if index < self.items.len() {
            self.active = Some(index);
        }
    }

    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.active = self.active.map(|active| {
            if active == from {
                to
            } else if from < active && active <= to {
                active - 1
            } else if to <= active && active < from {
                active + 1
            } else {
                active
            }
        });
        true
    }

    pub fn move_active_left(&mut self) -> bool {
        let Some(active) = self.active else {
            return false;
        };
        if active == 0 {
            return false;
        }
        self.move_tab(active, active - 1)
    }

    pub fn move_active_right(&mut self) -> bool {
        let Some(active) = self.active else {
            return false;
        };
        self.move_tab(active, active + 1)
    }

    pub fn close(&mut self, index: usize) -> Option<T> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);
        self.active = if self.items.is_empty() {
            None
        } else {
            self.active.map(|active| {
                if active == index {
                    index.min(self.items.len() - 1)
                } else if index < active {
                    active - 1
                } else {
                    active
                }
            })
        };
        Some(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::TabList;

    #[test]
    fn a_tab_moves_and_closes() {
        let mut tabs = TabList::new();
        assert!(tabs.is_empty());
        assert_eq!(tabs.active_index(), None);

        tabs.push("a");
        tabs.push("b");
        tabs.push("c");
        assert_eq!(tabs.items(), &["a", "b", "c"]);
        assert_eq!(tabs.active_index(), Some(2));

        // Moving past the right edge does nothing.
        assert!(!tabs.move_active_right());
        assert_eq!(tabs.items(), &["a", "b", "c"]);

        // Move active ("c" at 2) left -> index 1.
        assert!(tabs.move_active_left());
        assert_eq!(tabs.items(), &["a", "c", "b"]);
        assert_eq!(tabs.active_index(), Some(1));

        // Move tab 0 to 2 while active is 1 -> active shifts to 0 ("c").
        assert!(tabs.move_tab(0, 2));
        assert_eq!(tabs.items(), &["c", "b", "a"]);
        assert_eq!(tabs.active_index(), Some(0));

        // Moving past left edge does nothing.
        assert!(!tabs.move_active_left());

        // Select "b" (index 1) and close an adjacent tab before it (index 0).
        tabs.select(1);
        assert_eq!(tabs.close(0), Some("c"));
        assert_eq!(tabs.items(), &["b", "a"]);
        assert_eq!(tabs.active_index(), Some(0));
        assert_eq!(tabs.active(), Some(&"b"));

        // Close active tab (0) -> "a" becomes active at 0.
        assert_eq!(tabs.close(0), Some("b"));
        assert_eq!(tabs.items(), &["a"]);
        assert_eq!(tabs.active_index(), Some(0));

        // Close last remaining tab -> empty, active is None.
        assert_eq!(tabs.close(0), Some("a"));
        assert!(tabs.is_empty());
        assert_eq!(tabs.active_index(), None);
        assert_eq!(tabs.close(0), None);
    }
}
