//! An article's states derived from the acts that amend it: an act's
//! instructions read, then applied to the state before it. No I/O.

pub mod act;
pub mod apply;
pub mod country;
pub mod in_force;
pub mod refs;
pub mod resolve;
mod simplify;
pub mod wording;

pub use act::{annexed_articles, read_act, ActArticle, Edge, Instruction, Op, Stop, Target};
pub use apply::{apply, apply_in_act, Failure, Shift};
pub use refs::{Nature, Rank, TextRef, Unit};
pub use resolve::{is_pseudo, Index, Resolved};
pub use simplify::{canonical, simplify};
pub use wording::Wording;
