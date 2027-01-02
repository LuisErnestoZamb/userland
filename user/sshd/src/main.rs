//! The SSH server (D-57). It runs in ring 3, over the socket system calls
//! (`sock_open` 73, `sock_bind` 67 … `sock_close2` 72), with the `ssh-wire`
//! codec it shares with the kernel's SSH client.
//!
//! The kernel starts it from the boot module `sshd3`, alone or next to the tab
//! shell. The key block (`host_seed ‖ authorized key`) arrives through ABI 77
//! (`sshd_keys`), once and only for this process. A boot with no `/HOST.BIN`
//! still listens but refuses every session: a loud `SSHD_NO_KEYS`, never a
//! zero host key. Remote commands run in the kernel through ABI 80.
//!
//! Each connection has a thread of its own (`sessions.rs`), so they are served
//! at the same time. Their commands run one after another, because each has the
//! kernel's network stack until it ends.
//!
//! Markers the lanes read: `SSHD_LISTEN_OK` (first listener), `SSHD_ACCEPT_OK`
//! (a completed TCP handshake), `SSHD_KEXINIT_OK` (negotiation),
//! `SSHD_SESSION_OK` (an authenticated `exec` that finished) and
//! `SSHD_INTEROP_OK` (the same, for the real OpenSSH client's user).
//!
//! ## Fail-closed
//!
//! The session's policy: drop the connection
//! with one bounded reason line, never halt the machine. Every receive has
//! a deadline, every buffer a cap, every parser is `ssh-wire`'s
//! (host-tested). `Err(&'static str)` is the only failure type, so no wire
//! byte reaches the console unsanitized.

#![no_std]
#![no_main]

use core::sync::atomic::{AtomicI64, AtomicU8, AtomicU32, Ordering};

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

use userlib as sys;

core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

mod crypto;
mod sessions;

/// The port the server listens on.
const LISTEN_PORT: u16 = 22;
/// Per-receive budget inside a session: a person may be typing a passphrase.
const STEP_DEADLINE_MS: i64 = 10_000;
/// Absolute budget for a whole session (banner → close).
const SESSION_DEADLINE_MS: i64 = 120_000;
const RX_CAP: usize = 4096;
const PAYLOAD_CAP: usize = 1024;
/// Largest `CHANNEL_DATA` body per packet; fits the reply buffer.
const DATA_CHUNK: usize = 256;
const AUTH_ATTEMPTS_MAX: u32 = 3;
const NOISE_MAX: u32 = 32;
const PROBES_MAX: u32 = 16;
/// Connections that have not signed in yet and are served at once, as OpenSSH's
/// `MaxStartups`: strangers must not take the memory of the programs. There is no
/// limit for those that have.
const STRANGERS_MAX: usize = 10;
const CHANNEL_WINDOW: u32 = 64 * 1024;
const MAX_PACKET: u32 = PAYLOAD_CAP as u32;
const SERVER_CHANNEL: u32 = 0;
const SANITIZE_CAP: usize = 200;
/// Largest log line: a sanitized text and what is said about it.
const LINE_CAP: usize = SANITIZE_CAP + 120;
/// The user the OpenSSH interop harness authenticates as; a completed
/// session for it is what `SSHD_INTEROP_OK` means.
const INTEROP_USER: &[u8] = b"reemplazo";
/// Users the authorized key may authenticate as (fail-closed default).
const SERVER_USERS: [&[u8]; 3] = [b"git", INTEROP_USER, b"luis"];

/// One wire failure reason — ours, static, safe to log.
type Wire = Result<(), &'static str>;

/// What one bounded read attempt saw.
enum Chunk {
    Ready(usize),
    Closed,
    Idle,
}

/// A connected TCP socket, addressed only by the opaque fd the kernel
/// handed `sock_accept`. No kernel object crosses this boundary.
struct Tcp {
    fd: i64,
}

impl Tcp {
    fn send_all(&self, data: &[u8]) -> Wire {
        let mut step = Step::begin(i64::MAX);
        let mut sent = 0usize;
        while sent < data.len() {
            let n = sys::sock_send2(self.fd, &data[sent..]);
            match n {
                n if n > 0 => sent += n as usize,
                _ if n == sys::EAGAIN => step.idle("tcp send timeout")?,
                _ => return Err("tcp send rejected (connection lost)"),
            }
        }
        Ok(())
    }

    fn recv(&self, dst: &mut [u8]) -> Chunk {
        let n = sys::sock_recv2(self.fd, dst);
        if n > 0 {
            Chunk::Ready(n as usize)
        } else if n == 0 {
            Chunk::Closed
        } else {
            // `-11` EAGAIN (nothing yet) and any other refusal are both
            // "no bytes this poll"; the caller's deadline bounds the wait.
            Chunk::Idle
        }
    }
}

fn now() -> i64 {
    sys::time()
}

/// Remote commands that were given to the kernel and have not ended.
static COMMANDS: AtomicU32 = AtomicU32::new(0);
/// When the last one ended.
static COMMAND_ENDED: AtomicI64 = AtomicI64::new(0);

/// The time of one wait for the peer. While a command of another session has the
/// kernel's network stack, no byte of the peer can arrive, so the step starts
/// again. The session's own deadline does not move.
struct Step {
    until: i64,
    session_deadline: i64,
}

impl Step {
    fn begin(session_deadline: i64) -> Self {
        Self {
            until: now() + STEP_DEADLINE_MS,
            session_deadline,
        }
    }

