//! Which websites a student may open.

use std::{collections::HashSet, fmt, net::Ipv4Addr};

use serde::{Deserialize, Serialize};
use url::{Host, ParseError, Url};

use crate::{
    apps::{BlockReason, ListMode, Verdict},
    lists::{self, Import},
    place::{Address, Page, Place, to_url, without_wrappers},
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

/// Whether this is an ending that unrelated websites share, such as `com` or
/// `co.uk`. The full list of those is long and keeps changing, so this only
/// knows the kinds that people are likely to type.
fn is_shared_ending(name: &str) -> bool {
    const SECOND_LEVELS: [&str; 14] = [
        "ac", "co", "com", "edu", "go", "gob", "gouv", "gov", "mil", "ne", "net", "or", "org",
        "sch",
    ];
    match name.split_once('.') {
        None => name != "localhost",
        Some((second, country)) => country.len() == 2 && SECOND_LEVELS.contains(&second),
    }
}

impl fmt::Display for SitePattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for SitePattern {
    type Error = SitePatternError;

    fn try_from(text: String) -> Result<Self, SitePatternError> {
        Self::parse(&text)
    }
}

impl From<SitePattern> for String {
    fn from(pattern: SitePattern) -> Self {
        pattern.to_string()
    }
}

/// What happens to a page that is blocked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnBlock {
    /// Shows the student this message.
    ShowNotice(String),
    /// Opens this address instead. That page and anything below it always stay
    /// open, or the browser would be sent round in circles.
    Redirect(String),
    CloseTab,
}

impl Default for OnBlock {
    fn default() -> Self {
        Self::ShowNotice("This website isn't available right now.".to_owned())
    }
}

/// Which websites are allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SitePolicy {
    pub mode: ListMode,
    pub patterns: Vec<SitePattern>,
    /// Pages with one of these in their title are blocked in every mode.
    pub keywords: Vec<String>,
    pub on_block: OnBlock,
}

impl SitePolicy {
    /// Judges a page by its address and its title.
    pub fn check_page(&self, url: &str, title: &str) -> Verdict {
        let by_url = self.check_url(url);
        if by_url.is_allowed() && !self.is_redirect_target(&Address::read(url)) {
            self.check_title(title)
        } else {
            by_url
        }
    }

    /// Judges a page by its address. Pass the address of a page that has opened,
    /// not text that is still being typed.
    ///
    /// Empty tabs are always allowed, because that is where a student types the
    /// address of an allowed page. Local files and the browser's own pages are
    /// never on a list, so only the modes that block everything else stop them.
    pub fn check_url(&self, url: &str) -> Verdict {
        let address = Address::read(url);
        if address == Address::EmptyTab || self.is_redirect_target(&address) {
            return Verdict::Allowed;
        }
        self.mode.judge(|| {
            let Address::Web(page) = &address else {
                return None;
            };
            self.patterns.iter().find(|pattern| pattern.covers(page)).map(ToString::to_string)
        })
    }

    /// Looks for the keywords in a page's title. Leave out the browser's own
    /// name, which many window titles end with.
    ///
    /// A keyword has to begin where a word begins: `game` finds "Games" but not
    /// "Endgame". Otherwise `sex` would block every page about Essex.
    pub fn check_title(&self, title: &str) -> Verdict {
        let title = simplify(title);
        match self.keywords.iter().find(|keyword| begins_a_word(&title, &simplify(keyword))) {
            Some(keyword) => Verdict::Blocked(BlockReason::Keyword(keyword.clone())),
            None => Verdict::Allowed,
        }
    }

    /// The same rules in the form that browsers can enforce by themselves.
    pub fn browser_lists(&self) -> BrowserLists {
        let mut lists = BrowserLists::default();
        if self.allows_every_address() {
            return lists;
        }
        lists.allow.extend(self.redirect_target().map(|place| place.to_string()));
        let entries = match self.mode {
            ListMode::Open | ListMode::BlockListed => &mut lists.block,
            ListMode::OnlyListed | ListMode::BlockAll => {
                lists.block.push("*".to_owned());
                &mut lists.allow
            }
        };
        if self.mode != ListMode::BlockAll {
            let room = MAX_BROWSER_ENTRIES - entries.len();
            entries.extend(self.patterns.iter().take(room).map(ToString::to_string));
            lists.dropped = self.patterns.len().saturating_sub(room);
        }
        lists
    }

