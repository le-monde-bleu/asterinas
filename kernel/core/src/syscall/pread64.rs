// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{
    fs,
    fs::file::file_table::{RawFileDesc, get_file_fast},
    prelude::*,
};

pub(super) fn sys_pread64(
    raw_fd: RawFileDesc,
    user_buf_ptr: Vaddr,
    user_buf_len: usize,
    offset: i64,
    ctx: &Context,
) -> Result<SyscallReturn> {
    debug!(
        "raw_fd = {}, buf = 0x{:x}, user_buf_len = 0x{:x}, offset = 0x{:x}",
        raw_fd, user_buf_ptr, user_buf_len, offset
    );

    let mut table = ctx.thread_local.borrow_file_table_mut();
    let table_ref = &mut table;
    let read_len = aster_linux_ops::pread64(
        offset,
        user_buf_len,
        || errno!(EINVAL),
        move || Ok(get_file_fast!(table_ref, raw_fd.try_into()?)),
        |file, start, len| {
            let user_space = ctx.user_space();
            let mut writer = user_space.writer(user_buf_ptr, len)?;
            file.read_at(start, &mut writer)
        },
        |file| fs::vfs::notify::on_access(file),
    )?;
    Ok(SyscallReturn::Return(read_len as _))
}
