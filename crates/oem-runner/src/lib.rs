//! `oem-runner` builds the runnable bundle that links vendor ROM content onto
//! a Waydroid rootfs:
//!
//! * [`overlay`]: safe OverlayFS mount plan and `mount_oem_overlay.sh` /
//!   `unmount_oem_overlay.sh` scripts.
//! * [`prop_builder`]: conflict-free `oem-bridge.prop` synthesized from the
//!   ROM dump's `build.prop`.
//! * [`init_injector`]: `oem_bridge_init.rc` that starts hal-mocks stub
//!   services on boot.
//! * [`bundle`]: end-to-end `prepare` orchestration.

pub mod bundle;
pub mod init_injector;
pub mod overlay;
pub mod prop_builder;

pub use bundle::{Bundle, Options, prepare};
