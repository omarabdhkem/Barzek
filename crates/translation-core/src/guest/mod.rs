//! The guest side of the engine: the ARM64 ELF loader, the code map it builds
//! for the translator, and the images the tests load through both.
//!
//! The loader lives here rather than in the Android bridge because it is engine
//! work: an image is loaded, mapped into guest memory and translated the same
//! way whether the caller is a phone's `NativeBridge` or the command-line tool.
//! The bridge re-exports these modules, so `proxy_bridge::elf` and
//! `proxy_bridge::code_map` are the same types rather than a second copy.

pub mod address_space;
pub mod code_map;
pub mod elf;
#[doc(hidden)]
pub mod fixtures;
#[doc(hidden)]
pub mod images;
