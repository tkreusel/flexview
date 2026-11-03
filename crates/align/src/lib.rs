//! flexview-align: sequence alignment and structure superposition.
//!
//! Pure computation over coordinates and sequences; callers decide what to
//! move. `matchmaker` is the entry point used by the `matchmaker` command.

pub mod matchmaker;
pub mod seqalign;
pub mod superpose;

pub use matchmaker::{ChainSeq, MatchError, MatchParams, MatchResult, chain_sequences, matchmaker};
pub use seqalign::SsScoring;
