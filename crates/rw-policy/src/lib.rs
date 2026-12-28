//! Decides which apps and websites are allowed, when a schedule applies, and
//! when a student's time for the day has run out.
//!
//! Nothing here reads a clock, a file or the running system. Callers pass in
//! what they know and act on the answer.
//!
//! Work out dates and times in the school's own time zone, not the one Windows
//! is set to. Any student can change that one without a password, which would
//! shift every schedule and bring tomorrow's time allowance forward.

pub mod apps;
mod essential;
pub mod limits;
pub mod lists;
pub mod password;
mod paths;
mod place;
pub mod ruleset;
pub mod schedule;
pub mod sites;
mod wildcard;

/// A number that is too high for what it describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{value} is too high; the most allowed is {max}")]
pub struct OutOfRange {
    pub value: u16,
    pub max: u16,
}
