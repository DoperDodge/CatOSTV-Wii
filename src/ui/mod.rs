//! Screen drawing, separated from the app logic in `src/bin/` so the same
//! code can be rendered to images (see `preview`).

pub mod files;
pub mod fin;
pub mod installer;
#[cfg(test)]
mod preview;
pub mod running;
pub mod saver;
pub mod services;
pub mod shell;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod updates;
pub mod wii;
