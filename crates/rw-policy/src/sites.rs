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
