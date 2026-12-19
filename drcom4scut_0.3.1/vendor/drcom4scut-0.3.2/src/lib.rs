#![feature(ip)]

mod device;
mod eap;
mod eap_relay;
mod logger;
#[cfg(windows)]
mod npcap;
#[cfg(all(windows, feature = "offline-tests"))]
pub mod offline;
mod session;
mod settings;
mod socket;
mod udp;
mod util;

#[cfg(windows)]
pub use npcap::{DriverError, driver_status, probe_packet_path, system_dir};
pub use session::{
    SessionConfig, SessionHandle, SessionManager, SessionOutcome, SessionSnapshot, SessionStatus,
};
pub use settings::Settings;
#[cfg(feature = "cli")]
pub use settings::cli_settings;
