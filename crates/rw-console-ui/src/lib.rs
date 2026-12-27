//! The teacher console's windows, generated from `ui/*.slint`.
//!
//! They have a crate of their own because generated code is slow to compile.
//! Changing what the console does then doesn't rebuild how it looks.

slint::include_modules!();
