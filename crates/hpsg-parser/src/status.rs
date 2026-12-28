//! The parse status of a sentence, as a message (the `parse_status` of the
//! outputs).

use crate::chart::Status;
use crate::sentence::Failure;

/// The statuses besides those of the parse ([`status_message`]).
pub mod parse_status {
    pub const SUCCESS: &str = "success";
    pub const FRAGMENTAL: &str = "fragmental parse";
    /// No derivation's semantics could be built.
    pub const SEMANTICS_ERROR: &str = "semantics error";
    /// A sentence without words (an empty line of the input).
    pub const EMPTY_LINE: &str = "empty line";
    /// A sentence longer than the encoder's input (of the supertagger), not
    /// parsed.
    pub const TEXT_TOO_LONG: &str = "text too long for the encoder";
}

/// The status of a sentence without an analysis.
pub fn failure_status(f: &Failure) -> &'static str {
    match f {
        Failure::Parse(s) => status_message(*s),
        Failure::Semantics(_) => parse_status::SEMANTICS_ERROR,
    }
}

/// The status of a parse (the message for each status).
pub fn status_message(status: Status) -> &'static str {
    match status {
        Status::Success => parse_status::SUCCESS,
        Status::NoParse => "no successful parse",
        Status::UnknownWord(_) => "lexical entry assignment error",
        Status::Empty => parse_status::EMPTY_LINE,
        Status::TooLong => "sentence length limit exceeded",
        Status::EdgeLimit => "edge number limit exceeded",
        Status::StoreLimit => "memory limit exceeded",
        Status::TimeLimit => "time limit exceeded",
    }
}
