// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{
    fs,
    fs::{
        file::file_table::{RawFileDesc, get_file_fast},
        utils::PATH_MAX,
        vfs::path::{AT_FDCWD, EmptyPathStr, FsPath},
    },
    prelude::*,
    process::ResourceType,
};

pub(super) fn sys_ftruncate(
    raw_fd: RawFileDesc,
    len: isize,
    ctx: &Context,
) -> Result<SyscallReturn> {
    debug!("raw_fd = {}, length = {}", raw_fd, len);

    let size = check_length(len, ctx)?;

    let mut file_table = ctx.thread_local.borrow_file_table_mut();
    let file = get_file_fast!(&mut file_table, raw_fd.try_into()?);
    file.resize(size)?;
    fs::vfs::notify::on_change(file.path());
    Ok(SyscallReturn::Return(0))
}

pub(super) fn sys_truncate(path_ptr: Vaddr, len: isize, ctx: &Context) -> Result<SyscallReturn> {
    let path_name = ctx.user_space().read_cstring(path_ptr, PATH_MAX)?;
    debug!("path = {:?}, length = {}", path_name, len);

    let size = check_length(len, ctx)?;

    let dir_path = {
        let path_name = path_name.to_string_lossy();
        let fs_path = FsPath::from_fd_at(AT_FDCWD, &path_name, EmptyPathStr::Reject)?;
        ctx.thread_local
            .borrow_fs()
            .resolver()
            .read()
            .lookup(&fs_path)?
    };
    dir_path.resize(size)?;
    fs::vfs::notify::on_change(&dir_path);
    Ok(SyscallReturn::Return(0))
}

fn check_length(len: isize, ctx: &Context) -> Result<usize> {
    use aster_linux_ops::writeback::{LengthError, truncate_length};
    let max_file_size = {
        let resource_limits = ctx.process.resource_limits();
        resource_limits
            .get_rlimit(ResourceType::RLIMIT_FSIZE)
            .get_cur() as usize
    };
    truncate_length(len, max_file_size).map_err(|e| match e {
        LengthError::Negative => errno!(EINVAL, "negative length"),
        LengthError::TooLarge => errno!(EFBIG, "file size limit exceeded"),
    })
}
