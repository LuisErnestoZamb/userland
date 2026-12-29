//! The open tabs, in the order they were opened.

use user_gpui::tab_strip::MAX_TABS;

use crate::programs::Name;

/// What a tab shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Content {
    /// The window of a program, which has a process of its own.
    Program(Name),
    /// The settings. The desktop paints them itself, without a process.
    Settings,
}

/// One tab and, when it is a program's, its process.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tab {
    /// Never two tabs' at the same time.
    pub id: u32,
    pub content: Content,
    /// `None` until the program starts, and always for the settings.
    pub pid: Option<u32>,
    /// It has shown its window once. The settings always have.
    pub opened: bool,
    /// The tab that was active when this one was opened.
    pub from: Option<u32>,
}

impl Tab {
    /// The program's name, if it is a program's tab.
    pub fn program(&self) -> Option<Name> {
        match self.content {
            Content::Program(name) => Some(name),
            Content::Settings => None,
        }
    }
}

/// Empty at start. While there is any tab, one of them is the active one.
#[derive(Clone, Copy, Debug)]
pub struct Tabs {
    tabs: [Option<Tab>; MAX_TABS],
    count: usize,
    active: usize,
}

impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            tabs: [None; MAX_TABS],
            count: 0,
            active: 0,
        }
    }
}

impl Tabs {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn get(&self, index: usize) -> Option<Tab> {
        self.tabs.get(index).copied().flatten()
    }

    pub fn iter(&self) -> impl Iterator<Item = Tab> {
        self.tabs.iter().copied().flatten()
    }

    /// The active tab's place on the strip.
    pub fn active_index(&self) -> Option<usize> {
        (!self.is_empty()).then_some(self.active)
    }

    pub fn active(&self) -> Option<Tab> {
        self.get(self.active)
    }

    pub fn position(&self, wanted: impl Fn(&Tab) -> bool) -> Option<usize> {
        self.iter().position(|tab| wanted(&tab))
    }

    pub fn update(&mut self, id: u32, change: impl FnOnce(&mut Tab)) {
        if let Some(tab) = self.tabs.iter_mut().flatten().find(|tab| tab.id == id) {
            change(tab);
        }
    }

    /// Add a tab after the others and activate it. False when there is no room.
    pub fn open(&mut self, tab: Tab) -> bool {
        let Some(slot) = self.tabs.get_mut(self.count) else {
            return false;
        };
        *slot = Some(tab);
        self.active = self.count;
        self.count += 1;
        true
    }

    /// False when there is no such tab.
    pub fn activate(&mut self, index: usize) -> bool {
        let exists = index < self.count;
        if exists {
            self.active = index;
        }
        exists
    }

    /// Activate the tab at the right, or the first one after the last.
    pub fn activate_next(&mut self) {
        self.active = (self.active + 1) % self.count.max(1);
    }

    /// Take a tab out; the ones after it move left. In place of the active one
    /// goes the tab at its right, or at its left when it was the last.
    pub fn close(&mut self, index: usize) {
        if index >= self.count {
            return;
        }
        self.tabs[index..self.count].rotate_left(1);
        self.count -= 1;
        self.tabs[self.count] = None;
        if index < self.active || self.active == self.count {
            self.active = self.active.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(pid: u32) -> Tab {
        let name = Name::parse(format!("P{pid}").as_bytes()).unwrap();
        Tab {
            id: pid,
            content: Content::Program(name),
            pid: Some(pid),
            opened: true,
            from: None,
        }
    }

    fn tabs(count: u32, active: usize) -> Tabs {
        let mut tabs = Tabs::default();
        for pid in 0..count {
            assert!(tabs.open(tab(pid)));
        }
        tabs.activate(active);
        tabs
    }

    fn pids(tabs: &Tabs) -> Vec<u32> {
        tabs.iter().map(|tab| tab.id).collect()
    }

    #[test]
    fn starts_empty_and_keeps_the_opening_order() {
        let mut tabs = Tabs::default();
        assert_eq!((tabs.active_index(), tabs.active()), (None, None));
        tabs.activate_next();
        tabs.close(0);
        assert!(!tabs.activate(0) && tabs.is_empty());
        for pid in [5, 3, 9] {
            assert!(tabs.open(tab(pid)));
            assert_eq!(tabs.active(), Some(tab(pid)));
        }
        assert_eq!(pids(&tabs), [5, 3, 9]);
        // Closed and opened again, it goes last.
        tabs.close(0);
        assert!(tabs.open(tab(5)));
        assert_eq!(pids(&tabs), [3, 9, 5]);
    }

    /// Every tab closed from every active one: the others keep their order, and
    /// the active one stays, or a neighbour takes over.
    #[test]
    fn closing_activates_a_neighbour() {
        for count in 1..=MAX_TABS {
            for active in 0..count {
                for closed in 0..count {
                    let mut tabs = tabs(count as u32, active);
                    tabs.close(closed);
                    let left: Vec<u32> = (0..count as u32)
                        .filter(|pid| *pid != closed as u32)
                        .collect();
                    assert_eq!(pids(&tabs), left);
                    let expected = if closed != active {
                        Some(active as u32)
                    } else if closed + 1 < count {
                        Some(closed as u32 + 1)
                    } else {
                        closed.checked_sub(1).map(|pid| pid as u32)
                    };
                    assert_eq!(tabs.active().map(|tab| tab.id), expected);
                }
            }
        }
    }

    #[test]
    fn next_goes_round_and_a_full_strip_takes_no_more() {
        let mut tabs = tabs(MAX_TABS as u32, 0);
        assert!(!tabs.open(tab(99)));
        for expected in (1..MAX_TABS).chain([0]) {
            tabs.activate_next();
            assert_eq!(tabs.active_index(), Some(expected));
        }
        assert!(!tabs.activate(MAX_TABS));
        assert_eq!(tabs.position(|tab| tab.id == 3), Some(3));
        assert_eq!(tabs.position(|tab| tab.id == 99), None);
    }

    #[test]
    fn only_the_tab_of_the_settings_has_no_program() {
        let program = tab(1);
        assert_eq!(program.program(), Name::parse(b"P1"));
        let content = Content::Settings;
        assert_eq!(Tab { content, ..program }.program(), None);
    }
}
