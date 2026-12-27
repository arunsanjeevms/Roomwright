//! Which websites a student may open.

use std::{collections::HashSet, fmt};

use serde::{Deserialize, Serialize};
use url::{Host, ParseError, Url};

use crate::{
    apps::{BlockReason, ListMode, Verdict},
    place::{Address, Page, Place, to_url},
};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SitePatternError {
    #[error("type a website, such as example.com")]
    Empty,
    #[error("this isn't the address of a website")]
    NotASite,
    #[error("only http and https addresses can go in the list, not {0}")]
    Scheme(String),
    #[error("a * only works at the start, as in *.example.com")]
    Wildcard,
    #[error("the port has to be a number from 1 to 65535")]
    Port,
    #[error("leave out everything from the ? or # onwards")]
    HasQuery,
    #[error("\"{0}\" covers every website ending in it; add a name in front, as in example.{0}")]
    TooBroad(String),
}

/// One entry in a list of websites.
///
/// - `example.com` is the whole site with everything in front of it, such as
///   `www.example.com`. `*.example.com` means the same.
/// - `example.com/games` is that part of the site: `/games/chess`, but not
///   `/gamesworld`.
/// - `example.com:8080` is one port only.
/// - `localhost` and addresses such as `192.168.1.2` work too.
///
/// A pasted link names its site however it is opened, so `https://` is dropped.
/// Capitals make no difference.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SitePattern(Place);

impl SitePattern {
    pub fn parse(text: &str) -> Result<Self, SitePatternError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(SitePatternError::Empty);
        }
        if text.contains(['?', '#']) {
            return Err(SitePatternError::HasQuery);
        }
        if text.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(SitePatternError::NotASite);
        }
        let address = without_wildcards(without_scheme(text)?)?;
        // Browsers would read `/games` as a website called "games".
        if host_part(address).is_empty() {
            return Err(SitePatternError::NotASite);
        }
        let url = Url::parse(&format!("http://{address}")).map_err(|error| match error {
            ParseError::InvalidPort => SitePatternError::Port,
            _ => SitePatternError::NotASite,
        })?;
        let host = url.host().ok_or(SitePatternError::NotASite)?;
        check_host(&host, address)?;
        let port = typed_port(address);
        if port == Some(0) {
            return Err(SitePatternError::Port);
        }
        Ok(Self(Place::new(host, port, url.path())))
    }

    fn covers(&self, page: &Page) -> bool {
        self.0.covers(page)
    }
}

fn without_scheme(text: &str) -> Result<&str, SitePatternError> {
    match text.split_once("://") {
        Some((scheme, rest))
            if ["http", "https"].iter().any(|s| s.eq_ignore_ascii_case(scheme)) =>
        {
            Ok(rest)
        }
        Some((scheme, _)) if !scheme.contains(['.', '/']) => {
            Err(SitePatternError::Scheme(scheme.to_owned()))
        }
        // Without a scheme, `kid@example.com` is an email address.
        _ if host_part(text).contains('@') => Err(SitePatternError::NotASite),
        _ => Ok(text),
    }
}

/// Removes the stars that ask for what a pattern does anyway, and refuses the
/// others.
fn without_wildcards(address: &str) -> Result<&str, SitePatternError> {
    let address = address.strip_prefix("*.").unwrap_or(address);
    let address = address.strip_suffix("/*").unwrap_or(address);
    if address.contains('*') { Err(SitePatternError::Wildcard) } else { Ok(address) }
}

fn host_part(address: &str) -> &str {
    address.split(['/', '\\']).next().unwrap_or_default()
}

/// `Url` hides a port that is usual for its scheme, but whoever types
/// `example.com:80` means that port.
fn typed_port(address: &str) -> Option<u16> {
    host_part(address).rsplit_once(':')?.1.parse().ok()
}

fn check_host(host: &Host<&str>, typed: &str) -> Result<(), SitePatternError> {
    match host {
        Host::Domain(name) => check_name(name.strip_suffix('.').unwrap_or(name)),
        // Browsers read `10.1` as 10.0.0.1. In a list it is more likely a slip.
        Host::Ipv4(ip) if !typed.contains(&ip.to_string()) => Err(SitePatternError::NotASite),
        Host::Ipv4(_) | Host::Ipv6(_) => Ok(()),
    }
}

fn check_name(name: &str) -> Result<(), SitePatternError> {
    let is_label = |label: &str| {
        label.len() <= 63
            && label.bytes().any(|b| b.is_ascii_alphanumeric())
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if name.len() > 253 || !name.split('.').all(is_label) {
        Err(SitePatternError::NotASite)
    } else if is_shared_ending(name) {
        Err(SitePatternError::TooBroad(name.to_owned()))
    } else {
        Ok(())
    }
}
