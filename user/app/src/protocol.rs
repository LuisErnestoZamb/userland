//! The messages between the shell and a program, over the kernel's IPC.
//!
//! Little endian, with a fixed length per opcode:
//!
//! | To the program | Bytes after the opcode |
//! |---|---|
//! | `S` show | `pid:u32 x:u16 y:u16 w:u16 h:u16` |
//! | `H` hide | — |
//! | `K` key | `key:i32`, a `userlib` key code |
//! | `F` answer to `a` | `folder:u8 place:u8 errno:i32` |
//!
//! | To the shell | Bytes after the opcode |
//! |---|---|
//! | `s` shown | `pid:u32` |
//! | `h` hidden | `pid:u32` |
//! | `f` could not start | `pid:u32 errno:i32` |
//! | `a` asks for a folder | `pid:u32 folder:u8` |
//!
//! IPC does not say who sent a message, so every message to the shell carries
//! its sender's pid. No syscall tells a process its own pid; the show message
//! does.
//!
//! The kernel adds a whole send to an inbox or refuses it. Once the inbox is
//! empty, half a message can therefore only be garbage, and [`Inbox`] drops it.

/// Longest message: show.
pub const MESSAGE_CAP: usize = 13;

/// Where a program's window goes on the panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Client {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// A folder of the person that a program may ask for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    Documents,
    Downloads,
}

impl Folder {
    const ALL: [Folder; 2] = [Folder::Documents, Folder::Downloads];

    fn from_byte(byte: u8) -> Option<Self> {
        Folder::ALL.get(usize::from(byte)).copied()
    }

    /// Where it may be; the first one that exists is the folder.
    pub fn places(self) -> &'static [&'static str] {
        match self {
            Folder::Documents => &["/DOCUMENTS", "/DOC"],
            Folder::Downloads => &["/DOWNLOADS"],
        }
    }
}

/// From the shell to a program.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToApp {
    /// Open the window at `client` and paint. `pid` is the program's own. The
    /// size never changes while the program lives.
    Show {
        pid: u32,
        client: Client,
    },
    /// Close the window; the program goes on without it.
    Hide,
    Key(i32),
    /// The answer to [`ToShell::Ask`]. With `errno` 0 the program may use the
    /// folder, which is at `place` of [`Folder::places`], until it ends.
    Folder {
        folder: Folder,
        place: u8,
        errno: i32,
    },
}

/// From the program `pid` to the shell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToShell {
    /// The window is on the screen.
    Shown { pid: u32 },
    /// The window is gone.
    Hidden { pid: u32 },
    /// The program could not start, and exits with code 0.
    Failed { pid: u32, errno: i32 },
    /// The program wants to use a folder; the shell asks the person.
    Ask { pid: u32, folder: Folder },
}

/// One encoded message.
#[derive(Clone, Copy)]
pub struct Encoded {
    bytes: [u8; MESSAGE_CAP],
    len: usize,
}

impl Encoded {
    const fn new(opcode: u8) -> Self {
        let mut bytes = [0; MESSAGE_CAP];
        bytes[0] = opcode;
        Encoded { bytes, len: 1 }
    }

