//! The questions this build answers with code rather than with entailment.
//!
//! One list, read by every binary that needs it: which readers exist is a fact about
//! the program, and writing it down twice — once where the answers are dispatched and
//! once where availability is reported — is how the two come to disagree quietly, with
//! a capability reported as orphaned while something else answers it all the same.
//!
//! Presence here says nothing about whether a question may be asked. A contract decides
//! that: these names refuse until one declares them, and declaring one is an enablement
//! act rather than a discovery. So this file is deliberately dumb — names and their
//! order, no policy.

/// Readers implemented in this build, keyed by the name a declaration or a caller
/// uses. `health` sits here alongside the domain readers because it too is code: the
/// staleness comparison reads declared dates against a clock the caller supplies.
pub const READERS: &[&str] = &[
    "makers-of", "steps-of", "nodes-of", "carries-adjective", "limits-of", "roll",
    "sections-of", "section", "health",
];
