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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Address {
    /// An empty tab, ready for an address to be typed.
    EmptyTab,
    Web(Page),
    /// A local file, the browser's own settings, or text that isn't an address.
    Other,
}

impl Address {
    pub fn read(text: &str) -> Self {
        let text = without_wrappers(text.trim());
        if text.is_empty() {
            return Self::EmptyTab;
        }
        let Some(url) = to_url(text) else {
            return Self::Other;
        };
        match (url.scheme(), url.host()) {
            ("http" | "https", Some(host)) => Self::Web(Page {
                host: plain_host(host),
                port: url.port_or_known_default(),
                steps: steps(url.path()),
            }),
            ("about" | "brave" | "chrome" | "edge", _) if is_empty_tab(&url) => Self::EmptyTab,
            _ => Self::Other,
        }
    }
}

/// Reads an address the way a browser does. Address bars often hide `https://`,
/// so it is added when it is missing.
pub(crate) fn to_url(text: &str) -> Option<Url> {
    let url =
        if has_scheme(text) { Url::parse(text) } else { Url::parse(&format!("https://{text}")) };
    url.ok()
}

/// Tells `about:blank` from `localhost:8080` and `example.com:80/x`, where the
/// part before the colon is a host.
fn has_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    let port = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
    let is_port = !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit());
    let is_word = scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'+');
    is_word && !scheme.is_empty() && !is_port
}

/// Browsers put these in front of the address of a page they show in another
/// way, which would otherwise hide where it came from.
const WRAPPERS: [&str; 3] = ["view-source:", "blob:", "filesystem:"];

fn without_wrappers(mut text: &str) -> &str {
    while let Some(inner) = WRAPPERS.iter().find_map(|wrapper| unwrap_from(text, wrapper)) {
        text = inner;
    }
    text
}

fn unwrap_from<'a>(text: &'a str, wrapper: &str) -> Option<&'a str> {
    let (front, inner) = text.split_at_checked(wrapper.len())?;
    front.eq_ignore_ascii_case(wrapper).then_some(inner)
}

fn is_empty_tab(url: &Url) -> bool {
    let name = url.host_str().unwrap_or(url.path());
    ["blank", "home", "newtab", "new-tab-page", "new-tab-page-third-party"].contains(&name)
}

/// One spelling for each host: no dot at the end, and no IPv4 address written
/// as an IPv6 one.
fn plain_host(host: Host<&str>) -> Host<String> {
    match host {
        Host::Domain(name) => Host::Domain(name.trim_end_matches('.').to_owned()),
        Host::Ipv4(ip) => Host::Ipv4(ip),
        Host::Ipv6(ip) => ip.to_ipv4_mapped().map_or(Host::Ipv6(ip), Host::Ipv4),
    }
}

fn host_covers(site: &Host<String>, host: &Host<String>) -> bool {
    match (site, host) {
        (Host::Domain(site), Host::Domain(host)) => host
            .strip_suffix(site.as_str())
            .is_some_and(|front| front.is_empty() || front.ends_with('.')),
        _ => site == host,
    }
}

/// The steps a server takes to find a path. Escapes are decoded before the path
/// is split, and dots are followed after, because `/%67ames`, `//Games` and
/// `/x%2F../games` can all lead to `/games`.
fn steps(path: &str) -> Vec<String> {
    let path = percent_decode_str(path).decode_utf8_lossy().to_lowercase();
    let mut steps = Vec::new();
    for step in path.split(['/', '\\']) {
        match step {
            "" | "." => {}
            ".." => {
                steps.pop();
            }
            step => steps.push(step.to_owned()),
        }
    }
    steps
}
