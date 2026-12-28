//! Encryption for the vault, with what Windows itself provides (CNG): AES-256-GCM, which also proves that
//! nothing was changed, and PBKDF2-SHA256 to turn a password into a key. No code of our own does the
//! cryptography.

use crate::error::{invalid, Result};

/// Length of every key.
pub const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// A key, wiped from memory when dropped.
pub struct Key(pub(crate) [u8; KEY_LEN]);

impl Drop for Key {
    fn drop(&mut self) {
        for b in &mut self.0 {
            // SAFETY: a plain write to memory we own; volatile so that it is not left out.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl Key {
    pub fn random() -> Result<Self> {
        let mut k = [0; KEY_LEN];
        imp::random(&mut k)?;
        Ok(Self(k))
    }

    /// From a password. Deliberately slow (`rounds` of SHA-256), so that guessing takes long.
    pub fn from_password(password: &str, salt: &[u8], rounds: u64) -> Result<Self> {
        let mut k = [0; KEY_LEN];
        imp::pbkdf2(password.as_bytes(), salt, rounds, &mut k)?;
        Ok(Self(k))
    }

    /// `plain` encrypted, as nonce, ciphertext and tag.
    pub fn seal(&self, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        imp::random(&mut nonce)?;
        let mut out = Vec::with_capacity(NONCE_LEN + plain.len() + TAG_LEN);
        out.extend_from_slice(&nonce);
        out.resize(NONCE_LEN + plain.len() + TAG_LEN, 0);
        let (head, tail) = out.split_at_mut(NONCE_LEN + plain.len());
        imp::gcm(&self.0, &nonce, plain, &mut head[NONCE_LEN..], tail, true)?;
        Ok(out)
    }

    /// What `seal` made, if it was made with this key and not changed since.
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < NONCE_LEN + TAG_LEN {
            return invalid("The locked file is damaged.");
        }
        let (nonce, rest) = sealed.split_at(NONCE_LEN);
        let (data, tag) = rest.split_at(rest.len() - TAG_LEN);
        let mut plain = vec![0; data.len()];
        let mut tag = tag.to_vec();
        imp::gcm(&self.0, nonce, data, &mut plain, &mut tag, false)?;
        Ok(plain)
    }
}

pub fn random_bytes(n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0; n];
    imp::random(&mut b)?;
    Ok(b)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::OnceLock;
    use windows::Win32::Security::Cryptography::*;

    struct Provider(BCRYPT_ALG_HANDLE);
    // SAFETY: CNG algorithm handles may be used from any thread at once.
    unsafe impl Send for Provider {}
    unsafe impl Sync for Provider {}

    fn failed(what: &str) -> crate::Error {
        crate::Error::Invalid(format!("Windows could not {what}."))
    }

