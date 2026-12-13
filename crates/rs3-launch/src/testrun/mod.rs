//! TEST RUN: the launcher plays a list of tests in one running game, sets each scene
//! up, shows a card, takes the tester's verdict and writes a results file tools read.
//! Nothing here runs unless the game was
//! started as a TEST RUN.

pub mod aid;
pub mod card;
pub mod drive;
pub mod list;
pub mod preflight;
pub mod results;
pub mod runner;
