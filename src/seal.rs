//! El sobre cerrado en que viaja todo lo que se comparte: ChaCha20-Poly1305, con una clave distinta por mensaje que sale
//! del secreto del código. Quien no lo escaneó no puede leerlo, cambiarlo ni usarlo en otro sitio: `about` dice para qué es.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;

const SALT: usize = 16;
/// Lo que ocupa el sobre además de su contenido.
pub const EXTRA: usize = SALT + 16;

#[derive(Clone)]
pub struct Secret(pub [u8; 16]);

pub fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Secret {
    fn cipher(&self, salt: &[u8], about: &str) -> ChaCha20Poly1305 {
        let mut key = [0u8; 32];
        Hkdf::<Sha256>::new(Some(salt), &self.0).expand(about.as_bytes(), &mut key).expect("32 bytes caben");
        ChaCha20Poly1305::new(&key.into())
    }

    pub fn seal(&self, about: &str, plain: &[u8]) -> std::io::Result<Vec<u8>> {
        // La clave solo sirve para este mensaje, así que el contador puede ser siempre cero.
        let salt = random::<SALT>()?;
        let closed = self.cipher(&salt, about).encrypt(&Nonce::default(), plain).map_err(|_| std::io::ErrorKind::InvalidData)?;
        Ok([&salt[..], &closed].concat())
    }

    pub fn open(&self, about: &str, closed: &[u8]) -> Option<Vec<u8>> {
        let (salt, closed) = closed.split_at_checked(SALT)?;
        self.cipher(salt, about).decrypt(&Nonce::default(), closed).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opens_untouched_and_for_its_purpose() {
        let s = Secret([7; 16]);
        let mut e = s.seal("a", b"privado").unwrap();
        assert_eq!(e.len(), 7 + EXTRA);
        assert!(!e.windows(7).any(|w| w == b"privado"));
        assert_ne!(e, s.seal("a", b"privado").unwrap());
        assert_eq!(s.open("a", &e).unwrap(), b"privado");
        assert!(s.open("b", &e).is_none());
        assert!(Secret([8; 16]).open("a", &e).is_none());
        assert!(s.open("a", &e[..10]).is_none());
        e[20] ^= 1;
        assert!(s.open("a", &e).is_none());
    }
}
