// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{
    fs::file::{
        SyncMode,
        file_table::{RawFileDesc, get_file_fast},
    },
    prelude::*,
};

pub(super) fn sys_fsync(raw_fd: RawFileDesc, ctx: &Context) -> Result<SyscallReturn> {
    sync_file(raw_fd, ctx, SyncMode::Full)
}

pub(super) fn sys_fdatasync(raw_fd: RawFileDesc, ctx: &Context) -> Result<SyscallReturn> {
    sync_file(raw_fd, ctx, SyncMode::Data)
}

fn sync_file(raw_fd: RawFileDesc, ctx: &Context, mode: SyncMode) -> Result<SyscallReturn> {
    use aster_linux_ops::writeback::{Capability, Target, synchronize};
    debug!("raw_fd = {}, mode = {:?}", raw_fd, mode);
    let mut file_table = ctx.thread_local.borrow_file_table_mut();
    let file = get_file_fast!(&mut file_table, raw_fd.try_into()?);
    // FileLike decides how a directory or a special file implements each intent.
    synchronize(
        mode,
        Capability::Native,
        errno!(EINVAL, "unsupported sync"),
        |target| {
            let Target::File(mode) = target else {
                unreachable!()
            };
            file.sync(mode)
        },
    )?;
    Ok(SyscallReturn::Return(0))
}
