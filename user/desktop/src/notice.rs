//! What the toolbar row tells the person when something did not go well.

use user_app::Text;
use userlib as sys;

use crate::lang::{Lang, fill};
use crate::programs::Name;
use crate::system_menu::SystemItem;

/// One line of the toolbar.
pub type Line = Text<160>;

/// What the shell is waiting for, while it does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// The active tab's program has not shown its window yet.
    Opening(Name),
    /// This program has taken long to answer, and will be ended.
    Slow(Name),
}

impl Status {
    pub fn text(self, lang: Lang) -> Line {
        let texts = lang.texts();
        match self {
            Status::Opening(name) => fill(texts.opening, &[&name.title()]),
            Status::Slow(name) => fill(texts.slow, &[&name.title()]),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// The program did not open, for this errno.
    Refused(Name, i64),
    /// The strip has no room for the settings' tab.
    NoRoomForSettings,
    /// It ended with an error.
    Crashed(Name),
    /// It ended by itself, without an error.
    Ended(Name),
    /// It did not answer in time, and the shell ended it.
    Silent(Name),
    /// The list of programs could not be read, or its menu not shown.
    NoMenu(i64),
    /// The kernel cannot do this yet.
    Unavailable(SystemItem),
    /// The computer is still on, for this errno.
    CannotPowerOff(i64),
    /// The SSH server did not start or stop, for this errno.
    CannotSwitchSsh(i64),
    /// The next start will not know the language, for this errno.
    CannotSaveLanguage(i64),
    /// The kernel looks for the drivers again.
    Retrying,
    /// Nobody looks for them any more.
    CannotRetry,
}

impl Notice {
    pub fn text(self, lang: Lang) -> Line {
        let texts = lang.texts();
        match self {
            Notice::Refused(name, errno) => {
                let other: Line;
                let reason = match errno {
                    sys::EAGAIN => texts.too_many,
                    sys::E2BIG => texts.too_big,
                    sys::ENOEXEC => texts.damaged,
                    sys::ENOENT => texts.not_found,
                    sys::ENOMEM => texts.no_memory,
                    sys::EIO => texts.disk_error,
                    _ => {
                        other = fill(texts.other_error, &[&errno]);
                        other.as_str()
                    }
                };
                fill(texts.refused, &[&name.title(), &reason])
            }
            Notice::NoRoomForSettings => fill(texts.no_room_for_settings, &[]),
            Notice::Crashed(name) => fill(texts.crashed, &[&name.title()]),
            Notice::Ended(name) => fill(texts.ended, &[&name.title()]),
            Notice::Silent(name) => fill(texts.silent, &[&name.title()]),
            Notice::NoMenu(errno) => fill(texts.no_menu, &[&errno]),
            Notice::Unavailable(item) => fill(texts.not_yet, &[&item.title(lang)]),
            Notice::CannotPowerOff(errno) => fill(texts.cannot_power_off, &[&errno]),
            Notice::CannotSwitchSsh(errno) => fill(texts.cannot_switch_ssh, &[&errno]),
            Notice::CannotSaveLanguage(errno) => fill(texts.cannot_save_language, &[&errno]),
            Notice::Retrying => fill(texts.retrying, &[]),
            Notice::CannotRetry => fill(texts.cannot_retry, &[]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use user_gpui::AaFont;
    use user_gpui::text::CAPTION_PX;

    /// Every notice is one line of the narrowest desktop, 864 pixels, next to
    /// the hint at the right, and no two errors read the same.
    #[test]
    fn every_notice_is_different_and_fits() {
        let name = Name::parse(b"WWWWWWWW").unwrap();
        let errnos = [
            sys::EAGAIN,
            sys::E2BIG,
            sys::ENOEXEC,
            sys::ENOENT,
            sys::ENOMEM,
            sys::EIO,
            i64::MIN,
        ];
        let mut notices = errnos.map(|errno| Notice::Refused(name, errno)).to_vec();
        notices.extend([
            Notice::NoRoomForSettings,
            Notice::Crashed(name),
            Notice::Ended(name),
            Notice::Silent(name),
            Notice::NoMenu(sys::ENOMEM),
            Notice::Unavailable(SystemItem::Suspend),
            Notice::CannotPowerOff(sys::EIO),
            Notice::CannotSwitchSsh(sys::EAGAIN),
            Notice::CannotSaveLanguage(sys::EIO),
            Notice::Retrying,
            Notice::CannotRetry,
        ]);
        let font = AaFont::embedded().unwrap();
        for lang in Lang::ALL {
            let mut texts: Vec<_> = notices.iter().map(|notice| notice.text(lang)).collect();
            texts.extend([Status::Opening(name), Status::Slow(name)].map(|s| s.text(lang)));
            let texts: Vec<_> = texts.iter().map(Text::as_str).collect();
            // The hint is at the right end, 21 pixels from the edge.
            let room = 864 - 3 * 21 - font.measure(lang.texts().tab_hint, CAPTION_PX);
            for (at, text) in texts.iter().enumerate() {
                assert!(font.measure(text, CAPTION_PX) <= room, "{text}");
                assert!(!text.contains("{}"), "{text}");
                assert!(!texts[..at].contains(text), "{text}");
            }
        }
    }
}
