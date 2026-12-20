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

pub use device::adapter_identity_matches;
#[cfg(windows)]
pub use npcap::{DriverError, driver_service_usable, driver_status, probe_packet_path, system_dir};
pub use session::{
    Rejection, SessionConfig, SessionHandle, SessionManager, SessionOutcome, SessionSnapshot,
    SessionStatus,
};
#[cfg(feature = "cli")]
pub use settings::cli_settings;
pub use settings::{MAX_USERNAME_BYTES, Settings, validate_credentials};