    pub fn is_unrestricted(&self) -> bool {
        self.allows_every_address() && !self.has_keywords()
    }

    pub(crate) fn has_keywords(&self) -> bool {
        self.keywords.iter().any(|keyword| !keyword.trim().is_empty())
    }

    /// How many different sites are listed, however many parts of each.
    pub(crate) fn listed_sites(&self) -> usize {
        self.patterns.iter().map(|pattern| &pattern.0.host).collect::<HashSet<_>>().len()
    }

    fn allows_every_address(&self) -> bool {
        match self.mode {
            ListMode::Open => true,
            ListMode::BlockListed => self.patterns.is_empty(),
            ListMode::OnlyListed | ListMode::BlockAll => false,
        }
    }

    /// The page to open instead of a blocked one, as a full address. `None` if there is
    /// none, or if what the teacher typed isn't on the web.
    pub fn redirect_address(&self) -> Option<String> {
        self.redirect_url().map(String::from)
    }

    fn redirect_url(&self) -> Option<Url> {
        let OnBlock::Redirect(target) = &self.on_block else {
            return None;
        };
        let is_on_the_web = |url: &Url| matches!(url.scheme(), "http" | "https") && url.has_host();
        to_url(target.trim()).filter(is_on_the_web)
    }

    /// Where blocked pages are sent, if they are. Websites often move visitors
    /// between their name with and without `www.`, so both are included.
    fn redirect_target(&self) -> Option<Place> {
        let url = self.redirect_url()?;
        let host = match url.host()? {
            Host::Domain(name) => Host::Domain(
                name.strip_prefix("www.").filter(|rest| rest.contains('.')).unwrap_or(name),
            ),
            ip => ip,
        };
        Some(Place::new(host, url.port(), url.path()))
    }

    fn is_redirect_target(&self, address: &Address) -> bool {
        let Address::Web(page) = address else {
            return false;
        };
        self.redirect_target().is_some_and(|target| target.covers(page))
    }
}

/// What people call the site of this address, which is its host without "www.".
/// `None` if it isn't on the web.
pub fn site_name(address: &str) -> Option<String> {
    let Address::Web(page) = Address::read(address) else {
        return None;
    };
    let host = page.host.to_string();
    let short = host.strip_prefix("www.").filter(|rest| rest.contains('.'));
    Some(short.map_or_else(|| host.clone(), str::to_owned))
}

/// The address of a page without what comes after "?" or "#", and without a name or
/// password in it. That is often about a person and not about the page. `None` if it
/// isn't on the web.
pub fn page_address(address: &str) -> Option<String> {
    site_name(address)?;
    let mut url = to_url(without_wrappers(address.trim()))?;
    url.set_query(None);
    url.set_fragment(None);
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    Some(url.into())
}

/// Lower case, with single spaces.
fn simplify(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Whether `keyword` appears in `text` at the start of a word. Scripts without
/// capital letters, such as Chinese, may not put spaces between words, so there
/// it can appear anywhere.
fn begins_a_word(text: &str, keyword: &str) -> bool {
    let joins = |c: char| c.is_lowercase() || c.is_ascii_digit();
    let Some(first) = keyword.chars().next() else {
        return false;
    };
    let mut before = None;
    text.char_indices().any(|(at, c)| {
        let mid_word = joins(first) && before.replace(c).is_some_and(joins);
        !mid_word && text[at..].starts_with(keyword)
    })
}

/// Browsers ignore every entry after this many, in each of their two lists.
const MAX_BROWSER_ENTRIES: usize = 1000;

/// Entries for the `URLBlocklist` and `URLAllowlist` policies, which Chrome,
/// Edge and other browsers built on Chromium enforce themselves.
///
/// They are rougher than [`SitePolicy::check_url`] and don't replace it.
/// Browsers compare paths as plain text, so there `/games` also covers
/// `/gamesworld` and misses `/Games`. They can't look for keywords at all.
///
/// The entry `*` stands for every website. The browser's own pages, such as the one
/// for a new tab, aren't covered.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserLists {
    pub block: Vec<String>,
    pub allow: Vec<String>,
    /// How many patterns, counted from the end of the list, didn't fit.
    pub dropped: usize,
}

