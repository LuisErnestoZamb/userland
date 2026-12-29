//! What the toolbar row tells the person when something did not go well.

use core::fmt;

use userlib as sys;

use crate::programs::Name;
use crate::system_menu::SystemItem;

/// What the shell is waiting for, while it does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// The active tab's program has not shown its window yet.
    Opening(Name),
    /// This program has taken long to answer, and will be ended.
    Slow(Name),
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Status::Opening(name) => write!(f, "Abriendo {}…", name.title()),
            Status::Slow(name) => write!(f, "{} no responde…", name.title()),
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
    /// The kernel looks for the drivers again.
    Retrying,
    /// Nobody looks for them any more.
    CannotRetry,
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, errno) = match self {
            Notice::Refused(name, errno) => (name.title(), *errno),
            Notice::Crashed(name) => {
                return write!(f, "{} ha fallado y se ha cerrado.", name.title());
            }
            Notice::Ended(name) => return write!(f, "{} se ha cerrado.", name.title()),
            Notice::Silent(name) => {
                return write!(f, "{} no respondía y se ha cerrado.", name.title());
            }
            Notice::Unavailable(item) => {
                return write!(f, "{}: no disponible todavía.", item.title());
            }
            Notice::CannotPowerOff(errno) => {
                return write!(f, "No se puede apagar el equipo (error {errno}).");
            }
            Notice::CannotSwitchSsh(errno) => {
                return write!(f, "No se puede cambiar el servidor SSH (error {errno}).");
            }
            Notice::NoRoomForSettings => {
                return write!(
                    f,
                    "No se puede abrir {}: hay demasiadas pestañas abiertas. Cierra una.",
                    SystemItem::Settings.title()
                );
            }
            Notice::Retrying => return f.write_str("Reintentando…"),
            Notice::CannotRetry => return f.write_str("No se puede reintentar ahora"),
            Notice::NoMenu(errno) => {
                return write!(
                    f,
                    "No se puede mostrar la lista de programas (error {errno})."
                );
            }
        };
        write!(f, "No se puede abrir {name}: ")?;
        match errno {
            sys::EAGAIN => f.write_str("hay demasiados programas abiertos. Cierra uno."),
            sys::E2BIG => f.write_str("el programa es demasiado grande."),
            sys::ENOEXEC => f.write_str("el programa está dañado."),
            sys::ENOENT => f.write_str("no se encuentra el programa."),
            sys::ENOMEM => f.write_str("no queda memoria. Cierra otro programa."),
            sys::EIO => f.write_str("el disco no se puede leer."),
            _ => write!(f, "error {errno}."),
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
        let mut texts: Vec<String> = errnos
            .map(|errno| Notice::Refused(name, errno).to_string())
            .to_vec();
        for notice in [
            Notice::NoRoomForSettings,
            Notice::Crashed(name),
            Notice::Ended(name),
            Notice::Silent(name),
            Notice::NoMenu(sys::ENOMEM),
            Notice::Unavailable(SystemItem::Suspend),
            Notice::CannotPowerOff(sys::EIO),
            Notice::CannotSwitchSsh(sys::EAGAIN),
            Notice::Retrying,
            Notice::CannotRetry,
        ] {
            texts.push(notice.to_string());
        }
        for status in [Status::Opening(name), Status::Slow(name)] {
            texts.push(status.to_string());
        }
        let font = AaFont::embedded().unwrap();
        for (at, text) in texts.iter().enumerate() {
            assert!(font.measure(text, CAPTION_PX) <= 640, "{text}");
            assert!(!texts[..at].contains(text), "{text}");
        }
    }
}
