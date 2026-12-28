//! Signing in with Discord.
//!
//! The app opens Discord in the browser, and Discord sends the browser back to a port on the same PC
//! where the app is listening. The app passes the one-time code on to the server, which asks Discord
//! whose it is.
//!
//! PKCE takes the place of a client secret: only someone who knows the verifier can use the code. The
//! verifier is derived from the server's certificate as well as a random seed. A dishonest server that
//! talks someone into signing in there therefore can't use that code to get into another server.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where the app listens for the browser. Discord only returns people to addresses registered for the
/// application, so this exact text has to be entered there.
pub const REDIRECT: &str = "http://127.0.0.1:47613/callback";
pub const REDIRECT_PORT: u16 = 47613;
pub const AUTHORIZE: &str = "https://discord.com/oauth2/authorize";

/// What the app asks Discord for: the account's name and picture and, if the server lets in the members
/// of a Discord server, whether the account is one.
pub fn scope(members: bool) -> &'static str {
    if members { "identify guilds.members.read" } else { "identify" }
}

/// `POST /api/discord`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordBody {
    /// What Discord sent back with the browser. Works once, for a few minutes.
    pub code: String,
    pub seed: String,
    /// Only needed the first time, if at all. Empty when the link had none.
    #[serde(default)]
    pub invite: String,
}

pub fn verifier(seed: &str, fingerprint: &[u8; 32]) -> String {
    let hash = Sha256::new()
        .chain_update(b"juicebox discord sign-in\0")
        .chain_update(fingerprint)
        .chain_update(seed.as_bytes())
        .finalize();
    URL_SAFE_NO_PAD.encode(hash)
}

/// What Discord gets to see in advance. It reveals nothing about the verifier.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Discord's ids are plain numbers. Checked because they become part of a web address.
pub fn valid_id(id: &str) -> bool {
    (15..=22).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifiers_meet_the_standard_and_belong_to_one_server() {
        let ours = verifier("seed", &[1; 32]);
        // RFC 7636 asks for 43 to 128 characters from this set.
        assert_eq!(ours.len(), 43);
        assert!(ours.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)));
        assert_eq!(ours, verifier("seed", &[1; 32]));
        assert_ne!(ours, verifier("seed", &[2; 32]), "another server");
        assert_ne!(ours, verifier("other", &[1; 32]));
    }

    #[test]
    fn challenge_matches_the_example_in_the_standard() {
        let example = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(challenge(example), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn ids_are_numbers() {
        assert!(valid_id("139444103933014847"));
        for bad in ["", "123", "1394441039330148472&x=1", "abcdefghijklmnopqr"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