    /// Nothing came: let the others run, or give up with `timeout`.
    fn idle(&mut self, timeout: &'static str) -> Wire {
        let blocked_until = if COMMANDS.load(Ordering::Acquire) > 0 {
            now()
        } else {
            COMMAND_ENDED.load(Ordering::Acquire)
        };
        self.until = self.until.max(blocked_until + STEP_DEADLINE_MS);
        if now() > self.until {
            return Err(timeout);
        }
        self.session()?;
        sys::yield_now();
        Ok(())
    }

    fn session(&self) -> Wire {
        if now() > self.session_deadline {
            return Err("session deadline exceeded");
        }
        Ok(())
    }
}

fn say(line: &[u8]) {
    let _ = sys::write(1, line);
}

/// One log line, in one write: another session may print between two.
fn say_line(parts: &[&str]) {
    let mut line = [0u8; LINE_CAP];
    let mut len = 0;
    for byte in parts.iter().flat_map(|part| part.bytes()) {
        // ASCII only, so that a cut line is text too. The last place is for the
        // line feed.
        if len < LINE_CAP - 1 && byte.is_ascii() {
            line[len] = byte;
            len += 1;
        }
    }
    line[len] = b'\n';
    say(&line[..=len]);
}

/// One log line about a peer-supplied user name, sanitized.
fn say_user(before: &str, user: &[u8], after: &str) {
    let mut buf = [0u8; SANITIZE_CAP];
    say_line(&[before, crypto::sanitize(user, &mut buf), after]);
}

/// Adapt the fallible kernel CSPRNG to `ssh-wire`'s infallible padding
/// filler. A refusal sets the flag; the caller checks it and drops the
/// connection, so a short read can never ship a packet built on it.
fn pad_filler(ok: &mut bool) -> impl FnMut(&mut [u8]) + '_ {
    move |pad| {
        if crypto::fill_random(pad).is_err() {
            *ok = false;
        }
    }
}

/// Frame one plaintext packet and send it.
fn send_plain(tcp: &Tcp, payload: &[u8]) -> Wire {
    let mut buf = [0u8; 512];
    let mut pad_ok = true;
    let Some(n) = ssh_wire::encode_packet(
        payload,
        ssh_wire::BLOCK_SIZE,
        pad_filler(&mut pad_ok),
        &mut buf,
    ) else {
        return Err("outgoing packet does not fit");
    };
    if !pad_ok {
        return Err("kernel CSPRNG returned a short fill");
    }
    tcp.send_all(&buf[..n])
}

/// Wait for the client banner, copying any pipelined bytes into `rx`.
fn recv_banner(
    tcp: &Tcp,
    line: &mut [u8; ssh_wire::BANNER_MAX],
    rx: &mut [u8],
    session_deadline: i64,
) -> Result<(usize, usize), &'static str> {
    let mut got = 0usize;
    let mut step = Step::begin(session_deadline);
    loop {
        step.session()?;
        match tcp.recv(&mut line[got..]) {
            Chunk::Ready(n) => got += n,
            Chunk::Closed => return Err("connection closed before the client banner"),
            Chunk::Idle => step.idle("timeout waiting for the client banner")?,
        }
        match ssh_wire::decode_banner(&line[..got]) {
            ssh_wire::BannerStep::Incomplete => {}
            ssh_wire::BannerStep::Failed(_) => {
                return Err("malformed client banner");
            }
            ssh_wire::BannerStep::Done { consumed, ident } => {
                let ident_len = ident.len();
                let mut sbuf = [0u8; SANITIZE_CAP];
                let printable = crypto::sanitize(ident, &mut sbuf);
                say_line(&["sshd: client banner: ", printable]);
                let leftover = got - consumed;
                let Some(dst) = rx.get_mut(..leftover) else {
                    return Err("banner leftover exceeds the receive buffer");
                };
                dst.copy_from_slice(&line[consumed..got]);
                return Ok((ident_len, leftover));
            }
        }
    }
}

fn consume_plain(rx: &mut [u8], got: &mut usize, consumed: usize) {
    rx.copy_within(consumed..*got, 0);
    *got -= consumed;
}

/// Wait for one plaintext (pre-`NEWKEYS`) packet with a per-step deadline.
fn recv_plain(
    tcp: &Tcp,
    rx: &mut [u8],
    got: &mut usize,
    session_deadline: i64,
) -> Result<(usize, usize, usize), &'static str> {
    let mut step = Step::begin(session_deadline);
    loop {
        match ssh_wire::decode_packet_block(&rx[..*got], ssh_wire::BLOCK_SIZE) {
            ssh_wire::PacketStep::Done { consumed, payload } => {
                return Ok((5, 5 + payload.len(), consumed));
            }
            ssh_wire::PacketStep::Incomplete => {
                if *got >= rx.len() {
                    return Err("plaintext packet exceeds the receive buffer");
                }
            }
            ssh_wire::PacketStep::Failed(_) => return Err("malformed plaintext packet"),
        }
        step.session()?;
        match tcp.recv(&mut rx[*got..]) {
            Chunk::Ready(n) => *got += n,
            Chunk::Closed => return Err("connection closed mid-handshake"),
            Chunk::Idle => step.idle("timeout waiting for a plaintext packet")?,
        }
    }
}

/// One authenticated connection's live wire state.
struct Conn<'a, 'b> {
    tcp: &'a Tcp,
    tx_dir: &'a mut crypto::Direction,
    rx_dir: &'a mut crypto::Direction,
    enc_rx: &'a mut ssh_wire::EncryptedRx<'b>,
    seq_tx: &'a mut u32,
    seq_rx: &'a mut u32,
    session_deadline: i64,
    /// The client asked for a restart, which is for after the connection.
    restart: &'a mut bool,
}