impl BrowserLists {
    /// The same lists for the `WebsiteFilter` policy of Firefox, which writes them in
    /// another way.
    ///
    /// It can't tell ports apart. So a site that is allowed on one port is allowed on
    /// all of them, and one that is blocked on one port is missing here.
    pub fn for_firefox(&self) -> Self {
        let write = |entry: &String, keep_ports: bool| {
            let (site, path) = entry.split_at(entry.find('/').unwrap_or(entry.len()));
            // The colons inside an IPv6 address don't start a port.
            let port = site.rsplit_once(':').filter(|(_, port)| !port.ends_with(']'));
            let host = port.map_or(site, |(host, _)| host);
            let is_number = host.starts_with('[') || host.parse::<Ipv4Addr>().is_ok();
            let below = if is_number { "" } else { "*." };
            let path = if path.is_empty() { "/" } else { path };
            match host {
                "*" => Some("<all_urls>".to_owned()),
                _ if port.is_some() && !keep_ports => None,
                _ => Some(format!("*://{below}{host}{path}*")),
            }
        };
        Self {
            block: self.block.iter().filter_map(|entry| write(entry, false)).collect(),
            allow: self.allow.iter().filter_map(|entry| write(entry, true)).collect(),
            dropped: self.dropped,
        }
    }
}

/// Reads a list with one pattern on each line. Empty lines are skipped, and so
/// is anything after a `#` at the start of a line or after a space.
pub fn import(text: &str) -> Import<SitePattern, SitePatternError> {
    lists::read(text, |line| match SitePattern::parse(without_comment(line)) {
        Err(SitePatternError::Empty) => Ok(None),
        result => result.map(Some),
    })
}

fn without_comment(line: &str) -> &str {
    let starts_comment =
        |at: &usize| line[..*at].chars().next_back().is_none_or(char::is_whitespace);
    let comment = line.match_indices('#').map(|(at, _)| at).find(starts_comment);
    comment.map_or(line, |at| &line[..at])
}

