//! The Wii Remote, from its buttons and infrared camera to CatosTV and the
//! app in front.
//!
//! What decides anything here is pure (no devices, no clock): input with a
//! time goes in, what to do comes out. `catostv-inputd` owns the devices
//! (`bin/inputd/wiimote.rs`), the shell shows the settings.
//!
//! | Module       | What |
//! |--------------|------|
//! | [`device`]   | Names of the remote's parts, revision, battery bars |
//! | [`button`]   | The same buttons and sticks for every remote and extension |
//! | [`action`]   | What a button can do |
//! | [`bindings`] | Presses, long presses and chords → actions |
//! | [`profile`]  | Named sets of bindings, conflicts, the way Home |
//! | [`config`]   | `wiimote.conf`: settings and profiles on disk |
//! | [`pointer`]  | Infrared dots (or motion, or a stick) → the hand |
//! | `lights`     | Whether somebody moves the remote, or it lies there |
//! | [`engine`]   | What a press or movement does, given what is on screen |
//! | [`seat`]     | Several remotes, one screen |
//! | [`parts`]    | The remotes' devices in `/dev/input` and `/sys`, and their events |
//! | [`lend`]     | A game gets the remotes themselves, and CatosTV gets them back |
//! | [`raw`]      | The reports of a remote that is lent |
//! | [`pad`]      | The controller games see |
//! | [`pairing`]  | Finding and connecting a new remote |
//! | [`status`]   | Messages between the service and the shell |
//! | [`report`]   | The state of it all, for an issue |
//! | [`theme`]    | The hand as the pointer of the whole system |
//!
//! See `docs/WII-REMOTE-ARCHITECTURE.md` for how it fits together.

pub mod action;
pub mod bindings;
pub mod button;
pub mod config;
pub mod device;
pub mod engine;
pub mod lend;
mod lights;
pub mod pad;
pub mod pairing;
pub mod parts;
pub mod pointer;
pub mod profile;
pub mod raw;
pub mod report;
pub mod seat;
#[cfg(test)]
pub(crate) mod sim;
pub mod status;
pub mod theme;