impl Conn<'_, '_> {
    fn send(&mut self, payload: &[u8]) -> Wire {
        let mut buf = [0u8; 512];
        let mut pad_ok = true;
        let Some(n) = ssh_wire::seal_packet(
            payload,
            pad_filler(&mut pad_ok),
            self.tx_dir,
            *self.seq_tx,
            &mut buf,
        ) else {
            return Err("sealed outgoing packet does not fit");
        };
        if !pad_ok {
            return Err("kernel CSPRNG returned a short fill");
        }
        self.tcp.send_all(&buf[..n])?;
        *self.seq_tx += 1;
        Ok(())
    }

    fn recv_into(&mut self, out: &mut [u8]) -> Result<usize, &'static str> {
        let (s, e) = self.recv()?;
        let bytes = self.enc_rx.bytes();
        let Some(p) = bytes.get(s..e) else {
            return Err("encrypted payload range out of bounds");
        };
        let Some(dst) = out.get_mut(..p.len()) else {
            return Err("encrypted payload exceeds the copy buffer");
        };
        dst.copy_from_slice(p);
        let len = p.len();
        self.enc_rx.consume();
        Ok(len)
    }

    fn recv(&mut self) -> Result<(usize, usize), &'static str> {
        let mut step = Step::begin(self.session_deadline);
        loop {
            match self.enc_rx.next(self.rx_dir, *self.seq_rx) {
                Ok(Some(range)) => {
                    *self.seq_rx += 1;
                    return Ok(range);
                }
                Ok(None) => {}
                Err(ssh_wire::OpenError::MacMismatch) => {
                    return Err("encrypted packet MAC mismatch");
                }
                Err(ssh_wire::OpenError::Full) | Err(ssh_wire::OpenError::TooLarge) => {
                    return Err("encrypted packet exceeds the receive buffer");
                }
                Err(ssh_wire::OpenError::Packet(_)) => return Err("malformed encrypted packet"),
            }
            step.session()?;
            let n = match self.enc_rx.spare() {
                Ok(space) => match self.tcp.recv(space) {
                    Chunk::Ready(n) => Some(n),
                    Chunk::Closed => return Err("connection closed"),
                    Chunk::Idle => None,
                },
                Err(_) => return Err("receive buffer full before the packet completed"),
            };
            match n {
                Some(n) if n > 0 => self.enc_rx.commit(n),
                _ => step.idle("timeout waiting for an encrypted packet")?,
            }
        }
    }
}

fn choice(choice: Option<&'static str>) -> &'static [u8] {
    match choice {
        Some(name) => name.as_bytes(),
        None => b"(none)",
    }
}

/// Handle one `SSH_MSG_USERAUTH_REQUEST`. Sends the answer; never halts.
fn auth_request(
    wire: &mut Conn<'_, '_>,
    payload: &[u8],
    session_id: &[u8; 32],
    client_key: &[u8; 32],
) -> Result<AuthOutcome, &'static str> {
    let req =
        ssh_wire::parse_userauth_request(payload).map_err(|_| "malformed USERAUTH_REQUEST")?;
    if req.service != ssh_wire::AUTH_SERVICE {
        return Err("USERAUTH_REQUEST named a different service");
    }
    if !SERVER_USERS.contains(&req.user) {
        say_user(
            "sshd: user ",
            req.user,
            " is not one of the server accounts",
        );
        send_failure(wire)?;
        return Ok(AuthOutcome::Rejected);
    }
    if req.method == b"none" {
        say(b"sshd: auth method none refused (publickey only)\n");
        send_failure(wire)?;
        return Ok(AuthOutcome::Rejected);
    }
    let key = ssh_wire::parse_ed25519_key_blob(req.key_blob)
        .map_err(|_| "publickey request carried a malformed key blob")?;
    if !ssh_wire::ct_eq(&key, client_key) {
        say_user("sshd: user ", req.user, ": key is not in authorized_keys");
        send_failure(wire)?;
        return Ok(AuthOutcome::Rejected);
    }
    if !req.has_signature {
        let mut buf = [0u8; 128];
        let Some(n) = ssh_wire::userauth_pk_ok_payload(req.key_blob, &mut buf) else {
            return Err("PK_OK does not fit its buffer");
        };
        wire.send(&buf[..n])?;
        return Ok(AuthOutcome::ProbeAccepted);
    }
    let mut signed = [0u8; 4 + 32 + PAYLOAD_CAP];
    let Some(n) = ssh_wire::userauth_signed_data(session_id, req.signed_prefix, &mut signed) else {
        return Err("signed-data buffer is too small");
    };
    let Ok(sig) = ssh_wire::parse_ed25519_signature_blob(req.signature) else {
        return Err("publickey request carried a malformed signature blob");
    };
    let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&key) else {
        return Err("authorized key is not a valid ed25519 key");
    };
    use ed25519_dalek::Verifier;
    if vk
        .verify(&signed[..n], &ed25519_dalek::Signature::from_bytes(&sig))
        .is_err()
    {
        say(b"sshd: publickey signature does not verify\n");
        send_failure(wire)?;
        return Ok(AuthOutcome::Rejected);
    }
    let mut buf = [0u8; 8];
    let Some(n) = ssh_wire::userauth_success_payload(&mut buf) else {
        return Err("USERAUTH_SUCCESS does not fit");
    };
    wire.send(&buf[..n])?;
    say_user(
        "sshd: user ",
        req.user,
        ": authenticated with publickey (ssh-ed25519)",
    );
    Ok(AuthOutcome::Accepted)
}