    fn aes() -> Result<BCRYPT_ALG_HANDLE> {
        static AES: OnceLock<Option<Provider>> = OnceLock::new();
        let p = AES.get_or_init(|| {
            // SAFETY: opens a provider kept for the whole run; the property is a NUL-ended UTF-16 name.
            unsafe {
                let mut h = BCRYPT_ALG_HANDLE::default();
                BCryptOpenAlgorithmProvider(&mut h, BCRYPT_AES_ALGORITHM, None, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok().ok()?;
                let mode: Vec<u8> = "ChainingModeGCM\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
                BCryptSetProperty(h.into(), BCRYPT_CHAINING_MODE, &mode, 0).ok().ok()?;
                Some(Provider(h))
            }
        });
        p.as_ref().map(|p| p.0).ok_or_else(|| failed("start its encryption"))
    }

    fn hmac_sha256() -> Result<BCRYPT_ALG_HANDLE> {
        static HMAC: OnceLock<Option<Provider>> = OnceLock::new();
        let p = HMAC.get_or_init(|| {
            // SAFETY: as above.
            unsafe {
                let mut h = BCRYPT_ALG_HANDLE::default();
                BCryptOpenAlgorithmProvider(&mut h, BCRYPT_SHA256_ALGORITHM, None, BCRYPT_ALG_HANDLE_HMAC_FLAG).ok().ok()?;
                Some(Provider(h))
            }
        });
        p.as_ref().map(|p| p.0).ok_or_else(|| failed("start its encryption"))
    }

    pub fn random(out: &mut [u8]) -> Result<()> {
        // SAFETY: fills the buffer it is given.
        unsafe { BCryptGenRandom(None, out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(|_| failed("make random numbers"))
    }

    pub fn pbkdf2(password: &[u8], salt: &[u8], rounds: u64, out: &mut [u8]) -> Result<()> {
        let prf = hmac_sha256()?;
        // SAFETY: every buffer is passed with its length.
        unsafe { BCryptDeriveKeyPBKDF2(prf, Some(password), Some(salt), rounds, out, 0) }.ok().map_err(|_| failed("use the password"))
    }

    /// AES-256-GCM. Encrypting fills `tag`; decrypting checks it, and fails if anything was changed.
    pub fn gcm(key: &[u8], nonce: &[u8], input: &[u8], output: &mut [u8], tag: &mut [u8], encrypt: bool) -> Result<()> {
        let alg = aes()?;
        // SAFETY: the key handle lives only within this call; every pointer in `info` outlives it.
        unsafe {
            let mut handle = BCRYPT_KEY_HANDLE::default();
            BCryptGenerateSymmetricKey(alg, &mut handle, None, key, 0).ok().map_err(|_| failed("use the key"))?;
            let mut nonce = nonce.to_vec();
            let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
                cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
                dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
                pbNonce: nonce.as_mut_ptr(),
                cbNonce: nonce.len() as u32,
                pbTag: tag.as_mut_ptr(),
                cbTag: tag.len() as u32,
                ..Default::default()
            };
            let mut written = 0;
            let input = (!input.is_empty()).then_some(input);
            let output = (!output.is_empty()).then_some(output);
            let info = Some((&raw const info).cast());
            let status = if encrypt {
                BCryptEncrypt(handle, input, info, None, output, &mut written, BCRYPT_FLAGS(0))
            } else {
                BCryptDecrypt(handle, input, info, None, output, &mut written, BCRYPT_FLAGS(0))
            };
            let _ = BCryptDestroyKey(handle);
            match (status.ok(), encrypt) {
                (Ok(()), _) => Ok(()),
                (Err(_), true) => Err(failed("encrypt")),
                // The tag does not match: another key, or the file was changed.
                (Err(_), false) => invalid("The password is wrong, or the locked file is damaged."),
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn random(_: &mut [u8]) -> Result<()> {
        invalid("The vault needs Windows.")
    }
    pub fn pbkdf2(_: &[u8], _: &[u8], _: u64, _: &mut [u8]) -> Result<()> {
        invalid("The vault needs Windows.")
    }
    pub fn gcm(_: &[u8], _: &[u8], _: &[u8], _: &mut [u8], _: &mut [u8], _: bool) -> Result<()> {
        invalid("The vault needs Windows.")
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn sealed_data_opens_only_with_its_key_and_unchanged() {
        let key = Key::random().unwrap();
        let sealed = key.seal(b"passport number 12345").unwrap();
        assert_eq!(key.open(&sealed).unwrap(), b"passport number 12345");
        assert!(!sealed.windows(8).any(|w| w == b"passport"), "not readable");
        assert_ne!(key.seal(b"passport number 12345").unwrap(), sealed, "a new nonce every time");
        assert!(Key::random().unwrap().open(&sealed).is_err(), "another key");
        let mut changed = sealed.clone();
        changed[15] ^= 1;
        assert!(key.open(&changed).is_err(), "a changed byte");
        assert_eq!(key.open(&key.seal(b"").unwrap()).unwrap(), b"");
    }

    #[test]
    fn passwords_give_the_same_key_with_the_same_salt() {
        // RFC 7914 test vector for PBKDF2-HMAC-SHA256: "passwd", "salt", 1 round.
        let k = Key::from_password("passwd", b"salt", 1).unwrap();
        assert_eq!(k.0[..8], [0x55, 0xac, 0x04, 0x6e, 0x56, 0xe3, 0x08, 0x9f]);
        let a = Key::from_password("secret", b"0123456789abcdef", 1000).unwrap();
        let b = Key::from_password("secret", b"0123456789abcdef", 1000).unwrap();
        let c = Key::from_password("Secret", b"0123456789abcdef", 1000).unwrap();
        assert_eq!(a.0, b.0);
        assert_ne!(a.0, c.0);
    }
}
