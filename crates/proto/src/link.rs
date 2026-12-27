//! Join links: `juicebox://host:port/INVITE#FINGERPRINT`.
//!
//! The fingerprint is the SHA-256 of the server's own certificate. Whoever holds the link can
//! verify the server without a domain name or a certificate authority.

use std::{fmt, str::FromStr};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

use crate::DEFAULT_PORT;

const SCHEME: &str = "juicebox://";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinLink {
    /// Host name or IP address, without brackets for IPv6.
    pub host: String,
    pub port: u16,
    /// Empty when the link only identifies the server, for example to sign in on a second PC.
    pub invite: String,
    pub fingerprint: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("That isn't a Juicebox link. It should start with juicebox://")]
    Scheme,
    #[error("The link is cut off. Copy the whole thing, including the part after #")]
    Fingerprint,
    #[error("The server address in the link isn't valid")]
    Address,
}

impl JoinLink {
    pub fn fingerprint_text(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.fingerprint)
    }

    pub fn parse_fingerprint(text: &str) -> Result<[u8; 32], LinkError> {
        URL_SAFE_NO_PAD
            .decode(text)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(LinkError::Fingerprint)
    }

    /// `host:port`, bracketing IPv6 literals.
    pub fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

impl fmt::Display for JoinLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SCHEME}{}/{}#{}", self.authority(), self.invite, self.fingerprint_text())
    }
}

impl FromStr for JoinLink {
    type Err = LinkError;

    fn from_str(text: &str) -> Result<Self, LinkError> {
        // Chat apps like to wrap pasted links in angle brackets or quotes.
        let text = text.trim().trim_matches(['<', '>', '"', '\'', '`']);
        let has_scheme = text.get(..SCHEME.len()).is_some_and(|s| s.eq_ignore_ascii_case(SCHEME));
        if !has_scheme {
            return Err(LinkError::Scheme);
        }
        let (rest, fingerprint) = text[SCHEME.len()..].split_once('#').ok_or(LinkError::Fingerprint)?;
        let fingerprint = Self::parse_fingerprint(fingerprint)?;
        let (authority, invite) = rest.split_once('/').unwrap_or((rest, ""));

        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (host, tail) = v6.split_once(']').ok_or(LinkError::Address)?;
            host.parse::<std::net::Ipv6Addr>().map_err(|_| LinkError::Address)?;
            (host, tail.strip_prefix(':'))
        } else {
            match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            }
        };
        let port = match port {
            Some(port) => port.parse().ok().filter(|p| *p != 0).ok_or(LinkError::Address)?,
            None => DEFAULT_PORT,
        };
        let valid_host = !host.is_empty()
            && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
        if !valid_host {
            return Err(LinkError::Address);
        }
        Ok(Self { host: host.to_owned(), port, invite: invite.trim_matches('/').to_owned(), fingerprint })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(host: &str) -> JoinLink {
        JoinLink { host: host.into(), port: 7700, invite: "K7QF-9XWM".into(), fingerprint: [9; 32] }
    }

    #[test]
    fn round_trips() {
        for host in ["203.0.113.5", "chat.example.com", "2001:db8::1"] {
            let link = link(host);
            assert_eq!(link.to_string().parse::<JoinLink>().unwrap(), link);
        }
    }

    #[test]
    fn forgives_pasting_noise_and_missing_port() {
        let fp = link("x").fingerprint_text();
        let parsed: JoinLink = format!("  <JUICEBOX://example.com/ABC#{fp}> \n").parse().unwrap();
        assert_eq!((parsed.port, parsed.invite.as_str()), (DEFAULT_PORT, "ABC"));
    }

    #[test]
    fn rejects_broken_links() {
        let fp = link("x").fingerprint_text();
        for (text, want) in [
            ("https://example.com".to_string(), LinkError::Scheme),
            ("juicebox://example.com:7700/ABC".to_string(), LinkError::Fingerprint),
            (format!("juicebox://example.com/ABC#{}", &fp[..20]), LinkError::Fingerprint),
            (format!("juicebox://example.com:0/ABC#{fp}"), LinkError::Address),
            (format!("juicebox://exa mple/ABC#{fp}"), LinkError::Address),
            (format!("juicebox:///ABC#{fp}"), LinkError::Address),
        ] {
            assert_eq!(text.parse::<JoinLink>(), Err(want), "{text}");
        }
    }

    #[test]
    fn does_not_panic_on_multibyte_input() {
        assert_eq!("jüicebox🍊://".parse::<JoinLink>(), Err(LinkError::Scheme));
    }
}
