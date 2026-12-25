//! No host for this system: the same functions as on Linux, which find none.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// What a host here would answer: there is none, so no value either.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
pub enum NoHost {}

pub type Status = NoHost;
pub type PairingOpened = NoHost;
pub type HostService = NoHost;

fn none<T>() -> anyhow::Result<T> {
    anyhow::bail!("there is no host for this system")
}

pub fn control_path() -> PathBuf {
    PathBuf::new()
}

pub fn service() -> Option<HostService> {
    None
}

pub fn status(_control: &Path) -> Option<Status> {
    None
}

pub fn key(status: Status) -> String {
    match status {}
}

pub fn open_pairing(_control: &Path) -> anyhow::Result<PairingOpened> {
    none()
}

pub fn set_gpu_boost(_control: &Path, _on: bool) -> anyhow::Result<()> {
    none()
}

pub fn set_view_only(_control: &Path, _device: &str, _on: bool) -> anyhow::Result<()> {
    none()
}

pub fn unpair(_control: &Path, _device: &str) -> anyhow::Result<()> {
    none()
}

pub fn send(_control: &Path, _path: &Path) -> anyhow::Result<()> {
    anyhow::bail!("no session to send it to")
}

pub fn install() -> anyhow::Result<()> {
    none()
}

pub fn uninstall() -> anyhow::Result<()> {
    none()
}
