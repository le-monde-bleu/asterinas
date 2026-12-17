// SPDX-License-Identifier: MPL-2.0

use ostd::mm::VmIo;

use super::SyscallReturn;
use crate::{
    fs::{
        file::{
            CreationFlags, StatusFlags,
            file_table::{FdFlags, FileTableInsert, RawFileDesc},
        },
        pipe,
    },
    prelude::*,
};

pub(super) fn sys_pipe2(fds: Vaddr, flags: u32, ctx: &Context) -> Result<SyscallReturn> {
    debug!("flags: {:?}", flags);

    const VALID_FLAGS: u32 = CreationFlags::O_CLOEXEC.bits()
        | StatusFlags::O_NONBLOCK.bits()
        | StatusFlags::O_DIRECT.bits();
    if flags & !VALID_FLAGS != 0 {
        return Err(errno!(EINVAL, "invalid pipe flags"));
    }

    let status_flags = StatusFlags::from_bits_truncate(flags);
    let (pipe_reader, pipe_writer) = pipe::new_file_pair(status_flags)?;

    let creation_flags = CreationFlags::from_bits_truncate(flags);
    let fd_flags = if creation_flags.contains(CreationFlags::O_CLOEXEC) {
        FdFlags::CLOEXEC
    } else {
        FdFlags::empty()
    };

    let file_table = ctx.thread_local.borrow_file_table();
    file_table.insert_pair_with_copyout([pipe_reader, pipe_writer], fd_flags, |[read, write]| {
        let pair = PipeFds {
            reader_raw_fd: read,
            writer_raw_fd: write,
        };
        ctx.user_space().write_val(fds, &pair)?;
        Ok(())
    })?;

    Ok(SyscallReturn::Return(0))
}

pub(super) fn sys_pipe(fds: Vaddr, ctx: &Context) -> Result<SyscallReturn> {
    sys_pipe2(fds, 0, ctx)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod)]
struct PipeFds {
    reader_raw_fd: RawFileDesc,
    writer_raw_fd: RawFileDesc,
}
