// SPDX-License-Identifier: MPL-2.0

//! Access to VirtIO block devices discovered at boot.
//!
//! Call from the application entry point passed to [crate::boot], after
//! device registration and request worker creation. Synchronous I/O can sleep.

pub use aster_block::{BlockDevice, SECTOR_SIZE, bio::BioStatus, lookup_by_name};
use aster_virtio::device::block::device::BlockDevice as VirtioBlockDevice;
use ostd::task::TaskOptions;

#[cfg(feature = "withdraw-check")]
pub use aster_block::bio::{BioSegment, ExitRead};

/// Acceptance only. Run before mounting the disposable Ext2 disk.
#[cfg(feature = "withdraw-check")]
pub fn check_withdrawal() -> bool {
    let Some(disk) = lookup_by_name("vda") else {
        return false;
    };
    for _ in 0..32 {
        for withdraw in [true, false] {
            if !aster_block::bio::check_read_delivery(disk.as_ref(), withdraw) {
                return false;
            }
        }
    }
    ostd::early_println!("BIO drained withdrawn=32 delivered=32 segments_released=64");
    true
}

pub(crate) fn start_workers() -> ostd::Result<()> {
    for device in aster_block::collect_all() {
        if let Some(worker) = VirtioBlockDevice::request_worker(&device) {
            TaskOptions::new(worker).spawn()?;
        }
    }
    Ok(())
}