enum AuthOutcome {
    Accepted,
    Rejected,
    ProbeAccepted,
}

fn send_failure(wire: &mut Conn<'_, '_>) -> Wire {
    let mut buf = [0u8; 64];
    let Some(n) = ssh_wire::userauth_failure_payload(b"publickey", false, &mut buf) else {
        return Err("USERAUTH_FAILURE does not fit");
    };
    wire.send(&buf[..n])
}

/// The one session channel: open, one `exec`, run it, reply.
fn channel_phase(wire: &mut Conn<'_, '_>) -> Result<(), &'static str> {
    let mut payload = [0u8; PAYLOAD_CAP];
    let mut buf = [0u8; 512];
    let mut noise = 0u32;

    let plen = wire.recv_into(&mut payload)?;
    let (client_channel, client_window, client_max_packet) = {
        let p = &payload[..plen];
        if p.first() != Some(&ssh_wire::SSH_MSG_CHANNEL_OPEN) {
            return Err("expected CHANNEL_OPEN after authentication");
        }
        let open = ssh_wire::parse_channel_open(p).map_err(|_| "malformed CHANNEL_OPEN")?;
        if open.channel_type != b"session" {
            return Err("CHANNEL_OPEN type is not session");
        }
        (open.sender_channel, open.initial_window, open.max_packet)
    };
    // RFC4254 §5: every message below names the *recipient's* channel, so the
    // replies carry `client_channel`; `SERVER_CHANNEL` is what the client uses.
    let Some(n) = ssh_wire::channel_open_confirmation_payload(
        client_channel,
        SERVER_CHANNEL,
        CHANNEL_WINDOW,
        MAX_PACKET,
        &mut buf,
    ) else {
        return Err("CHANNEL_OPEN_CONFIRMATION does not fit");
    };
    wire.send(&buf[..n])?;

    let mut command = [0u8; ssh_wire::EXEC_COMMAND_MAX];
    let command_len;
    let want_reply;
    let mut tolerated = 0u32;
    loop {
        let plen = wire.recv_into(&mut payload)?;
        let p = &payload[..plen];
        let Some(&msg) = p.first() else {
            return Err("empty channel payload");
        };
        match msg {
            ssh_wire::SSH_MSG_CHANNEL_REQUEST => {
                let req =
                    ssh_wire::parse_channel_request(p).map_err(|_| "malformed CHANNEL_REQUEST")?;
                if req.recipient_channel != SERVER_CHANNEL {
                    return Err("channel request names another channel");
                }
                if req.request_type != b"exec" {
                    if req.want_reply {
                        let Some(n) = ssh_wire::channel_number_payload(
                            ssh_wire::SSH_MSG_CHANNEL_FAILURE,
                            client_channel,
                            &mut buf,
                        ) else {
                            return Err("CHANNEL_FAILURE does not fit");
                        };
                        wire.send(&buf[..n])?;
                    }
                } else {
                    let Some(dst) = command.get_mut(..req.exec_command.len()) else {
                        return Err("exec command exceeds the handler buffer");
                    };
                    dst.copy_from_slice(req.exec_command);
                    command_len = req.exec_command.len();
                    want_reply = req.want_reply;
                    break;
                }
            }
            ssh_wire::SSH_MSG_CHANNEL_WINDOW_ADJUST | ssh_wire::SSH_MSG_CHANNEL_EOF => {
                tolerated += 1;
                if tolerated > 64 {
                    return Err("too many non-progress channel messages before exec");
                }
            }
            ssh_wire::SSH_MSG_IGNORE
            | ssh_wire::SSH_MSG_DEBUG
            | ssh_wire::SSH_MSG_UNIMPLEMENTED => {
                noise += 1;
                if noise > NOISE_MAX {
                    return Err("too many IGNORE/DEBUG messages");
                }
            }
            _ => return Err("unexpected message before exec"),
        }
    }

    if want_reply {
        let Some(n) = ssh_wire::channel_number_payload(
            ssh_wire::SSH_MSG_CHANNEL_SUCCESS,
            client_channel,
            &mut buf,
        ) else {
            return Err("CHANNEL_SUCCESS does not fit");
        };
        wire.send(&buf[..n])?;
    }
    let mut sbuf = [0u8; SANITIZE_CAP];
    let text = crypto::sanitize(&command[..command_len], &mut sbuf);
    say_line(&["sshd: exec request: ", text]);
    let mut out = [0u8; sys::SSHD_EXEC_OUT_CAP];
    let (out_len, status) = if command[..command_len].trim_ascii() == RESTART {
        // Later: the client has to hear the end of its session first.
        *wire.restart = true;
        const TEXT: &[u8] = b"restarting\n";
        out[..TEXT.len()].copy_from_slice(TEXT);
        (TEXT.len(), 0)
    } else {
        run_command(wire.tcp.fd, &command[..command_len], &mut out)
    };
    // Never exceed the credit the client opened with (RFC4254 §5.2). OpenSSH
    // opens with about 2 MB, so a reply that does not fit is an error.
    if out_len > client_window as usize {
        return Err("exec output exceeds the client's window");
    }

    let encode = if is_failed_read(&command[..command_len], status) {
        ssh_wire::channel_stderr_payload
    } else {
        ssh_wire::channel_data_payload
    };
    let mut sent = 0usize;
    while sent < out_len {
        let chunk = (out_len - sent)
            .min(client_max_packet as usize)
            .min(DATA_CHUNK);
        let Some(n) = encode(client_channel, &out[sent..sent + chunk], &mut buf) else {
            return Err("exec output does not fit the channel data packet");
        };
        wire.send(&buf[..n])?;
        sent += chunk;
    }
    let Some(n) =
        ssh_wire::channel_number_payload(ssh_wire::SSH_MSG_CHANNEL_EOF, client_channel, &mut buf)
    else {
        return Err("CHANNEL_EOF does not fit");
    };
    wire.send(&buf[..n])?;
    let Some(n) = ssh_wire::channel_exit_status_payload(client_channel, status, &mut buf) else {
        return Err("exit-status does not fit");
    };
    wire.send(&buf[..n])?;
    let Some(n) =
        ssh_wire::channel_number_payload(ssh_wire::SSH_MSG_CHANNEL_CLOSE, client_channel, &mut buf)
    else {
        return Err("CHANNEL_CLOSE does not fit");
    };
    wire.send(&buf[..n])?;

    let mut tolerated = 0u32;
    loop {
        let plen = wire.recv_into(&mut payload)?;
        let p = &payload[..plen];
        match p.first() {
            Some(&ssh_wire::SSH_MSG_CHANNEL_CLOSE) => return Ok(()),
            Some(&ssh_wire::SSH_MSG_CHANNEL_EOF)
            | Some(&ssh_wire::SSH_MSG_CHANNEL_WINDOW_ADJUST) => {
                tolerated += 1;
                if tolerated > 64 {
                    return Err("too many non-progress messages while closing");
                }
            }
            Some(&ssh_wire::SSH_MSG_IGNORE)
            | Some(&ssh_wire::SSH_MSG_DEBUG)
            | Some(&ssh_wire::SSH_MSG_UNIMPLEMENTED) => {
                noise += 1;
                if noise > NOISE_MAX {
                    return Err("too many IGNORE/DEBUG messages");
                }
            }
            _ => return Err("expected CHANNEL_CLOSE"),
        }
    }
}

