//! What a web address points to, whichever way it is written.

use std::fmt;

use percent_encoding::percent_decode_str;
use url::{Host, Url};

/// A website, or one part of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub host: Host<String>,
    /// `None` means every port.
    pub port: Option<u16>,
    /// Starts with a `/` and doesn't end in one. Empty means the whole site.
    pub path: String,
}

impl Place {
    pub fn new(host: Host<&str>, port: Option<u16>, path: &str) -> Self {
        Self { host: plain_host(host), port, path: path.trim_end_matches('/').to_owned() }
    }

    pub fn covers(&self, page: &Page) -> bool {
        host_covers(&self.host, &page.host)
            && self.port.is_none_or(|port| page.port == Some(port))
            && page.steps.starts_with(&steps(&self.path))
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.host.fmt(f)?;
        if let Some(port) = self.port {
            write!(f, ":{port}")?;
        }
        f.write_str(&self.path)
    }
}

/// The page a browser is showing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    host: Host<String>,
    port: Option<u16>,
    steps: Vec<String>,
}
