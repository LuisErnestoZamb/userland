use super::*;
use mmpolicy::drivers::Reason;
use mmpolicy::setup::Outcome;
use mmpolicy::steps::{Kind, Mark, Step, Task};
use user_gpui::AaFont;
use user_gpui::text::BODY_PX;

/// Every text of a language, in the order of the table.
fn all(lang: Lang) -> Vec<&'static str> {
    let t = lang.texts();
    let mut all = vec![
        t.home_title,
        t.home_help,
        t.tab_hint,
        t.no_programs,
        t.open,
        t.more,
        t.unavailable,
        t.power_off,
        t.suspend,
        t.settings,
        t.power_off_now,
        t.yes,
        t.no,
        t.section_ssh,
        t.section_drivers,
        t.section_logs,
        t.section_language,
        t.ssh_switch,
        t.ssh_running,
        t.ssh_stopped,
        t.ssh_unavailable,
        t.fetch_key,
        t.fetch_note,
        t.log_switch,
        t.no_log,
        t.log_off,
        t.no_devices,
        t.devices_error,
        t.steps_title,
        t.retry,
        t.ask_folder,
        t.allow_once,
        t.allow_always,
        t.always_note,
        t.documents,
        t.downloads,
        t.opening,
        t.slow,
        t.crashed,
        t.ended,
        t.silent,
        t.not_yet,
        t.cannot_power_off,
        t.cannot_switch_ssh,
        t.cannot_save_language,
        t.no_menu,
        t.no_room_for_settings,
        t.retrying,
        t.cannot_retry,
        t.refused,
        t.too_many,
        t.too_big,
        t.damaged,
        t.not_found,
        t.no_memory,
        t.disk_error,
        t.other_error,
    ];
    all.extend(t.device_states);
    all
}

fn holes(text: &str) -> usize {
    text.matches("{}").count()
}

#[test]
fn english_is_the_default_and_a_code_is_exact() {
    assert_eq!(Lang::default(), Lang::English);
    for lang in Lang::ALL {
        assert_eq!(Lang::parse(lang.code().as_bytes()), Some(lang));
    }
    for bad in [&b""[..], b"e", b"EN", b"en\n", b"de", b"\0\0"] {
        assert_eq!(Lang::parse(bad), None);
    }
    assert_eq!(
        Lang::ALL.map(Lang::next),
        [Lang::Spanish, Lang::French, Lang::English]
    );
}

/// The font answers a letter that it does not have with its question mark.
#[test]
fn the_font_has_every_letter() {
    let mut font = AaFont::embedded().unwrap();
    let mut picture = |letter| {
        let glyph = font.rasterize(letter, 32).unwrap();
        format!("{glyph:?}")
    };
    let missing = picture('?');
    assert_eq!(picture('œ'), missing, "it would be found");
    let mut texts: Vec<&str> = Lang::ALL.map(all).concat();
    texts.extend(Lang::ALL.map(Lang::name));
    texts.extend(STEPS.as_flattened());
    texts.push("éèçñ¿¡");
    let mut letters: Vec<char> = texts.concat().chars().collect();
    letters.sort_unstable();
    letters.dedup();
    for letter in letters.into_iter().filter(|letter| *letter != '?') {
        assert_ne!(picture(letter), missing, "{letter:?}");
    }
}

#[test]
fn a_text_has_the_same_holes_in_every_language() {
    let english = all(Lang::English);
    for lang in Lang::ALL {
        for (text, english) in all(lang).into_iter().zip(&english) {
            assert!(!text.is_empty(), "{english}");
            assert_eq!(holes(text), holes(english), "{text}");
        }
    }
    for row in &STEPS {
        assert!(holes(row[0]) <= 2);
        assert!(row.iter().all(|text| holes(text) == holes(row[0])));
    }
}

#[test]
fn the_holes_are_filled_in_order() {
    let text = fill::<40>("{} and {}.", &[&1, &"two"]);
    assert_eq!(text.as_str(), "1 and two.");
    assert_eq!(fill::<4>("a {}", &[&"long"]).as_str(), "a lo");
}

fn kinds() -> Vec<Kind> {
    let pairs = [
        (1, 0),
        (2, 0),
        (2, 0x80),
        (3, 0),
        (4, 3),
        (0x0C, 0),
        (0x0C, 3),
        (0x0C, 5),
        (9, 9),
    ];
    let kind = |(class, subclass)| Kind { class, subclass };
    pairs.map(kind).to_vec()
}