/// Is the output the message of an `ls` or a `cat` that failed? That goes to the
/// client's stderr; the kernel gives no names or bytes with it.
fn is_failed_read(command: &[u8], status: u32) -> bool {
    let name = command.trim_ascii().split(|byte| *byte == b' ').next();
    status != 0 && matches!(name, Some(b"ls" | b"cat"))
}

/// Run one command. `echo` is answered here; the rest of the list lives in the
/// kernel behind `sshd_exec`, reached only from an authenticated session.
/// Returns `(output length, exit status)`.
fn run_command(conn: i64, command: &[u8], out: &mut [u8; sys::SSHD_EXEC_OUT_CAP]) -> (usize, u32) {
    if let Some(args) = command.trim_ascii().strip_prefix(b"echo")
        && (args.is_empty() || args[0] == b' ')
    {
        let msg = args.trim_ascii_start();
        let len = msg.len().min(out.len() - 1);
        out[..len].copy_from_slice(&msg[..len]);
        out[len] = b'\n';
        return (len + 1, 0);
    }
    let ret = in_kernel(conn, command, out);
    if ret < 0 {
        const REFUSED: &[u8] = b"sshd: the kernel refused the command\n";
        out[..REFUSED.len()].copy_from_slice(REFUSED);
        return (REFUSED.len(), 126);
    }
    let len = (ret as u32 as usize).min(out.len());
    (len, (ret >> 32) as u32)
}

/// The command that ends the machine.
const RESTART: &[u8] = b"reboot";

/// Give the kernel one command of an authenticated session, which has the
/// connection `conn`. It waits for those of the other sessions.
fn in_kernel(conn: i64, command: &[u8], out: &mut [u8; sys::SSHD_EXEC_OUT_CAP]) -> i64 {
    let until = now() + SESSION_DEADLINE_MS;
    COMMANDS.fetch_add(1, Ordering::AcqRel);
    let ret = loop {
        let ret = sys::sshd_exec(command, out, conn);
        // `EAGAIN`: nothing ran, somebody else has what it needs.
        if ret != sys::EAGAIN || now() > until {
            break ret;
        }
        sys::yield_now();
    };
    COMMAND_ENDED.store(now(), Ordering::Release);
    COMMANDS.fetch_sub(1, Ordering::AcqRel);
    ret
}

/// Restart the machine for a client that asked for it. Its connection is closed.
fn restart() {
    let mut out = [0u8; sys::SSHD_EXEC_OUT_CAP];
    let _ = in_kernel(-1, RESTART, &mut out);
    say(b"sshd: the kernel refused the restart\n");
}