    fn with(mut self, field: &[u8]) -> Self {
        self.bytes[self.len..self.len + field.len()].copy_from_slice(field);
        self.len += field.len();
        self
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// One direction of the protocol.
pub trait Message: Sized {
    /// Length of the message, opcode included; `None` for an unknown opcode.
    fn length(opcode: u8) -> Option<usize>;
    /// Decode exactly [`Message::length`] bytes.
    fn decode(bytes: &[u8]) -> Option<Self>;
    fn encode(&self) -> Encoded;
}

fn word(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at + 4)?.try_into().ok()
}

fn half(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

impl Message for ToApp {
    fn length(opcode: u8) -> Option<usize> {
        match opcode {
            b'S' => Some(MESSAGE_CAP),
            b'H' => Some(1),
            b'K' => Some(5),
            b'F' => Some(7),
            _ => None,
        }
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        match bytes.first()? {
            b'S' => Some(ToApp::Show {
                pid: u32::from_le_bytes(word(bytes, 1)?),
                client: Client {
                    x: half(bytes, 5)?,
                    y: half(bytes, 7)?,
                    width: half(bytes, 9)?,
                    height: half(bytes, 11)?,
                },
            }),
            b'H' => Some(ToApp::Hide),
            b'K' => Some(ToApp::Key(i32::from_le_bytes(word(bytes, 1)?))),
            b'F' => Some(ToApp::Folder {
                folder: Folder::from_byte(*bytes.get(1)?)?,
                place: *bytes.get(2)?,
                errno: i32::from_le_bytes(word(bytes, 3)?),
            }),
            _ => None,
        }
    }

    fn encode(&self) -> Encoded {
        match *self {
            ToApp::Show { pid, client } => Encoded::new(b'S')
                .with(&pid.to_le_bytes())
                .with(&client.x.to_le_bytes())
                .with(&client.y.to_le_bytes())
                .with(&client.width.to_le_bytes())
                .with(&client.height.to_le_bytes()),
            ToApp::Hide => Encoded::new(b'H'),
            ToApp::Key(key) => Encoded::new(b'K').with(&key.to_le_bytes()),
            ToApp::Folder {
                folder,
                place,
                errno,
            } => Encoded::new(b'F')
                .with(&[folder as u8, place])
                .with(&errno.to_le_bytes()),
        }
    }
}

impl Message for ToShell {
    fn length(opcode: u8) -> Option<usize> {
        match opcode {
            b's' | b'h' => Some(5),
            b'f' => Some(9),
            b'a' => Some(6),
            _ => None,
        }
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let pid = u32::from_le_bytes(word(bytes, 1)?);
        match bytes.first()? {
            b's' => Some(ToShell::Shown { pid }),
            b'h' => Some(ToShell::Hidden { pid }),
            b'f' => Some(ToShell::Failed {
                pid,
                errno: i32::from_le_bytes(word(bytes, 5)?),
            }),
            b'a' => Some(ToShell::Ask {
                pid,
                folder: Folder::from_byte(*bytes.get(5)?)?,
            }),
            _ => None,
        }
    }

    fn encode(&self) -> Encoded {
        match *self {
            ToShell::Shown { pid } => Encoded::new(b's').with(&pid.to_le_bytes()),
            ToShell::Hidden { pid } => Encoded::new(b'h').with(&pid.to_le_bytes()),
            ToShell::Failed { pid, errno } => Encoded::new(b'f')
                .with(&pid.to_le_bytes())
                .with(&errno.to_le_bytes()),
            ToShell::Ask { pid, folder } => Encoded::new(b'a')
                .with(&pid.to_le_bytes())
                .with(&[folder as u8]),
        }
    }
}

const INBOX_CAP: usize = 64;

/// The messages of the caller's own inbox.
pub struct Inbox<M> {
    bytes: [u8; INBOX_CAP],
    start: usize,
    end: usize,
    message: core::marker::PhantomData<M>,
}

impl<M: Message> Inbox<M> {
    pub const fn new() -> Self {
        Inbox {
            bytes: [0; INBOX_CAP],
            start: 0,
            end: 0,
            message: core::marker::PhantomData,
        }
    }

    /// The next message, reading more bytes with `receive` when needed (it
    /// answers like `userlib::ipc_recv`). `None` once the inbox is empty.
    /// Bytes that start no message are skipped.
    pub fn next(&mut self, receive: impl FnMut(&mut [u8]) -> i64) -> Option<M> {
        let mut budget = usize::MAX;
        self.next_within(&mut budget, receive)
    }

    /// [`Inbox::next`], reading at most `budget` bytes more, which it counts
    /// down. Also `None` when there is no budget left; the inbox may have more
    /// then, so half a message stays for the next call.
    pub fn next_within(
        &mut self,
        budget: &mut usize,
        mut receive: impl FnMut(&mut [u8]) -> i64,
    ) -> Option<M> {
        loop {
            let pending = &self.bytes[self.start..self.end];
            let length = pending.first().map(|opcode| M::length(*opcode));
            match length {
                Some(None) => self.start += 1,
                Some(Some(length)) if length <= pending.len() => {
                    let message = M::decode(&pending[..length]);
                    self.start += length;
                    if message.is_some() {
                        return message;
                    }
                }
                _ => {
                    self.bytes.copy_within(self.start..self.end, 0);
                    self.end -= self.start;
                    self.start = 0;
                    if *budget == 0 {
                        return None;
                    }
                    let end = self.end.saturating_add(*budget).min(INBOX_CAP);
                    let room = &mut self.bytes[self.end..end];
                    let received = usize::try_from(receive(room)).unwrap_or(0).min(room.len());
                    if received == 0 {
                        self.end = 0;
                        return None;
                    }
                    *budget -= received;
                    self.end += received;
                }
            }
        }
    }
}

impl<M: Message> Default for Inbox<M> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: Client = Client {
        x: 4,
        y: 70,
        width: 1272,
        height: 726,
    };
    const TO_APP: [ToApp; 4] = [
        ToApp::Show {
            pid: 0x0102_0304,
            client: CLIENT,
        },
        ToApp::Hide,
        ToApp::Key(0x87),
        ToApp::Key(-1),
    ];
    const TO_SHELL: [ToShell; 3] = [
        ToShell::Shown { pid: 0x0A0B_0C0D },
        ToShell::Hidden { pid: u32::MAX },
        ToShell::Failed { pid: 7, errno: -12 },
    ];

    /// An inbox that hands out at most `step` bytes per read.
    fn source(mut bytes: Vec<u8>, step: usize) -> impl FnMut(&mut [u8]) -> i64 {
        move |out| {
            let count = out.len().min(step).min(bytes.len());
            out[..count].copy_from_slice(&bytes[..count]);
            bytes.drain(..count);
            count as i64
        }
    }

    fn all<M: Message>(bytes: Vec<u8>, step: usize) -> Vec<M> {
        let mut receive = source(bytes, step);
        let mut inbox = Inbox::new();
        std::iter::from_fn(|| inbox.next(&mut receive)).collect()
    }

    #[test]
    fn the_wire_format_is_pinned() {
        assert_eq!(
            TO_APP[0].encode().as_bytes(),
            [b'S', 4, 3, 2, 1, 4, 0, 70, 0, 0xF8, 4, 0xD6, 2]
        );
        assert_eq!(TO_APP[1].encode().as_bytes(), b"H");
        assert_eq!(TO_APP[2].encode().as_bytes(), [b'K', 0x87, 0, 0, 0]);
        assert_eq!(TO_SHELL[0].encode().as_bytes(), [b's', 13, 12, 11, 10]);
        assert_eq!(
            TO_SHELL[2].encode().as_bytes(),
            [b'f', 7, 0, 0, 0, 0xF4, 0xFF, 0xFF, 0xFF]
        );
    }

    #[test]
    fn asking_for_a_folder_and_the_answer_survive_the_wire() {
        for (byte, folder) in (0u8..).zip(Folder::ALL) {
            let ask = ToShell::Ask { pid: 7, folder };
            assert_eq!(ask.encode().as_bytes(), [b'a', 7, 0, 0, 0, byte]);
            assert_eq!(ToShell::decode(ask.encode().as_bytes()), Some(ask));
            let answer = ToApp::Folder {
                folder,
                place: 1,
                errno: -13,
            };
            let bytes = answer.encode();
            assert_eq!(bytes.as_bytes(), [b'F', byte, 1, 0xF3, 0xFF, 0xFF, 0xFF]);
            assert_eq!(ToApp::decode(bytes.as_bytes()), Some(answer));
        }
        assert_eq!(ToShell::decode(&[b'a', 7, 0, 0, 0, 2]), None);
    }

    #[test]
    fn messages_survive_any_split_and_many_more_than_the_buffer() {
        for step in 1..=INBOX_CAP {
            let bytes = |count: usize| -> Vec<u8> {
                (0..count)
                    .flat_map(|at| TO_APP[at % 4].encode().as_bytes().to_vec())
                    .collect()
            };
            let got: Vec<ToApp> = all(bytes(41), step);
            assert_eq!(got.len(), 41);
            assert!(got.iter().enumerate().all(|(at, m)| *m == TO_APP[at % 4]));

            let bytes = TO_SHELL
                .iter()
                .flat_map(|m| m.encode().as_bytes().to_vec())
                .collect();
            assert_eq!(all::<ToShell>(bytes, step), TO_SHELL);
        }
    }

    #[test]
    fn garbage_is_skipped() {
        let mut bytes = vec![0, 0xFF, b'z'];
        bytes.extend(TO_SHELL[1].encode().as_bytes());
        // The other direction's opcodes are unknown here.
        bytes.extend(b"HK");
        bytes.extend(TO_SHELL[2].encode().as_bytes());
        assert_eq!(all::<ToShell>(bytes, 64), TO_SHELL[1..]);
    }

    /// Wherever the budget ends, the next call goes on from there.
    #[test]
    fn a_budget_cuts_no_message() {
        let bytes: Vec<u8> = (0..40)
            .flat_map(|at| TO_SHELL[at % 3].encode().as_bytes().to_vec())
            .collect();
        for each in 1..=bytes.len() {
            let mut receive = source(bytes.clone(), 64);
            let mut inbox = Inbox::<ToShell>::new();
            let mut got = Vec::new();
            for _ in 0..bytes.len().div_ceil(each) {
                let mut budget = each;
                got.extend(std::iter::from_fn(|| {
                    inbox.next_within(&mut budget, &mut receive)
                }));
                assert!(budget < each);
            }
            assert_eq!(got.len(), 40, "{each}");
            assert!(got.iter().enumerate().all(|(at, m)| *m == TO_SHELL[at % 3]));
        }
    }

    /// Half a message at the end of the inbox does not eat the next one.
    #[test]
    fn half_a_message_is_dropped_when_the_inbox_is_empty() {
        let mut inbox = Inbox::<ToShell>::new();
        assert_eq!(inbox.next(source(vec![b'f', 1, 2], 64)), None);
        let bytes = TO_SHELL[0].encode().as_bytes().to_vec();
        assert_eq!(inbox.next(source(bytes, 64)), Some(TO_SHELL[0]));
        assert_eq!(inbox.next(|_| -13), None);
    }
}