/// Everything the kernel can say.
fn kernel_steps() -> Vec<Step> {
    let mut steps = vec![
        Step::SigningIn,
        Step::SignedIn,
        Step::SendingList,
        Step::ListSent(1),
        Step::ListSent(32),
        Step::Preparing(1),
        Step::Preparing(32),
        Step::Retry(u32::MAX),
        Step::Checking,
    ];
    for kind in kinds() {
        steps.extend([
            Step::Downloading(kind, 999_999_999),
            Step::Cut(kind),
            Step::Stored(kind, 999_999_999),
            Step::Asked(kind, 999_999_999),
            Step::NotStored(kind),
            Step::Unsupported(kind),
        ]);
        let reasons = [
            Reason::None,
            Reason::NoAnswer,
            Reason::SignIn,
            Reason::Service,
            Reason::NoKey,
            Reason::NoPlace,
            Reason::NoRoom,
            Reason::Disk,
            Reason::Size,
            Reason::Revocations,
            Reason::Other,
            Reason::Format,
            Reason::Key,
            Reason::Signature,
            Reason::System,
            Reason::Device,
            Reason::Revoked,
            Reason::SetAside,
            Reason::Old,
            Reason::Damaged,
        ];
        steps.extend(reasons.map(|reason| Step::Refused(kind, reason)));
    }
    for task in [Task::SignIn, Task::List, Task::Drivers] {
        let outcomes = [
            Outcome::Accepted,
            Outcome::Rejected,
            Outcome::TooMany(u32::MAX),
            Outcome::Unavailable(u32::MAX),
            Outcome::NoCard,
            Outcome::NoAddress,
            Outcome::NoServer,
            Outcome::NoSecureConnection,
            Outcome::NoAnswer,
            Outcome::NoSession,
            Outcome::ServerError(500),
            Outcome::Cancelled,
        ];
        steps.extend(outcomes.map(|outcome| Step::Failed(task, outcome)));
    }
    steps
}

/// The text and whatever fills its holes are in the table.
fn is_known(text: &str) -> bool {
    let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    is_number
        || find_step(text).is_some_and(|(row, values)| {
            values[..holes(row[0])].iter().all(|value| is_known(value))
        })
}

/// The kernel's own crate says what there is, so a new step without a
/// translation is found here. The panel is that of the narrowest desktop.
#[test]
fn every_step_of_the_kernel_is_translated_and_fits() {
    let font = AaFont::embedded().unwrap();
    for text in kernel_steps().iter().map(Step::to_string) {
        assert!(is_known(&text), "{text}");
        assert_eq!(step(Lang::Spanish, &text).as_str(), text);
        for lang in Lang::ALL {
            let said = step(lang, &text);
            let said = said.as_str();
            assert!(!said.contains("{}"), "{said}");
            assert!(font.measure(said, BODY_PX) <= 756, "{said}");
        }
    }
    for mark in [Mark::Running, Mark::Done, Mark::Error] {
        assert!(is_known(mark.word()));
        for lang in Lang::ALL {
            let said = step(lang, mark.word());
            assert!(font.measure(said.as_str(), BODY_PX) < 72);
        }
    }
}

#[test]
fn a_step_is_said_in_each_language() {
    for (kernel, english, french) in [
        (
            "Rechazado: Red inalambrica, la firma no es valida",
            "Refused: Wireless network, the signature is not valid",
            "Refusé : Réseau sans fil, la signature n'est pas valide",
        ),
        (
            "Lista sin enviar: demasiados intentos, espera 60 s",
            "List not sent: too many attempts, wait 60 s",
            "Liste non envoyée : trop d'essais, attendez 60 s",
        ),
        (
            "Descargando el driver de Audio (version 8)...",
            "Downloading the driver: Audio (version 8)...",
            "Téléchargement du pilote : Audio (version 8)...",
        ),
        ("algo nuevo", "algo nuevo", "algo nuevo"),
        ("", "", ""),
    ] {
        assert_eq!(step(Lang::English, kernel).as_str(), english);
        assert_eq!(step(Lang::French, kernel).as_str(), french);
    }
}