/// The whole server-side session. `Ok(interop)` only after an
/// authenticated `exec` finished; `interop` is true exactly when the user
/// was [`INTEROP_USER`]. `authenticated` is called once the client is, and
/// `restart` is set when it asked for one, also if the session fails later.
fn session(
    tcp: &Tcp,
    keys: &Keys,
    authenticated: impl FnOnce(),
    restart: &mut bool,
) -> Result<bool, &'static str> {
    let signing = SigningKey::from_bytes(&keys.host_seed);
    let mut host_key_blob = [0u8; ssh_wire::ED25519_KEY_BLOB_LEN];
    let Some(host_key_blob_len) =
        ssh_wire::ed25519_key_blob(&signing.verifying_key().to_bytes(), &mut host_key_blob)
    else {
        return Err("host key blob does not fit");
    };
    let host_key_blob = &host_key_blob[..host_key_blob_len];

    let mut rx = [0u8; RX_CAP];
    let session_deadline = now() + SESSION_DEADLINE_MS;

    tcp.send_all(ssh_wire::OUR_BANNER)?;
    let mut cookie = [0u8; 16];
    crypto::fill_random(&mut cookie)?;
    let mut kexinit_wire = [0u8; ssh_wire::KEXINIT_WIRE_MAX];
    let kexinit_len = match ssh_wire::encode_kexinit_server(&cookie, &mut kexinit_wire) {
        Some(n) => n,
        None => return Err("server KEXINIT does not fit its buffer"),
    };
    tcp.send_all(&kexinit_wire[..kexinit_len])?;
    let mut seq_tx = 1u32;
    let mut seq_rx = 0u32;

    let mut line = [0u8; ssh_wire::BANNER_MAX];
    let (ident_len, leftover) = recv_banner(tcp, &mut line, &mut rx, session_deadline)?;
    let mut got = leftover;
    let mut xh = Sha256::new();
    crypto::hash_string(&mut xh, &line[..ident_len]);
    let v_s = ssh_wire::OUR_BANNER
        .strip_suffix(b"\r\n")
        .unwrap_or(ssh_wire::OUR_BANNER);
    crypto::hash_string(&mut xh, v_s);

    let i_s = match ssh_wire::decode_packet(&kexinit_wire[..kexinit_len]) {
        ssh_wire::PacketStep::Done { payload, .. } => payload,
        _ => return Err("server KEXINIT does not decode (encoder bug)"),
    };

    let (s, e, used) = recv_plain(tcp, &mut rx, &mut got, session_deadline)?;
    let negotiated = {
        let Some(payload) = rx.get(s..e) else {
            return Err("KEXINIT payload range out of bounds");
        };
        let client = ssh_wire::parse_kexinit(payload).map_err(|_| "malformed client KEXINIT")?;
        crypto::hash_string(&mut xh, payload);
        crypto::hash_string(&mut xh, i_s);
        let negotiated = ssh_wire::intersect_as_server(&client);
        if ssh_wire::check_must_have(&negotiated).is_err() {
            return Err("algorithm negotiation failed");
        }
        let mut a = [0u8; 64];
        let mut b = [0u8; 64];
        let kex = crypto::sanitize(choice(negotiated.kex), &mut a);
        let enc = crypto::sanitize(choice(negotiated.enc_c2s), &mut b);
        say_line(&["sshd: negotiated kex/enc: ", kex, " / ", enc]);
        say(b"SSHD_KEXINIT_OK\n");
        negotiated
    };
    consume_plain(&mut rx, &mut got, used);
    seq_rx += 1;

    let (s, e, used) = recv_plain(tcp, &mut rx, &mut got, session_deadline)?;
    let (derived, session_id) = {
        let Some(payload) = rx.get(s..e) else {
            return Err("KEXDH_INIT payload range out of bounds");
        };
        let e_pub = ssh_wire::parse_kexdh_init(payload).map_err(|_| "malformed KEXDH_INIT")?;
        let mut priv_bytes = [0u8; 32];
        crypto::fill_random(&mut priv_bytes)?;
        let secret = StaticSecret::from(priv_bytes);
        priv_bytes.fill(0);
        let f = *PublicKey::from(&secret).as_bytes();
        let shared = secret.diffie_hellman(&PublicKey::from(e_pub));
        if ssh_wire::ct_eq(shared.as_bytes(), &[0u8; 32]) {
            return Err("all-zero shared secret (small-order client value)");
        }

        crypto::hash_string(&mut xh, host_key_blob);
        crypto::hash_string(&mut xh, &e_pub);
        crypto::hash_string(&mut xh, &f);
        let mut kbuf = [0u8; 40];
        let Some(klen) = ssh_wire::encode_mpint(shared.as_bytes(), &mut kbuf) else {
            return Err("shared secret does not fit the mpint buffer");
        };
        xh.update(&kbuf[..klen]);
        let h: [u8; 32] = xh.finalize().into();

        let signature = signing.sign(&h);
        let mut sig_blob = [0u8; ssh_wire::ED25519_SIG_BLOB_LEN];
        let Some(sig_len) = ssh_wire::ed25519_signature_blob(&signature.to_bytes(), &mut sig_blob)
        else {
            return Err("signature blob does not fit its buffer");
        };
        let mut reply = [0u8; 512];
        let Some(reply_len) =
            ssh_wire::kexdh_reply_payload(host_key_blob, &f, &sig_blob[..sig_len], &mut reply)
        else {
            return Err("KEXDH_REPLY does not fit its buffer");
        };
        send_plain(tcp, &reply[..reply_len])?;
        seq_tx += 1;

        let k = shared.as_bytes();
        let key_len = match negotiated.enc_c2s {
            Some("aes128-ctr") => 16usize,
            _ => return Err("negotiated cipher has no key length"),
        };
        let mut d = crypto::Derived {
            iv_c2s: [0; 16],
            iv_s2c: [0; 16],
            key_c2s: [0; 32],
            key_s2c: [0; 32],
            mac_c2s: [0; 32],
            mac_s2c: [0; 32],
            key_len_c2s: key_len,
            key_len_s2c: key_len,
        };
        for (letter, out) in [
            (b'A', &mut d.iv_c2s[..]),
            (b'B', &mut d.iv_s2c[..]),
            (b'C', &mut d.key_c2s[..key_len]),
            (b'D', &mut d.key_s2c[..key_len]),
            (b'E', &mut d.mac_c2s[..]),
            (b'F', &mut d.mac_s2c[..]),
        ] {
            crypto::kdf_checked(letter, k, &h, out).map_err(|_| "key derivation failed")?;
        }
        (d, h)
    };
    consume_plain(&mut rx, &mut got, used);
    seq_rx += 1;

    send_plain(tcp, &[ssh_wire::SSH_MSG_NEWKEYS])?;
    seq_tx += 1;
    let (s, e, used) = recv_plain(tcp, &mut rx, &mut got, session_deadline)?;
    {
        let Some(payload) = rx.get(s..e) else {
            return Err("NEWKEYS payload range out of bounds");
        };
        if payload != [ssh_wire::SSH_MSG_NEWKEYS] {
            return Err("expected a bare SSH_MSG_NEWKEYS from the client");
        }
    }
    consume_plain(&mut rx, &mut got, used);
    seq_rx += 1;

    let mut tx_dir = crypto::direction(
        &derived.key_s2c[..derived.key_len_s2c],
        &derived.iv_s2c,
        derived.mac_s2c,
    )
    .ok_or("AES-CTR rejected the s2c key/IV")?;
    let mut rx_dir = crypto::direction(
        &derived.key_c2s[..derived.key_len_c2s],
        &derived.iv_c2s,
        derived.mac_c2s,
    )
    .ok_or("AES-CTR rejected the c2s key/IV")?;
    let mut enc_rx = ssh_wire::EncryptedRx::new(&mut rx[..], got);

    let mut wire = Conn {
        tcp,
        tx_dir: &mut tx_dir,
        rx_dir: &mut rx_dir,
        enc_rx: &mut enc_rx,
        seq_tx: &mut seq_tx,
        seq_rx: &mut seq_rx,
        session_deadline,
        restart,
    };
    let mut service_accepted = false;
    let mut failures = 0u32;
    let mut probes = 0u32;
    let mut noise = 0u32;
    let user_is_interop;
    let mut payload = [0u8; PAYLOAD_CAP];
    loop {
        let plen = wire.recv_into(&mut payload)?;
        let p = &payload[..plen];
        let Some(&msg) = p.first() else {
            return Err("empty encrypted payload");
        };
        match msg {
            ssh_wire::SSH_MSG_IGNORE
            | ssh_wire::SSH_MSG_DEBUG
            | ssh_wire::SSH_MSG_UNIMPLEMENTED => {
                noise += 1;
                if noise > NOISE_MAX {
                    return Err("too many IGNORE/DEBUG messages");
                }
            }
            ssh_wire::SSH_MSG_KEXINIT => return Err("rekey not supported"),
            ssh_wire::SSH_MSG_SERVICE_REQUEST => {
                if service_accepted {
                    return Err("duplicate SERVICE_REQUEST");
                }
                let name =
                    ssh_wire::parse_service_request(p).map_err(|_| "malformed SERVICE_REQUEST")?;
                if name != b"ssh-userauth" {
                    return Err("SERVICE_REQUEST named an unknown service");
                }
                let mut buf = [0u8; 64];
                let Some(n) = ssh_wire::service_accept_payload(name, &mut buf) else {
                    return Err("SERVICE_ACCEPT does not fit");
                };
                wire.send(&buf[..n])?;
                service_accepted = true;
                // OpenSSH prints this banner: a machine without a serial port
                // has no simpler way to say why a session ended.
                if let Some(reason) = take_failure() {
                    let mut buf = [0u8; 64];
                    let Some(n) = ssh_wire::userauth_banner_payload(reason, &mut buf) else {
                        return Err("the failure banner does not fit");
                    };
                    wire.send(&buf[..n])?;
                }
            }
            ssh_wire::SSH_MSG_USERAUTH_REQUEST => {
                if !service_accepted {
                    return Err("USERAUTH_REQUEST before SERVICE_REQUEST");
                }
                match auth_request(&mut wire, p, &session_id, &keys.client_key)? {
                    AuthOutcome::Rejected => {
                        failures += 1;
                        if failures >= AUTH_ATTEMPTS_MAX {
                            return Err("too many authentication failures");
                        }
                    }
                    AuthOutcome::ProbeAccepted => {
                        probes += 1;
                        if probes > PROBES_MAX {
                            return Err("too many publickey probes");
                        }
                    }
                    AuthOutcome::Accepted => {
                        user_is_interop = ssh_wire::parse_userauth_request(p)
                            .is_ok_and(|r| r.user == INTEROP_USER);
                        break;
                    }
                }
            }
            _ => return Err("unexpected message before authentication"),
        }
    }

    authenticated();
    channel_phase(&mut wire)?;
    Ok(user_is_interop)
}

