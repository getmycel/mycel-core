//! Proving a device key at the start of a connection.
//!
//! Before any [`Message`](crate::Message), each side sends a [`Challenge`]
//! (32 random bytes from the host's secure random source) and answers the
//! other's with a [`Proof`]: its [`AuthorId`] and a signature over the
//! workspace and the challenge it received. A verified proof gives the
//! `authenticated` key a [`Session`](crate::Session) checks the peer's Hello
//! against.
//!
//! # Over a connection
//!
//! A server and a connecting client use three binary messages:
//!
//! 1. server → client: a 32-byte challenge;
//! 2. client → server: [`answer_challenge`]'s [`ANSWER_LEN`] bytes (its proof,
//!    then its own challenge), which the server reads with [`read_answer`];
//! 3. server → client: the server's [`Proof`] of the client's challenge.
//!
//! Challenges are fresh per connection, so a proof can't be replayed on
//! another one. The handshake doesn't bind to the transport, so run it over a
//! channel that is already encrypted (TLS, or `WireGuard` on a tailnet).

use thiserror::Error;

use crate::{AuthorId, DeviceKey, WorkspaceId};

/// Length of an encoded [`Proof`].
pub const PROOF_LEN: usize = 32 + 64;

const SIGNING_CONTEXT: &[u8] = b"mycel-sync/auth/v1\0";

/// 32 random bytes a node asks its peer to sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Challenge(pub [u8; 32]);

/// A device's answer to a [`Challenge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proof {
    author: AuthorId,
    signature: [u8; 64],
}

/// Length of a client's answer: its proof, then its own challenge.
pub const ANSWER_LEN: usize = PROOF_LEN + 32;

/// Why a proof didn't verify.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthError {
    /// A handshake message has the wrong length.
    #[error("handshake message has {0} bytes")]
    Length(usize),
    /// The signature doesn't verify for this workspace and challenge.
    #[error("proof doesn't verify")]
    BadSignature,
}

impl Proof {
    /// Signs `challenge` for `workspace` with `key`.
    pub fn sign(key: &DeviceKey, workspace: &WorkspaceId, challenge: &Challenge) -> Self {
        Self {
            author: key.author(),
            signature: key.sign(&message(workspace, challenge)),
        }
    }

    /// Checks the proof against the challenge this node sent, and returns the
    /// key it proves.
    ///
    /// # Errors
    ///
    /// [`AuthError::BadSignature`].
    pub fn verify(
        &self,
        workspace: &WorkspaceId,
        challenge: &Challenge,
    ) -> Result<AuthorId, AuthError> {
        let key = ed25519_dalek::VerifyingKey::from_bytes(self.author.as_bytes())
            .map_err(|_| AuthError::BadSignature)?;
        key.verify_strict(
            &message(workspace, challenge),
            &ed25519_dalek::Signature::from_bytes(&self.signature),
        )
        .map_err(|_| AuthError::BadSignature)?;
        Ok(self.author)
    }

    /// The wire form: author, then signature.
    pub fn encode(&self) -> [u8; PROOF_LEN] {
        let mut out = [0; PROOF_LEN];
        out[..32].copy_from_slice(self.author.as_bytes());
        out[32..].copy_from_slice(&self.signature);
        out
    }

    /// Reads a proof. Verify it with [`Proof::verify`].
    ///
    /// # Errors
    ///
    /// [`AuthError::Length`] if `bytes` isn't [`PROOF_LEN`] long.
    pub fn decode(bytes: &[u8]) -> Result<Self, AuthError> {
        let bytes: &[u8; PROOF_LEN] = bytes
            .try_into()
            .map_err(|_| AuthError::Length(bytes.len()))?;
        let mut author = [0; 32];
        author.copy_from_slice(&bytes[..32]);
        let mut signature = [0; 64];
        signature.copy_from_slice(&bytes[32..]);
        Ok(Self {
            author: AuthorId::from_bytes(author),
            signature,
        })
    }
}

