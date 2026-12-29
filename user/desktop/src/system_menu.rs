//! The menu of the square at the top right.

use user_gpui::tab_strip::TabIcon;

use crate::lang::Lang;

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

    pub const fn title(self, lang: Lang) -> &'static str {
        let texts = lang.texts();
        match self {
            SystemItem::PowerOff => texts.power_off,
            SystemItem::Suspend => texts.suspend,
            SystemItem::Settings => texts.settings,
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

    pub fn title(self, lang: Lang) -> &'static str {
        let texts = lang.texts();
        match self {
            PowerOffItem::Question => texts.power_off_now,
            PowerOffItem::Yes => texts.yes,
            PowerOffItem::No => texts.no,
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
        for (lang, titles, question) in [
            (
                Lang::English,
                ["Power off", "Suspend", "Settings"],
                ["Power off now?", "Yes", "No"],
            ),
            (
                Lang::Spanish,
                ["Apagar", "Suspender", "Configuración"],
                ["¿Apagar ahora?", "Sí", "No"],
            ),
            (
                Lang::French,
                ["Éteindre", "Mettre en veille", "Paramètres"],
                ["Éteindre maintenant ?", "Oui", "Non"],
            ),
        ] {
            assert_eq!(SystemItem::ALL.map(|item| item.title(lang)), titles);
            assert_eq!(PowerOffItem::ALL.map(|item| item.title(lang)), question);
        }
        let available = SystemItem::ALL.map(SystemItem::is_available);
        assert_eq!(available, [true, false, true]);
    }
}