/// What an unauthenticated client may learn about the previous failure: three
/// fixed texts. The exact reason goes to the log only, because it would tell a
/// stranger which check fired.
const FAILURES: [&[u8]; 3] = [
    b"previous session: timeout\n",
    b"previous session: authentication failed\n",
    b"previous session: protocol error\n",
];

/// One more than the place in [`FAILURES`] of the last failure that no client was
/// told; 0 for none.
static LAST_FAILURE: AtomicU8 = AtomicU8::new(0);

fn keep_failure(reason: &str) {
    let failure = if reason.contains("timeout") || reason.contains("deadline") {
        1
    } else if ["authentication", "publickey", "authorized key", "signature"]
        .iter()
        .any(|word| reason.contains(word))
    {
        2
    } else {
        3
    };
    LAST_FAILURE.store(failure, Ordering::Relaxed);
}

/// The last failure, for the one client that gets it.
fn take_failure() -> Option<&'static [u8]> {
    let failure = LAST_FAILURE.swap(0, Ordering::Relaxed);
    FAILURES.get(usize::from(failure).checked_sub(1)?).copied()
}

/// Print the host key's SHA-256 fingerprint: what an operator compares with
/// the one their client shows.
fn announce_host_key(host_seed: &[u8; 32]) {
    let public = SigningKey::from_bytes(host_seed).verifying_key().to_bytes();
    let mut blob = [0u8; ssh_wire::ED25519_KEY_BLOB_LEN];
    let mut text = [0u8; ssh_wire::FINGERPRINT_LEN];
    let Some(len) = ssh_wire::ed25519_key_blob(&public, &mut blob) else {
        return;
    };
    let digest: [u8; 32] = Sha256::digest(&blob[..len]).into();
    if let Some(n) = ssh_wire::write_fingerprint(&digest, &mut text)
        && let Ok(text) = core::str::from_utf8(&text[..n])
    {
        say_line(&["sshd: host key ssh-ed25519 ", text]);
    }
}

