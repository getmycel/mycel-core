//! Device keys.

use std::fmt;

use ed25519_dalek::{Signer, SigningKey};

use crate::AuthorId;

/// The Ed25519 key of one install. It signs every entry the install writes.
///
/// The crate does not generate keys: the host passes 32 random bytes from its
/// platform's secure random source ([`DeviceKey::from_seed`]), and stores
/// [`DeviceKey::seed`] somewhere private to the device.
#[derive(Clone)]
pub struct DeviceKey(SigningKey);

impl DeviceKey {
    /// The key for a 32-byte secret seed.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self(SigningKey::from_bytes(seed))
    }

    /// The secret seed, to store. Keep it on the device.
    pub fn seed(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// The public half, which names this device as an author.
    pub fn author(&self) -> AuthorId {
        AuthorId::from_bytes(self.0.verifying_key().to_bytes())
    }

    /// Signs `message`.
    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the secret.
        f.debug_tuple("DeviceKey").field(&self.author()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_should_round_trip_to_the_same_author() {
        let key = DeviceKey::from_seed(&[7; 32]);
        let again = DeviceKey::from_seed(&key.seed());
        assert_eq!(key.author(), again.author());
    }

    #[test]
    fn debug_should_not_print_the_seed() {
        let key = DeviceKey::from_seed(&[0x5a; 32]);
        assert!(!format!("{key:?}").contains("5a5a5a"));
    }
}
