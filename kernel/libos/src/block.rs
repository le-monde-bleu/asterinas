// SPDX-License-Identifier: MPL-2.0

//! Access to VirtIO block devices discovered at boot.
//!
//! Call from the application entry point passed to [crate::boot], after
//! device registration and request worker creation. Synchronous I/O can sleep.

pub use aster_block::{BlockDevice, SECTOR_SIZE, bio::BioStatus, lookup_by_name};
use aster_virtio::device::block::device::BlockDevice as VirtioBlockDevice;
use ostd::task::TaskOptions;

pub(crate) fn start_workers() -> ostd::Result<()> {
    for device in aster_block::collect_all() {
        if let Some(worker) = VirtioBlockDevice::request_worker(&device) {
            TaskOptions::new(worker).spawn()?;
        }
    }
    Ok(())
}