/// The host key's seed, and the one key that may sign in.
struct Keys {
    host_seed: [u8; 32],
    client_key: [u8; 32],
}

/// Serve one accepted connection and close it. Then restart the machine, if an
/// authenticated client asked for that.
fn serve(conn: i64, keys: &Keys, authenticated: impl FnOnce()) {
    let mut wants_restart = false;
    match session(&Tcp { fd: conn }, keys, authenticated, &mut wants_restart) {
        Ok(interop) => {
            say(b"sshd: session complete\n");
            say(b"SSHD_SESSION_OK\n");
            if interop {
                say(b"SSHD_INTEROP_OK\n");
            }
        }
        Err(reason) => {
            keep_failure(reason);
            say_line(&["sshd: session dropped: ", reason]);
        }
    }
    sys::sock_close2(conn);
    if wants_restart {
        restart();
    }
}

/// Open the service's listener. Every failure is fatal for the service: a
/// listener that half-came-up cannot serve, and a silent retry would hide the
/// broken syscall.
fn listen_once() -> i64 {
    let handle = sys::sock_open();
    if handle < 0 {
        say(b"SSHD_OPEN_FAIL\n");
        sys::exit(4);
    }
    let ipv4 = [0u8; 4];
    if sys::sock_bind(handle, &ipv4, LISTEN_PORT) != 0 {
        say(b"SSHD_BIND_FAIL\n");
        sys::exit(5);
    }
    if sys::sock_listen(handle, 1) != 0 {
        say(b"SSHD_LISTEN_FAIL\n");
        sys::exit(6);
    }
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    // D-57 increment 2: the key block arrives through ABI 77 (`sshd_keys`)
    // from the kernel's staged `ServerConfig`. A syscall cannot be folded away
    // by the optimizer the way a plain read of an in-crate zeroed static was,
    // so the service cannot be elided (the increment-1 lesson).
    let mut stage = [0u8; 64];
    let staged = sys::sshd_keys(&mut stage);
    let have_keys = staged == stage.len() as i64 && stage.iter().any(|&b| b != 0);
    if !have_keys {
        // No staged host/client keys: the listener still comes up (that is
        // this increment's proof), but every accepted session is refused
        // rather than served with a predictable zero host key.
        say(b"SSHD_NO_KEYS\n");
    }
    let mut keys = Keys {
        host_seed: [0; 32],
        client_key: [0; 32],
    };
    keys.host_seed.copy_from_slice(&stage[..32]);
    keys.client_key.copy_from_slice(&stage[32..]);
    stage.fill(0);
    if have_keys {
        announce_host_key(&keys.host_seed);
    }

    // One listener for as long as the service runs: each accepted connection has
    // a handle and a thread of its own.
    let listener = listen_once();
    say(b"SSHD_LISTEN_OK\n");
    // SAFETY: `keys` is in the frame of `main`, which never returns, and nobody
    // writes to it any more.
    let mut sessions = unsafe { sessions::Sessions::new(&raw const keys) };
    let mut told_no_memory = false;
    loop {
        sessions.reap();
        // The others wait in the kernel until one of these signs in or ends.
        if sessions.strangers() >= STRANGERS_MAX {
            sys::yield_now();
            continue;
        }
        let conn = sys::sock_accept(listener);
        match conn {
            0.. => {}
            sys::EAGAIN => {
                sys::yield_now();
                continue;
            }
            // The connection waits until other programs give memory back.
            sys::ENOMEM => {
                if !told_no_memory {
                    say(b"sshd: no memory to accept a connection, trying again\n");
                    told_no_memory = true;
                }
                sys::yield_now();
                continue;
            }
            // Anything else means the handle is no longer valid, and
            // spinning on it would serve nobody while reporting healthy.
            _ => {
                say(b"SSHD_ACCEPT_FAIL\n");
                sys::exit(8);
            }
        }
        say(b"SSHD_ACCEPT_OK\n");
        if !have_keys {
            // Fail closed: the listener and the accept are proven, but a
            // session without key material would serve a zero host key.
            sys::sock_close2(conn);
            continue;
        }
        told_no_memory = false;
        while !sessions.start(conn) {
            if !told_no_memory {
                say(b"sshd: no memory to serve a connection, trying again\n");
                told_no_memory = true;
            }
            sys::yield_now();
            sessions.reap();
        }
        told_no_memory = false;
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    say(b"FATAL: sshd ring-3 panic\n");
    if let Some(loc) = info.location() {
        say_line(&[loc.file()]);
    }
    sys::exit(1)
}
