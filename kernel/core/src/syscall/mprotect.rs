// SPDX-License-Identifier: MPL-2.0

use super::SyscallReturn;
use crate::{
    prelude::*,
    vm::{perms::VmPerms, vmar::VMAR_CAP_ADDR},
};

pub(super) fn sys_mprotect(
    addr: Vaddr,
    len: usize,
    perms: u64,
    ctx: &Context,
) -> Result<SyscallReturn> {
    let vm_perms = VmPerms::from_user_bits(perms as u32)?;
    debug!(
        "addr = 0x{:x}, len = 0x{:x}, perms = {:?}",
        addr, len, vm_perms
    );

    // According to Linux behavior,
    // <https://elixir.bootlin.com/linux/v6.0.9/source/mm/mprotect.c#L681>,
    // `addr` is checked even if `len` is 0.
    let addr_range = aster_vm_abi::interval(addr, len, PAGE_SIZE, VMAR_CAP_ADDR, true)
        .map_err(|e| match e {
            aster_vm_abi::Error::Invalid => errno!(EINVAL),
            _ => errno!(ENOMEM),
        })?;
    if addr_range.is_empty() {
        return Ok(SyscallReturn::Return(0));
    }

    // On x86_64 and riscv64, `PROT_WRITE` implies `PROT_READ`.
    // Reference:
    // <https://man7.org/linux/man-pages/man2/mprotect.2.html>,
    // Section 5.11.3 from <https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-software-developer-vol-3a-part-1-manual.pdf>,
    // <https://riscv.github.io/riscv-isa-manual/snapshot/privileged/#translation>.
    #[cfg(any(target_arch = "x86_64", target_arch = "riscv64"))]
    let vm_perms = if !vm_perms.contains(VmPerms::READ) && vm_perms.contains(VmPerms::WRITE) {
        vm_perms | VmPerms::READ
    } else {
        vm_perms
    };

    let user_space = ctx.user_space();
    let vmar = user_space.vmar();
    vmar.protect(vm_perms, addr_range)?;

    Ok(SyscallReturn::Return(0))
}
