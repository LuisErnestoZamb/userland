//! Ring-3 SSH transport crypto (D-57 increment 1).
//!
//! A faithful port of `kernel/src/ssh/transport.rs`'s cipher glue and
//! KDF wrappers onto the same audited crates, so the ring-3 service and
//! the ring-0 sshd negotiate identical keys. This module is what proves
//! the `x25519-dalek`, `ed25519-dalek`, `sha2`, `hmac`, `aes` and `ctr`
//! dependency sets link into a **ring-3** ELF, not just the kernel.

use aes::cipher::{KeyIvInit, StreamCipher};
use aes::{Aes128, Aes256};
use ctr::Ctr128BE;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use ssh_wire::PacketProtector;
use userlib as sys;

/// Copy `bytes` into `buf` as printable ASCII; raw wire bytes never reach
/// the console.
pub fn sanitize<'a>(bytes: &[u8], buf: &'a mut [u8]) -> &'a str {
    let n = bytes.len().min(buf.len());
    for (slot, &b) in buf[..n].iter_mut().zip(&bytes[..n]) {
        *slot = if b.is_ascii_graphic() || b == b' ' {
            b
        } else {
            b'?'
        };
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("?")
}

/// Fill from the kernel's seeded CSPRNG (syscall 45).
///
/// A short fill is a refusal, never a silent zero (or partially random)
/// secret: the returned error must reach the session's drop path, so the
/// connection is torn down instead of keyed from a buffer the kernel did
/// not write. `Result` is `#[must_use]`, so a caller cannot forget it.
pub fn fill_random(buf: &mut [u8]) -> Result<(), &'static str> {
    let n = sys::random_bytes(buf);
    if n != buf.len() as i64 {
        return Err("kernel CSPRNG returned a short fill");
    }
    Ok(())
}

/// Feed `bytes` into the exchange hash as an RFC4251 `string`.
pub fn hash_string(hasher: &mut Sha256, bytes: &[u8]) {
    let n = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    hasher.update(n.to_be_bytes());
    hasher.update(bytes);
}

/// One negotiated cipher direction as AES-CTR (continuous keystream).
pub enum AesCtr {
    C128(Ctr128BE<Aes128>),
    C256(Ctr128BE<Aes256>),
}

impl AesCtr {
    fn new(key: &[u8], iv: &[u8]) -> Option<Self> {
        match key.len() {
            16 => Ctr128BE::<Aes128>::new_from_slices(key, iv)
                .ok()
                .map(Self::C128),
            32 => Ctr128BE::<Aes256>::new_from_slices(key, iv)
                .ok()
                .map(Self::C256),
            _ => None,
        }
    }

    fn apply(&mut self, buf: &mut [u8]) {
        match self {
            Self::C128(c) => c.apply_keystream(buf),
            Self::C256(c) => c.apply_keystream(buf),
        }
    }
}

/// One direction's live keys (RFC4253 §7.2 output + §6.4 MAC).
pub struct Direction {
    ctr: AesCtr,
    mac_key: [u8; 32],
}

/// Build a [`Direction`] from its derived key/IV. Every length comes from
/// our own KDF, so a rejection is a bug on our side.
pub fn direction(key: &[u8], iv: &[u8], mac_key: [u8; 32]) -> Option<Direction> {
    AesCtr::new(key, iv).map(|ctr| Direction { ctr, mac_key })
}

impl PacketProtector for Direction {
    fn block_size(&self) -> usize {
        ssh_wire::ENC_BLOCK
    }

    fn open(&mut self, buf: &mut [u8]) {
        self.ctr.apply(buf);
    }

    fn seal(&mut self, buf: &mut [u8]) {
        self.ctr.apply(buf);
    }

    fn tag(&mut self, seq: u32, packet: &[u8]) -> [u8; ssh_wire::TAG_LEN] {
        let mut mac = match Hmac::<Sha256>::new_from_slice(&self.mac_key) {
            Ok(mac) => mac,
            Err(_) => Hmac::<Sha256>::new_from_slice(&[0u8; 32]).expect("32-byte HMAC key"),
        };
        mac.update(&seq.to_be_bytes());
        mac.update(packet);
        mac.finalize().into_bytes().into()
    }
}

/// Every key material byte from one key exchange.
pub struct Derived {
    pub iv_c2s: [u8; 16],
    pub iv_s2c: [u8; 16],
    pub key_c2s: [u8; 32],
    pub key_s2c: [u8; 32],
    pub mac_c2s: [u8; 32],
    pub mac_s2c: [u8; 32],
    pub key_len_c2s: usize,
    pub key_len_s2c: usize,
}

/// RFC4253 §7.2 with `HASH = SHA-256`, fed to the audited `sha2` crate.
pub fn kdf_checked(
    letter: u8,
    k: &[u8],
    h: &[u8],
    out: &mut [u8],
) -> Result<(), ssh_wire::KdfError> {
    let hash = |data: &[u8]| -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finalize().into()
    };
    ssh_wire::kdf(hash, k, h, letter, h, out)
}