/// Client side of the handshake: proves `key` for the server's challenge
/// (the bytes it received) and adds the client's own challenge `mine`.
///
/// # Errors
///
/// [`AuthError::Length`] if the server's challenge isn't 32 bytes.
pub fn answer_challenge(
    key: &DeviceKey,
    workspace: &WorkspaceId,
    server_challenge: &[u8],
    mine: &Challenge,
) -> Result<[u8; ANSWER_LEN], AuthError> {
    let challenge = Challenge(
        server_challenge
            .try_into()
            .map_err(|_| AuthError::Length(server_challenge.len()))?,
    );
    let mut out = [0; ANSWER_LEN];
    out[..PROOF_LEN].copy_from_slice(&Proof::sign(key, workspace, &challenge).encode());
    out[PROOF_LEN..].copy_from_slice(&mine.0);
    Ok(out)
}

/// Server side of the handshake: checks a client's answer to `sent`, and
/// returns the client's key and the challenge it wants signed.
///
/// # Errors
///
/// [`AuthError::Length`] or [`AuthError::BadSignature`].
pub fn read_answer(
    workspace: &WorkspaceId,
    sent: &Challenge,
    answer: &[u8],
) -> Result<(AuthorId, Challenge), AuthError> {
    let answer: &[u8; ANSWER_LEN] = answer
        .try_into()
        .map_err(|_| AuthError::Length(answer.len()))?;
    let (proof, theirs) = answer.split_at(PROOF_LEN);
    let author = Proof::decode(proof)?.verify(workspace, sent)?;
    let mut challenge = [0; 32];
    challenge.copy_from_slice(theirs);
    Ok((author, Challenge(challenge)))
}

fn message(workspace: &WorkspaceId, challenge: &Challenge) -> Vec<u8> {
    [SIGNING_CONTEXT, workspace.as_bytes(), &challenge.0].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_should_verify_for_its_challenge_and_workspace_only() {
        let key = DeviceKey::from_seed(&[1; 32]);
        let workspace = WorkspaceId::from_bytes([2; 32]);
        let challenge = Challenge([3; 32]);
        let proof = Proof::decode(&Proof::sign(&key, &workspace, &challenge).encode()).unwrap();
        assert_eq!(proof.verify(&workspace, &challenge), Ok(key.author()));
        assert_eq!(
            proof.verify(&workspace, &Challenge([4; 32])),
            Err(AuthError::BadSignature)
        );
        assert_eq!(
            proof.verify(&WorkspaceId::from_bytes([5; 32]), &challenge),
            Err(AuthError::BadSignature)
        );
    }

    #[test]
    fn both_sides_should_learn_each_others_key() {
        let client = DeviceKey::from_seed(&[1; 32]);
        let server = DeviceKey::from_seed(&[2; 32]);
        let workspace = WorkspaceId::from_bytes([3; 32]);
        let sent = Challenge([4; 32]);
        let mine = Challenge([5; 32]);

        let answer = answer_challenge(&client, &workspace, &sent.0, &mine).unwrap();
        let (author, theirs) = read_answer(&workspace, &sent, &answer).unwrap();
        assert_eq!(author, client.author());
        assert_eq!(theirs, mine);
        let reply = Proof::sign(&server, &workspace, &theirs).encode();
        let proven = Proof::decode(&reply).unwrap().verify(&workspace, &mine);
        assert_eq!(proven, Ok(server.author()));

        assert_eq!(
            read_answer(&workspace, &Challenge([9; 32]), &answer),
            Err(AuthError::BadSignature)
        );
        assert_eq!(
            answer_challenge(&client, &workspace, &[0; 5], &mine),
            Err(AuthError::Length(5))
        );
    }

    #[test]
    fn decode_should_reject_the_wrong_length() {
        assert_eq!(Proof::decode(&[0; 10]), Err(AuthError::Length(10)));
    }
}
