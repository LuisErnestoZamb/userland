//! What the system did last for the person, as `steplog_read` writes it: which
//! lines the panel shows, and whether it offers to try again. How it looks is
//! in [`crate::view::steps`].

use user_app::Text;

use crate::settings::plain;

/// Lines on the panel.
pub const SHOWN: usize = 6;
/// Bytes that hold the kernel's whole log (`mmpolicy::steps::LOG_BYTES`).
pub const LOG_BYTES: usize = 1536;
/// Columns of the mark. A space follows them.
const MARK: usize = 8;
const ERROR: &str = "error";

/// One line: `{mark:<8} {text}`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Step {
    mark: Text<MARK>,
    text: Text<88>,
}

impl Step {
    /// `None` for what is too short to have a text.
    pub fn parse(line: &[u8]) -> Option<Self> {
        let (mark, text) = line.split_at_checked(MARK)?;
        let text = text.trim_ascii();
        (!text.is_empty()).then(|| Step {
            mark: plain(mark.trim_ascii()),
            text: plain(text),
        })
    }

    /// The kernel's word, or nothing for a step whose result came later.
    pub fn mark(&self) -> &str {
        self.mark.as_str()
    }

    pub fn text(&self) -> &str {
        self.text.as_str()
    }

    pub fn is_error(&self) -> bool {
        self.mark() == ERROR
    }
}

/// The last [`SHOWN`] lines, oldest first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Steps {
    lines: [Step; SHOWN],
    count: usize,
}

impl Steps {
    pub fn parse(log: &[u8]) -> Self {
        let mut steps = Steps::default();
        for line in log.split(|byte| *byte == b'\n').filter_map(Step::parse) {
            if steps.count == SHOWN {
                steps.lines.rotate_left(1);
                steps.count -= 1;
            }
            steps.lines[steps.count] = line;
            steps.count += 1;
        }
        steps
    }

    pub fn lines(&self) -> &[Step] {
        &self.lines[..self.count]
    }

    /// The panel is hidden then.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Whether a line in sight says that something failed.
    pub fn can_retry(&self) -> bool {
        self.lines().iter().any(Step::is_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_mark_and_a_text() {
        for (line, mark, text) in [
            (
                "en curso Comprobando la firma...",
                "en curso",
                "Comprobando la firma...",
            ),
            ("listo    Cuenta verificada", "listo", "Cuenta verificada"),
            (
                "error    No habra driver para USB",
                "error",
                "No habra driver para USB",
            ),
            (
                "         Comprobando la cuenta...",
                "",
                "Comprobando la cuenta...",
            ),
            ("listo    error 3", "listo", "error 3"),
        ] {
            let step = Step::parse(line.as_bytes()).unwrap();
            assert_eq!((step.mark(), step.text()), (mark, text));
            assert_eq!(step.is_error(), mark == "error", "{line}");
        }
        for bad in ["", "error", "error   ", "error    "] {
            assert_eq!(Step::parse(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(Step::parse(b"listo    a\x01b\xFF").unwrap().text(), "a?b?");
    }

    /// The longest the kernel writes has 96 bytes with its line feed.
    #[test]
    fn the_longest_line_is_whole() {
        let line = format!("error    {}", "x".repeat(86));
        assert_eq!(Step::parse(line.as_bytes()).unwrap().text().len(), 86);
    }

    #[test]
    fn the_last_lines_are_shown_oldest_first() {
        assert!(Steps::parse(b"").is_empty());
        let log: String = (0..16).map(|n| format!("listo    n{n}\n")).collect();
        let steps = Steps::parse(log.as_bytes());
        let texts: Vec<_> = steps.lines().iter().map(Step::text).collect();
        assert_eq!(texts, ["n10", "n11", "n12", "n13", "n14", "n15"]);
        assert_eq!(Steps::parse(b"listo    one\n").lines().len(), 1);
    }

    #[test]
    fn it_can_be_tried_again_while_an_error_is_in_sight() {
        assert!(!Steps::parse(b"").can_retry());
        assert!(!Steps::parse(b"listo    a\nen curso b\n").can_retry());
        let mut log = b"error    a\n".to_vec();
        for _ in 1..SHOWN {
            log.extend(b"listo    b\n");
            assert!(Steps::parse(&log).can_retry());
        }
        log.extend(b"listo    b\n");
        assert!(!Steps::parse(&log).can_retry());
    }
}
