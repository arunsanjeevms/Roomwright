//! Reports about how PCs are used.
//!
//! A [`Report`] takes notes one after the other and adds them up as somebody has asked in
//! a [`Question`]. What comes out is a [`Table`], which can be shown or saved as a file.

mod csv;
mod read;
mod report;
mod table;
mod xlsx;
mod zip;

pub use csv::to_csv;
pub use read::read_csv;
pub use report::{About, By, Question, Report};
pub use table::{Cell, Column, Table, Width};
pub use xlsx::{to_workbook, to_xlsx};
