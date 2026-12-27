//! The programs in the store, as `app_list` names them.

use core::fmt;

use user_app::Text;
use user_gpui::tab_strip::MAX_ROWS;
use userlib as sys;

/// Programs of the system that a person does not open. Drivers are looked for in
/// the background, and the settings window shows the devices.
const HIDDEN: &[&str] = if cfg!(feature = "lane-drivers") {
    &[]
} else {
    &["DRIVERS"]
};

/// Name of a program: 1 to 8 of `A-Z` and `0-9`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Name {
    bytes: [u8; sys::APP_NAME_CAP],
    len: usize,
}

impl Name {
    pub fn parse(text: &[u8]) -> Option<Self> {
        let plain = |byte: &u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
        if text.is_empty() || !text.iter().all(plain) {
            return None;
        }
        let mut bytes = [0; sys::APP_NAME_CAP];
        bytes.get_mut(..text.len())?.copy_from_slice(text);
        Some(Name {
            bytes,
            len: text.len(),
        })
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    /// What people read: only the first letter stays a capital.
    pub fn title(&self) -> Title {
        let mut title = *self;
        title.bytes[1..].make_ascii_lowercase();
        Title(title)
    }

    pub fn path(&self) -> Text<18> {
        Text::of(format_args!("/APPS/{self}.ELF"))
    }

    /// The directory of the program's own files.
    pub fn own_files(&self) -> Text<13> {
        Text::of(format_args!("/APP/{self}"))
    }

    /// `argv` is the name alone.
    pub fn argv(&self) -> Text<9> {
        Text::of(format_args!("{self}\0"))
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A [`Name`] written for people.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Title(Name);

impl Title {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for Title {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a row of the menu does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    Open(Name),
    /// Show the next page.
    More,
}

/// Programs on a page of a menu with several: its last row is [`Row::More`].
const PAGE: usize = MAX_ROWS - 1;

/// The programs that can be opened, in the menu's order.
#[derive(Clone, Copy, Debug)]
pub struct Programs {
    names: [Option<Name>; sys::APP_LIST_MAX],
    count: usize,
}

impl Default for Programs {
    fn default() -> Self {
        Programs {
            names: [None; sys::APP_LIST_MAX],
            count: 0,
        }
    }
}

impl Programs {
    /// Read what `app_list` wrote. A line that is no name is left out, and so
    /// are the programs in [`HIDDEN`].
    pub fn parse(list: &[u8]) -> Self {
        let mut programs = Programs::default();
        let names = list
            .split(|byte| *byte == b'\n')
            .filter_map(Name::parse)
            .filter(|name| !HIDDEN.contains(&name.as_str()));
        for (slot, name) in programs.names.iter_mut().zip(names) {
            *slot = Some(name);
            programs.count += 1;
        }
        programs
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn get(&self, row: usize) -> Option<Name> {
        self.names.get(row).copied().flatten()
    }

    pub fn iter(&self) -> impl Iterator<Item = Name> {
        self.names.iter().copied().flatten()
    }

    /// Programs on each page: all of them when the menu can hold them.
    fn page_len(&self) -> usize {
        if self.count <= MAX_ROWS {
            MAX_ROWS
        } else {
            PAGE
        }
    }

    pub fn pages(&self) -> usize {
        self.count.div_ceil(self.page_len()).max(1)
    }

    /// How many rows the menu has on this page.
    pub fn rows(&self, page: usize) -> usize {
        let left = self.count.saturating_sub(page * self.page_len());
        left.min(self.page_len()) + usize::from(self.pages() > 1)
    }

    pub fn row(&self, page: usize, row: usize) -> Option<Row> {
        let more = self.pages() > 1 && row + 1 == self.rows(page);
        if more {
            return Some(Row::More);
        }
        if row >= self.page_len() {
            return None;
        }
        self.get(page * self.page_len() + row).map(Row::Open)
    }

    /// The page and the row of the program at `index`.
    pub fn place(&self, index: usize) -> (usize, usize) {
        (index / self.page_len(), index % self.page_len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_to_eight_capitals_and_digits() {
        for name in ["A", "42", "PROGRAM", "X8664NET"] {
            assert_eq!(Name::parse(name.as_bytes()).unwrap().as_str(), name);
        }
        for bad in ["", "NINECHARS", "program", "A.ELF", "../X", "A B", "A\0"] {
            assert_eq!(Name::parse(bad.as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn the_longest_name_fits_its_path_and_argv() {
        let name = Name::parse(b"X8664NET").unwrap();
        assert_eq!(name.path().as_str(), "/APPS/X8664NET.ELF");
        assert_eq!(name.own_files().as_str(), "/APP/X8664NET");
        assert_eq!(name.argv().as_str(), "X8664NET\0");
        assert_eq!(name.title().as_str(), "X8664net");
    }

    #[test]
    fn drivers_is_not_in_the_list() {
        let programs = Programs::parse(b"DRIVERS\nTESTAPP\n");
        let names: Vec<_> = programs.iter().map(|name| name.to_string()).collect();
        assert_eq!(names, ["TESTAPP"]);
    }

    #[test]
    fn the_list_keeps_its_order_and_skips_what_is_no_name() {
        let programs = Programs::parse(b"ONE\nbad\nTHREE\n\nTWO\n");
        let names: Vec<_> = programs.iter().map(|name| name.to_string()).collect();
        assert_eq!(names, ["ONE", "THREE", "TWO"]);
        assert_eq!(programs.len(), 3);
        assert_eq!(programs.get(3), None);
        assert!(Programs::parse(b"").is_empty());
        let full: Vec<u8> = (0..sys::APP_LIST_MAX + 4)
            .flat_map(|n| format!("P{n}\n").into_bytes())
            .collect();
        assert_eq!(Programs::parse(&full).len(), sys::APP_LIST_MAX);
    }

    /// The pages have every program once, in order.
    #[test]
    fn a_menu_that_is_too_long_has_pages() {
        for count in 0..=sys::APP_LIST_MAX {
            let list: Vec<u8> = (0..count)
                .flat_map(|n| format!("P{n}\n").into_bytes())
                .collect();
            let programs = Programs::parse(&list);
            assert_eq!(programs.pages() == 1, count <= MAX_ROWS);
            let mut found = Vec::new();
            for page in 0..programs.pages() {
                let rows = programs.rows(page);
                assert!(rows <= MAX_ROWS && (rows > 1 || programs.pages() == 1));
                for row in 0..rows {
                    match programs.row(page, row) {
                        Some(Row::Open(name)) => {
                            assert_eq!(programs.place(found.len()), (page, row));
                            found.push(name);
                        }
                        Some(Row::More) => assert!(row + 1 == rows && programs.pages() > 1),
                        None => panic!("{count}: row {row} of page {page} is empty"),
                    }
                }
                assert_eq!(programs.row(page, rows), None);
            }
            assert!(found.into_iter().eq(programs.iter()));
        }
    }
}
