//! Over the control socket of `fernsicht-host-agent`; `share` sets its
//! service up.

use std::path::{Path, PathBuf};

use fernsicht_host_agent::control::{self, Request};
pub use fernsicht_host_agent::control::{PairingOpened, Status};

pub use crate::share::{HostService, install, uninstall};

/// Its control socket, where a running host has it.
pub fn control_path() -> PathBuf {
    control::running_host_path()
}

/// What is installed here, and what this app could install.
pub fn service() -> Option<HostService> {
    Some(crate::share::status())
}

/// Its status, if one runs.
pub fn status(control: &Path) -> Option<Status> {
    control::ask(control, &Request::Status).ok()
}

/// The fingerprint of its key.
pub fn key(status: Status) -> String {
    status.key
}

/// Opens pairing: the PIN for the new device.
pub fn open_pairing(control: &Path) -> anyhow::Result<PairingOpened> {
    control::ask(control, &Request::Pair)
}

pub fn set_gpu_boost(control: &Path, on: bool) -> anyhow::Result<()> {
    let gpu_boost = Some(on);
    control::request(control, &Request::Set { gpu_boost }).map(drop)
}

/// Whether a paired device may only watch.
pub fn set_view_only(control: &Path, device: &str, on: bool) -> anyhow::Result<()> {
    let request = Request::Access {
        device: device.to_owned(),
        view_only: on,
    };
    control::request(control, &request).map(drop)
}

/// Removes a paired device.
pub fn unpair(control: &Path, device: &str) -> anyhow::Result<()> {
    let device = Some(device.to_owned());
    control::request(control, &Request::Unpair { device }).map(drop)
}

/// Sends a file or folder to the device connected with it.
pub fn send(control: &Path, path: &Path) -> anyhow::Result<()> {
    control::send_path(control, path).map(drop)
}
