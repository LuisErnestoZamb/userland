//! The question whether a program may use a folder of the person. How it looks is
//! in [`crate::view::permission`].

use user_app::protocol::Folder;
use userlib as sys;

use crate::lang::Lang;
use crate::programs::Name;

/// The buttons, from left to right.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    /// Until the program ends.
    Once,
    /// Nothing can remember it yet, so it does nothing.
    Always,
    No,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Once, Button::Always, Button::No];

    pub fn title(self, lang: Lang) -> &'static str {
        let texts = lang.texts();
        match self {
            Button::Once => texts.allow_once,
            Button::Always => texts.allow_always,
            Button::No => texts.no,
        }
    }

    pub fn is_available(self) -> bool {
        self != Button::Always
    }
}

/// What the person calls the folder.
pub fn title(lang: Lang, folder: Folder) -> &'static str {
    let texts = lang.texts();
    match folder {
        Folder::Documents => texts.documents,
        Folder::Downloads => texts.downloads,
    }
}

/// The question on the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Question {
    pub pid: u32,
    pub name: Name,
    pub folder: Folder,
    /// Which of [`Folder::places`] exists.
    pub place: u8,
    /// What Enter presses.
    pub selected: Button,
}

impl Question {
    /// One key; the button that it pressed. No is selected at first and no
    /// letter or digit does anything: the person may be typing when it appears.
    pub fn key(&mut self, key: i64) -> Option<Button> {
        match key {
            sys::KEY_ENTER => return Some(self.selected),
            sys::KEY_ESC => return Some(Button::No),
            sys::KEY_LEFT => self.selected = Button::Once,
            sys::KEY_RIGHT => self.selected = Button::No,
            sys::KEY_TAB if self.selected == Button::No => self.selected = Button::Once,
            sys::KEY_TAB => self.selected = Button::No,
            _ => {}
        }
        None
    }
}