/// Writes a list that [`import`] reads back.
pub fn export(patterns: &[SitePattern]) -> String {
    patterns.iter().map(|pattern| format!("{pattern}\n")).collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn site(text: &str) -> SitePattern {
        SitePattern::parse(text).unwrap_or_else(|error| panic!("{text:?}: {error}"))
    }

    fn policy(mode: ListMode, patterns: &[&str]) -> SitePolicy {
        let patterns = patterns.iter().map(|text| site(text)).collect();
        SitePolicy { mode, patterns, ..SitePolicy::default() }
    }

    fn covers(pattern: &str, url: &str) -> bool {
        !policy(ListMode::BlockListed, &[pattern]).check_url(url).is_allowed()
    }

    #[test]
    fn a_site_has_a_short_name() {
        for (address, name) in [
            ("https://www.Example.com/a/page?q=1#top", Some("example.com")),
            ("rivers.example", Some("rivers.example")),
            ("http://192.0.2.7:8080/", Some("192.0.2.7")),
            // There is nothing left without its "www.".
            ("https://www.example/", Some("www.example")),
            ("edge://settings", None),
            ("", None),
        ] {
            assert_eq!(site_name(address).as_deref(), name, "{address}");
        }
    }

    #[test]
    fn the_address_of_a_page_keeps_nothing_about_a_person() {
        for (address, kept) in [
            ("atlas.example/maps?user=amira#rivers", Some("https://atlas.example/maps")),
            ("http://amira:secret@atlas.example/a b", Some("http://atlas.example/a%20b")),
            ("view-source:https://atlas.example/?q=1", Some("https://atlas.example/")),
            ("edge://settings/passwords", None),
            ("what is a river", None),
            ("", None),
        ] {
            assert_eq!(page_address(address).as_deref(), kept, "{address}");
        }
    }

    #[test]
    fn each_mode_does_what_it_says() {
        let list = ["example.com"];
        let (listed, other) = ("https://example.com/", "https://other.test/");
        assert!(policy(ListMode::Open, &list).check_url(listed).is_allowed());

        let block = policy(ListMode::BlockListed, &list);
        let by_pattern = Verdict::Blocked(BlockReason::Pattern("example.com".to_owned()));
        assert_eq!(block.check_url(listed), by_pattern);
        assert!(block.check_url(other).is_allowed());

        let only = policy(ListMode::OnlyListed, &list);
        assert!(only.check_url(listed).is_allowed());
        let by_mode = Verdict::Blocked(BlockReason::Mode(ListMode::OnlyListed));
        assert_eq!(only.check_url(other), by_mode);

        assert!(!policy(ListMode::BlockAll, &list).check_url(listed).is_allowed());
    }

    #[test]
    fn patterns_have_one_spelling() {
        for (text, spelling) in [
            ("example.com", "example.com"),
            ("  EXAMPLE.Com. ", "example.com"),
            ("https://example.com/games/", "example.com/games"),
            ("HTTP://www.example.com", "www.example.com"),
            ("*.example.com", "example.com"),
            ("https://*.example.com/*", "example.com"),
            ("example.com/games/*", "example.com/games"),
            ("example.com:8080/a/../b", "example.com:8080/b"),
            ("example.com:80", "example.com:80"),
            ("localhost", "localhost"),
            ("http://localhost:3000/", "localhost:3000"),
            ("192.168.1.2:81", "192.168.1.2:81"),
            ("[::1]:8080", "[::1]:8080"),
            ("bücher.example/Käse", "xn--bcher-kva.example/K%C3%A4se"),
            ("youtube.com/@school", "youtube.com/@school"),
            ("my_site.example.com", "my_site.example.com"),
            ("bbc.co.uk", "bbc.co.uk"),
            ("http://example.com@evil.test/", "evil.test"),
        ] {
            assert_eq!(site(text).to_string(), spelling, "{text:?}");
        }
    }

    #[test]
    fn unusable_patterns_are_refused() {
        use SitePatternError::*;
        for (text, error) in [
            ("", Empty),
            ("   ", Empty),
            ("hello world", NotASite),
            ("example..com", NotASite),
            (".example.com", NotASite),
            ("-.com", NotASite),
            ("exa$mple.com", NotASite),
            ("kid@example.com", NotASite),
            ("https://", NotASite),
            ("/games", NotASite),
            ("https:///games", NotASite),
            ("1.2.3", NotASite),
            ("300.1.1.1", NotASite),
            ("0x7f.0.0.1", NotASite),
            ("example.com:0", Port),
            ("example.com:99999", Port),
            ("example.com:http", Port),
            ("*", Wildcard),
            ("www.*.com", Wildcard),
            ("*example.com", Wildcard),
            ("example.com/*/x", Wildcard),
            ("example.com/watch?v=1", HasQuery),
            ("example.com/#/games", HasQuery),
            ("ftp://example.com", Scheme("ftp".to_owned())),
            ("chrome://settings", Scheme("chrome".to_owned())),
            ("com", TooBroad("com".to_owned())),
            ("*.com", TooBroad("com".to_owned())),
            ("co.uk", TooBroad("co.uk".to_owned())),
            ("https://com.au/", TooBroad("com.au".to_owned())),
        ] {
            assert_eq!(SitePattern::parse(text), Err(error), "{text:?}");
        }
        assert_eq!(SitePattern::parse(&format!("{}.com", "a".repeat(64))), Err(NotASite));
        assert_eq!(SitePattern::parse(&format!("{}com", "a.".repeat(130))), Err(NotASite));
    }

    #[test]
    fn a_site_covers_its_subdomains_only() {
        for url in [
            "https://example.com",
            "http://example.com/any/page?q=1",
            "https://www.example.com/",
            "https://a.b.example.com/",
            "https://EXAMPLE.COM./",
            "https://example.com:8443/",
            "example.com/without/a/scheme",
        ] {
            assert!(covers("example.com", url), "{url}");
        }
        for url in [
            "https://notexample.com/",
            "https://example.com.evil.test/",
            "https://evil.test/example.com",
            "https://evil.test/?u=https://example.com",
            "https://example.org/",
            "http://example.com@evil.test/",
            r"https://evil.test\.example.com/",
        ] {
            assert!(!covers("example.com", url), "{url}");
        }
        assert!(!covers("www.example.com", "https://example.com/"));
    }

    #[test]
    fn a_disguised_address_is_still_blocked() {
        for url in [
            "http://example.com@evil.test/",
            r"http://evil.test\@example.com/",
            "https://ev%69l.test/",
            "https://evil。test/",
            "https://evil.test./",
            "view-source:https://evil.test/",
            "blob:https://evil.test/42",
        ] {
            assert!(covers("evil.test", url), "{url}");
        }
        for url in ["http://2130706433/", "http://0177.0.0.1/", "http://[::ffff:7f00:1]/"] {
            assert!(covers("127.0.0.1", url), "{url}");
        }
    }

    #[test]
    fn a_path_stops_at_whole_steps() {
        for url in [
            "https://example.com/games",
            "https://example.com/games/",
            "https://example.com/games/chess",
            "https://www.example.com/Games?x#y",
            "https://example.com//games",
            "https://example.com/%67ames",
            "https://example.com/x/../games",
            "https://example.com/games%2Fchess",
        ] {
            assert!(covers("example.com/games", url), "{url}");
        }
        for url in [
            "https://example.com/",
            "https://example.com/gamesworld",
            "https://example.com/x/games",
            "https://example.com/games/../x",
            "https://example.com/?/games",
        ] {
            assert!(!covers("example.com/games", url), "{url}");
        }
    }

    #[test]
    fn a_port_limits_a_pattern() {
        assert!(covers("example.com:8080", "http://example.com:8080/x"));
        assert!(!covers("example.com:8080", "http://example.com/x"));
        assert!(covers("example.com:443", "https://example.com/"));
        assert!(!covers("example.com:443", "http://example.com/"));
    }

    #[test]
    fn strict_modes_leave_only_empty_tabs() {
        for mode in [ListMode::OnlyListed, ListMode::BlockAll] {
            let policy = policy(mode, &[]);
            for url in ["", "about:blank", "chrome://newtab/", "edge://newtab"] {
                assert!(policy.check_url(url).is_allowed(), "{url:?}");
            }
            for url in ["file:///E:/game.html", "chrome://dino", "data:text/html,x", "not a url"] {
                assert!(!policy.check_url(url).is_allowed(), "{url:?}");
            }
        }
        let block = policy(ListMode::BlockListed, &["example.com"]);
        assert!(block.check_url("file:///C:/worksheet.pdf").is_allowed());
    }

    #[test]
    fn the_page_students_are_sent_to_stays_open() {
        let blocked_site = "https://school.example/blocked?from=game";
        for mode in [ListMode::BlockListed, ListMode::OnlyListed, ListMode::BlockAll] {
            let mut policy = policy(mode, &["school.example"]);
            if mode == ListMode::OnlyListed {
                policy.patterns.clear();
            }
            policy.keywords = vec!["games".to_owned()];
            policy.on_block = OnBlock::Redirect("https://www.school.example/blocked?a=1".into());
            for url in [blocked_site, "http://www.school.example/blocked/"] {
                assert!(policy.check_url(url).is_allowed(), "{mode:?} {url}");
                assert!(policy.check_page(url, "Games are off").is_allowed(), "{mode:?} {url}");
                assert!(!blocked_in_browser(&policy.browser_lists(), url), "{mode:?} {url}");
            }
            assert!(!policy.check_url("https://school.example/other").is_allowed());
            assert!(!policy.check_page("about:blank", "Games").is_allowed());
        }
    }

    #[test]
    fn a_useless_redirect_opens_nothing() {
        for target in ["", "not a url", "about:blank", "https://www.com/x"] {
            let mut policy = policy(ListMode::BlockAll, &[]);
            policy.on_block = OnBlock::Redirect(target.to_owned());
            assert!(!policy.check_url("https://example.com/x").is_allowed(), "{target:?}");
        }
    }

    /// A browser gets this as it is, so it must not be anything else than an address.
    #[test]
    fn a_redirect_is_a_full_address() {
        let address = |target: &str| {
            let on_block = OnBlock::Redirect(target.to_owned());
            SitePolicy { on_block, ..SitePolicy::default() }.redirect_address()
        };
        for (target, full) in [
            (" school.example ", "https://school.example/"),
            ("http://intranet:8080/rules?class=7", "http://intranet:8080/rules?class=7"),
            ("school.example/a \"b\"", "https://school.example/a%20%22b%22"),
            // Nothing that a browser could take for an option.
            ("--new-window", "https://--new-window/"),
        ] {
            assert_eq!(address(target).as_deref(), Some(full), "{target:?}");
        }
        for target in ["", "file:///C:/x.html", "ftp://school.example", "C:\\x.exe"] {
            assert_eq!(address(target), None, "{target:?}");
        }
        assert_eq!(SitePolicy::default().redirect_address(), None);
    }

    fn title_blocked(keyword: &str, title: &str) -> bool {
        let policy =
            SitePolicy { keywords: vec![String::new(), keyword.to_owned()], ..Default::default() };
        !policy.check_title(title).is_allowed()
    }

    #[test]
    fn keywords_are_found_at_the_start_of_a_word() {
        assert!(title_blocked("game", "Free GAMES online"));
        assert!(title_blocked("  Cool  math ", "Play cool\u{A0}math now"));
        assert!(title_blocked("unblocked", "Chess-unblocked"));
        assert!(title_blocked("игры", "Лучшие Игры"));
        assert!(title_blocked("游戏", "免费小游戏大全"));
        assert!(title_blocked("an an", "ban an an"));
        assert!(!title_blocked("sex", "Essex and Middlesex"));
        assert!(!title_blocked("game", "Endgame"));
        assert!(!title_blocked("ü", "Mücke"));
        assert!(!title_blocked("game", "") && !title_blocked(" ", "anything"));
    }

    #[test]
    fn the_keyword_is_named_in_the_reason() {
        let policy = SitePolicy { keywords: vec!["Game".to_owned()], ..Default::default() };
        let reason = BlockReason::Keyword("Game".to_owned());
        assert_eq!(policy.check_title("game on"), Verdict::Blocked(reason));
    }

    #[test]
    fn lists_are_read_and_written() {
        let text = "\u{FEFF}# Maths\r\nexample.com\r\n\r\n  https://a.test/x  # good one\n\
                    com\nb.test#part\n#c.test\nd.test";
        let import = import(text);
        assert_eq!(import.patterns, [site("example.com"), site("a.test/x"), site("d.test")]);
        assert_eq!(
            import.errors,
            [(5, SitePatternError::TooBroad("com".to_owned())), (6, SitePatternError::HasQuery),],
        );
        assert_eq!(export(&import.patterns), "example.com\na.test/x\nd.test\n");
        assert_eq!(super::import(""), Import { patterns: vec![], errors: vec![] });
    }

    #[test]
    fn browser_lists_for_each_mode() {
        let list = ["*.example.com", "https://a.test:8080/x/", "192.168.1.2"];
        let entries = ["example.com", "a.test:8080/x", "192.168.1.2"].map(str::to_owned).to_vec();
        let lists = |mode| policy(mode, &list).browser_lists();
        assert_eq!(lists(ListMode::Open), BrowserLists::default());
        let block = lists(ListMode::BlockListed);
        assert_eq!((&block.block, &block.allow), (&entries, &vec![]));
        let only = lists(ListMode::OnlyListed);
        assert_eq!((&only.block, &only.allow), (&vec!["*".to_owned()], &entries));
        let all = lists(ListMode::BlockAll);
        assert_eq!((&all.block, &all.allow), (&vec!["*".to_owned()], &vec![]));
    }

    #[test]
    fn firefox_gets_its_own_spelling() {
        let list = ["example.com", "a.test:8080/x", "192.168.1.2/y", "[::1]", "[::1]:80"];
        let lists = |mode| policy(mode, &list).browser_lists().for_firefox();
        let block = lists(ListMode::BlockListed);
        let entries = ["*://*.example.com/*", "*://192.168.1.2/y*", "*://[::1]/*"];
        assert_eq!((block.block, block.allow), (entries.map(str::to_owned).to_vec(), vec![]));
        let only = lists(ListMode::OnlyListed);
        assert_eq!(only.block, ["<all_urls>"]);
        assert_eq!(
            only.allow,
            [
                "*://*.example.com/*",
                "*://*.a.test/x*",
                "*://192.168.1.2/y*",
                "*://[::1]/*",
                "*://[::1]/*",
            ],
        );
    }

    #[test]
    fn entries_that_do_not_fit_are_counted() {
        let patterns: Vec<_> = (0..1003).map(|n| site(&format!("site{n}.test"))).collect();
        let mut policy = SitePolicy { patterns, ..policy(ListMode::BlockListed, &[]) };
        let lists = policy.browser_lists();
        assert_eq!((lists.block.len(), lists.allow.len(), lists.dropped), (1000, 0, 3));

        policy.mode = ListMode::OnlyListed;
        policy.on_block = OnBlock::Redirect("https://school.example/".to_owned());
        let lists = policy.browser_lists();
        assert_eq!((lists.block.len(), lists.allow.len(), lists.dropped), (1, 1000, 4));
        assert_eq!(lists.allow[0], "school.example");

        policy.mode = ListMode::BlockAll;
        assert_eq!(policy.browser_lists().dropped, 0);
    }

    /// One entry as Chromium reads it, for the kinds of entry we write. Follows
    /// `FilterToComponents` and `FilterTakesPrecedence` in its source.
    struct Filter {
        allow: bool,
        host: String,
        port: Option<u16>,
        path: String,
    }

    impl Filter {
        fn read(text: &str, allow: bool) -> Self {
            let (authority, path) = text.split_at(text.find('/').unwrap_or(text.len()));
            let (host, port) = match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(port.parse().unwrap())),
                None => (authority, None),
            };
            let host = if host == "*" { String::new() } else { host.to_owned() };
            Self { allow, host, port, path: path.to_owned() }
        }

        fn matches(&self, url: &Url) -> bool {
            let host = url.host_str().unwrap();
            (self.host.is_empty() || format!(".{host}").ends_with(&format!(".{}", self.host)))
                && self.port.is_none_or(|port| url.port_or_known_default() == Some(port))
                && url.path().starts_with(&self.path)
        }
    }

    fn blocked_in_browser(lists: &BrowserLists, url: &str) -> bool {
        let url = Url::parse(url).unwrap();
        let read = |list: &[String], allow| -> Vec<_> {
            list.iter().map(|text| Filter::read(text, allow)).collect()
        };
        read(&lists.block, false)
            .into_iter()
            .chain(read(&lists.allow, true))
            .filter(|filter| filter.matches(&url))
            .max_by_key(|filter| (filter.host.len(), filter.path.len(), filter.allow))
            .is_some_and(|filter| !filter.allow)
    }

    #[test]
    fn browsers_compare_paths_as_plain_text() {
        let block = policy(ListMode::BlockListed, &["example.com/games"]);
        let similar = "https://example.com/gamesworld";
        assert!(blocked_in_browser(&block.browser_lists(), similar));
        assert!(block.check_url(similar).is_allowed());
    }

    proptest! {
        #[test]
        fn parsing_never_panics(text in any::<String>()) {
            let _ = SitePattern::parse(&text);
            import(&text);
            policy(ListMode::OnlyListed, &["example.com/x"]).check_page(&text, &text);
        }

        #[test]
        fn a_pattern_survives_being_written_and_read(
            text in r"(https?://)?(\*\.)?[a-zA-Z0-9.:/\\@%é*_-]{0,20}(\.com|\.co\.uk|)[/a-zA-Z%2.]{0,8}",
        ) {
            if let Ok(pattern) = SitePattern::parse(&text) {
                prop_assert_eq!(SitePattern::parse(&pattern.to_string()), Ok(pattern));
            }
        }

        #[test]
        fn a_list_survives_export_and_import(
            texts in prop::collection::vec("[a-z]{1,5}[.](test|example)(:[1-9]{1,4})?(/[a-z]{1,3}){0,2}", 0..8),
        ) {
            let patterns: Vec<_> = texts.iter().map(|text| site(text)).collect();
            prop_assert_eq!(import(&export(&patterns)), Import { patterns, errors: vec![] });
        }

        /// Our own check and the browser's must agree wherever paths aren't
        /// ambiguous.
        #[test]
        fn browsers_reach_the_same_verdict(
            only in any::<bool>(),
            patterns in prop::collection::vec("([ab][.])?[ab][.]test(:81)?(/x|/y|/x/z)?", 0..5),
            url in "http://([ab][.]){0,2}[ab][.]test(:81)?/(x|y|x/z|x/z/x)?",
        ) {
            let mode = if only { ListMode::OnlyListed } else { ListMode::BlockListed };
            let texts: Vec<_> = patterns.iter().map(String::as_str).collect();
            let policy = policy(mode, &texts);
            prop_assert_eq!(
                policy.check_url(&url).is_allowed(),
                !blocked_in_browser(&policy.browser_lists(), &url),
            );
        }
    }
}
