//! The menu of the square at the top right.

use user_gpui::tab_strip::TabIcon;

/// One row of the menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SystemItem {
    PowerOff,
    Suspend,
    Settings,
}

impl SystemItem {
    /// The rows, top to bottom.
    pub const ALL: [SystemItem; 3] = [
        SystemItem::PowerOff,
        SystemItem::Suspend,
        SystemItem::Settings,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            SystemItem::PowerOff => "Apagar",
            SystemItem::Suspend => "Suspender",
            SystemItem::Settings => "Configuración",
        }
    }

    pub const fn icon(self) -> TabIcon {
        match self {
            SystemItem::PowerOff => TabIcon::Power,
            SystemItem::Suspend => TabIcon::Pause,
            SystemItem::Settings => TabIcon::Sliders,
        }
    }

    /// The kernel has no system call to suspend the computer.
    pub fn is_available(self) -> bool {
        self != SystemItem::Suspend
    }
}

/// One row of the menu that takes this one's place before the computer is
/// turned off. The question is where the pointer was, so that a second click
/// in the same place answers nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerOffItem {
    Question,
    Yes,
    No,
}

impl PowerOffItem {
    /// The rows, top to bottom. The last one is selected at first.
    pub const ALL: [PowerOffItem; 3] =
        [PowerOffItem::Question, PowerOffItem::Yes, PowerOffItem::No];

    pub fn title(self) -> &'static str {
        match self {
            PowerOffItem::Question => "¿Apagar ahora?",
            PowerOffItem::Yes => "Sí",
            PowerOffItem::No => "No",
        }
    }

    pub fn icon(self) -> TabIcon {
        match self {
            PowerOffItem::Question | PowerOffItem::Yes => TabIcon::Power,
            PowerOffItem::No => TabIcon::Program,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_are_these_in_this_order() {
        let titles = SystemItem::ALL.map(SystemItem::title);
        assert_eq!(titles, ["Apagar", "Suspender", "Configuración"]);
        let available = SystemItem::ALL.map(SystemItem::is_available);
        assert_eq!(available, [true, false, true]);
        let question = PowerOffItem::ALL.map(PowerOffItem::title);
        assert_eq!(question, ["¿Apagar ahora?", "Sí", "No"]);
    }
}
