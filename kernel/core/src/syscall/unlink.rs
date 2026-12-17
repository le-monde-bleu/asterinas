// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{
    fs::{
        file::{InodeType, file_table::RawFileDesc},
        vfs::path::{AT_FDCWD, EmptyPathStr, FsPath, SplitPath, SplitPathError},
    },
    prelude::*,
    syscall::constants::MAX_FILENAME_LEN,
};

pub(super) fn sys_unlinkat(
    dirfd: RawFileDesc,
    path_addr: Vaddr,
    flags: u32,
    ctx: &Context,
) -> Result<SyscallReturn> {
    use aster_linux_ops::writeback::{Removal, removal, trailing_slash};
    let how = removal(flags).ok_or_else(|| errno!(EINVAL, "invalid flags"))?;
    if how == Removal::Directory {
        return super::rmdir::do_rmdirat(dirfd, path_addr, ctx);
    }

    let path_name = ctx.user_space().read_cstring(path_addr, MAX_FILENAME_LEN)?;
    debug!("dirfd = {}, path = {:?}", dirfd, path_name);

    let path_name = path_name.to_string_lossy();
    let (dir_path, name) = {
        let (parent_path_name, target_name) = path_name
            .split_dirname_and_basename()
            .map_err(SplitPathError::reject_root_as_is_dir)?;

        let fs_ref = ctx.thread_local.borrow_fs();
        let path_resolver = fs_ref.resolver().read();

        let parent_fs_path = FsPath::from_fd_at(dirfd, parent_path_name, EmptyPathStr::Reject)?;
        let dir_path = path_resolver.lookup(&parent_fs_path)?;

        // A trailing slash makes the unlink fail in one of two ways:
        // `dir/` with `EISDIR`, `file/` with `ENOTDIR`.
        if path_name.ends_with('/') {
            let target = path_resolver.lookup_at_path(&dir_path, target_name)?;
            return Err(trailing_slash(
                target.type_() == InodeType::Dir,
                errno!(EISDIR, "a directory cannot be unlinked"),
                errno!(ENOTDIR, "the path ends with a slash but is not a directory"),
            ));
        }

        (dir_path, target_name)
    };

    dir_path.unlink(name)?;
    Ok(SyscallReturn::Return(0))
}

pub(super) fn sys_unlink(path_addr: Vaddr, ctx: &Context) -> Result<SyscallReturn> {
    sys_unlinkat(AT_FDCWD, path_addr, 0, ctx)
}
