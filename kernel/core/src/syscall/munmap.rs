// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{prelude::*, vm::vmar::VMAR_CAP_ADDR};

pub(super) fn sys_munmap(addr: Vaddr, len: usize, ctx: &Context) -> Result<SyscallReturn> {
    debug!("addr = 0x{:x}, len = {}", addr, len);

    let addr_range = aster_vm_abi::interval(addr, len, PAGE_SIZE, VMAR_CAP_ADDR, false)
        .map_err(|_| errno!(EINVAL))?;

    let user_space = ctx.user_space();
    let vmar = user_space.vmar();
    vmar.remove_mapping(addr_range);

    Ok(SyscallReturn::Return(0))
}
