// SPDX-License-Identifier: MPL-2.0

//! Root-readable snapshot of the regular files in a raw boot archive.

use core::time::Duration;

use aster_readonly_files::{Archive, ArchiveTree, FileError, TreeError};

use super::pseudofs::AnonDeviceId;
use crate::{
    fs::{
        file::{InodeMode, InodeType, StatusFlags, mkmod},
        utils::{DirentVisitor, NAME_MAX},
        vfs::{
            file_system::{FileSystem, FsEventSubscriberStats, FsFlags, SuperBlock},
            inode::{Extension, FileOps, Inode, Metadata},
            path::Dentry,
            registry::{self, FsCreationCtx, FsProperties, FsType},
        },
    },
    prelude::*,
    process::{Gid, Uid, UserNamespace, credentials::capabilities::CapSet},
    security::lsm::hooks as lsm_hooks,
};

const NAME: &str = "bootarchive";
const BLOCK_SIZE: usize = 4096;
const MAGIC: u64 = 0x070701;

pub(super) fn init() {
    registry::register(&BootArchiveType).unwrap();
}

struct BootArchiveType;

impl FsType for BootArchiveType {
    type Key = ();

    fn name(&self) -> &'static str {
        NAME
    }

    fn properties(&self) -> FsProperties {
        FsProperties::empty()
    }

    fn create(&self, ctx: &mut FsCreationCtx) -> Result<Arc<dyn FileSystem>> {
        if !ctx.flags().contains(FsFlags::RDONLY) {
            return Err(errno!(EROFS, "bootarchive requires a read-only mount"));
        }
        if !matches!(ctx.source(), None | Some("none"))
            || ctx.args().is_some_and(|args| !args.is_empty())
        {
            return Err(errno!(EINVAL, "bootarchive uses the raw boot archive"));
        }
        let task = ctx.ctx().ok_or_else(|| errno!(EPERM))?;
        lsm_hooks::on_capable(lsm_hooks::CapableContext::new(
            UserNamespace::get_init_singleton().as_ref(),
            task.posix_thread,
            CapSet::SYS_ADMIN,
        ))?;
        let bytes = ostd::boot::boot_info()
            .initramfs
            .ok_or_else(|| errno!(ENODEV, "boot archive unavailable"))?;
        let archive = Archive::new(bytes)
            .and_then(|archive| archive.index())
            .map_err(file_error)?;
        let tree = ArchiveTree::new(archive, NAME_MAX).map_err(tree_error)?;
        BootArchiveFs::new(tree).map(|fs| fs as Arc<dyn FileSystem>)
    }

    fn sysnode(&self) -> Option<Arc<dyn aster_systree::SysNode>> {
        None
    }
}

fn file_error(error: FileError) -> Error {
    match error {
        FileError::InvalidArchive => errno!(EINVAL, "invalid raw newc archive"),
        FileError::MissingArchive => errno!(ENODEV),
        FileError::InvalidPath => errno!(EINVAL, "invalid archive path"),
        FileError::NotRegularFile => errno!(EINVAL, "not a regular archive entry"),
    }
}

fn tree_error(error: TreeError) -> Error {
    match error {
        TreeError::Archive(error) => file_error(error),
        TreeError::NameTooLong => errno!(ENAMETOOLONG),
        TreeError::InvalidAncestor => errno!(EINVAL, "non-directory bootarchive ancestor"),
        TreeError::ConflictingPaths => errno!(EINVAL, "conflicting bootarchive paths"),
        TreeError::MissingPayload => errno!(EIO),
    }
}

struct BootArchiveFs {
    tree: ArchiveTree,
    inodes: Vec<Arc<BootInode>>,
    sb: SuperBlock,
    _device_id: AnonDeviceId,
    stats: FsEventSubscriberStats,
}

impl BootArchiveFs {
    fn new(tree: ArchiveTree) -> Result<Arc<Self>> {
        let device_id = AnonDeviceId::acquire().ok_or_else(|| errno!(ENOSPC))?;
        let mut sb = SuperBlock::new(MAGIC, BLOCK_SIZE, NAME_MAX, device_id.id());
        sb.files = tree.nodes().len();

        Ok(Arc::new_cyclic(move |fs| {
            let inodes = tree
                .nodes()
                .iter()
                .enumerate()
                .map(|(index, node)| {
                    let ino = index as u64 + 1;
                    // A privileged mount exposes a root-readable view without executable files.
                    let mut metadata = if let Some(size) = node.file_size() {
                        let mut metadata =
                            Metadata::new_file(ino, mkmod!(u+r), BLOCK_SIZE, sb.container_dev_id);
                        metadata.size = size;
                        metadata
                    } else {
                        Metadata::new_dir(ino, mkmod!(u+rx), BLOCK_SIZE, sb.container_dev_id)
                    };
                    metadata.nr_hard_links = node.links();
                    Arc::new(BootInode {
                        fs: fs.clone(),
                        index,
                        metadata,
                        extension: Extension::new(),
                    })
                })
                .collect();
            Self {
                tree,
                inodes,
                sb,
                _device_id: device_id,
                stats: FsEventSubscriberStats::new(),
            }
        }))
    }
}

impl FileSystem for BootArchiveFs {
    fn name(&self) -> &'static str {
        NAME
    }
    fn sync(&self) -> Result<()> {
        Ok(())
    }
    fn root_inode(&self) -> Arc<dyn Inode> {
        self.inodes[0].clone()
    }
    fn sb(&self) -> SuperBlock {
        self.sb.clone()
    }
    fn max_name_len(&self) -> usize {
        NAME_MAX
    }
    fn flags(&self) -> FsFlags {
        FsFlags::RDONLY
    }

    fn set_fs_flags(&self, flags: FsFlags, _data: Option<&str>, _ctx: &Context) -> Result<()> {
        if !flags.contains(FsFlags::RDONLY) {
            return Err(errno!(EROFS));
        }
        Ok(())
    }

    fn fs_event_subscriber_stats(&self) -> &FsEventSubscriberStats {
        &self.stats
    }
}

struct BootInode {
    fs: Weak<BootArchiveFs>,
    index: usize,
    metadata: Metadata,
    extension: Extension,
}

impl FileOps for BootInode {
    fn read_at(&self, offset: usize, writer: &mut VmWriter, _flags: StatusFlags) -> Result<usize> {
        let fs = self.fs.upgrade().unwrap();
        let file = fs
            .tree
            .open_node(self.index)
            .map_err(|error| match error {
                FileError::NotRegularFile => errno!(EISDIR),
                error => file_error(error),
            })?
            .ok_or_else(|| errno!(EIO))?;
        let bytes = file.read_at(offset);
        if bytes.is_empty() {
            return Ok(0);
        }
        Ok(writer.write_fallible(&mut VmReader::from(bytes))?)
    }

    fn write_at(
        &self,
        _offset: usize,
        _reader: &mut VmReader,
        _flags: StatusFlags,
    ) -> Result<usize> {
        Err(errno!(EROFS))
    }

    fn readdir_at(&self, offset: usize, visitor: &mut dyn DirentVisitor) -> Result<usize> {
        let fs = self.fs.upgrade().unwrap();
        let node = &fs.tree.nodes()[self.index];
        let parent = node.parent_directory().ok_or_else(|| errno!(ENOTDIR))?;
        let children = node.children().ok_or_else(|| errno!(ENOTDIR))?;
        let parent = &fs.inodes[parent];
        let start = offset.saturating_sub(2);
        let special = [(".", self), ("..", parent.as_ref())]
            .into_iter()
            .enumerate()
            .skip(offset);
        let children = children
            .get(start..)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(index, (name, id))| {
                (2 + start + index, (name.as_str(), fs.inodes[*id].as_ref()))
            });
        let mut next_offset = offset;
        for (index, (name, inode)) in special.chain(children) {
            match visitor.visit(name, inode.ino(), inode.type_(), index + 1) {
                Err(error) if next_offset == offset => return Err(error),
                Err(_) => break,
                Ok(()) => next_offset = index + 1,
            }
        }
        Ok(next_offset - offset)
    }
}

impl Inode for BootInode {
    fn size(&self) -> usize {
        self.metadata.size
    }
    fn resize(&self, _dentry: &Dentry, _size: usize) -> Result<()> {
        Err(errno!(EROFS))
    }
    fn metadata(&self) -> Result<Metadata> {
        Ok(self.metadata)
    }
    fn ino(&self) -> u64 {
        self.metadata.ino
    }
    fn type_(&self) -> InodeType {
        self.metadata.type_
    }
    fn mode(&self) -> Result<InodeMode> {
        Ok(self.metadata.mode)
    }
    fn set_mode(&self, _dentry: &Dentry, _mode: InodeMode) -> Result<()> {
        Err(errno!(EROFS))
    }
    fn owner(&self) -> Result<Uid> {
        Ok(self.metadata.uid)
    }
    fn set_owner(&self, _dentry: &Dentry, _uid: Uid) -> Result<()> {
        Err(errno!(EROFS))
    }
    fn group(&self) -> Result<Gid> {
        Ok(self.metadata.gid)
    }
    fn set_group(&self, _dentry: &Dentry, _gid: Gid) -> Result<()> {
        Err(errno!(EROFS))
    }
    fn atime(&self) -> Duration {
        self.metadata.last_access_at
    }
    fn set_atime(&self, _dentry: &Dentry, _time: Duration) {}
    fn mtime(&self) -> Duration {
        self.metadata.last_modify_at
    }
    fn set_mtime(&self, _dentry: &Dentry, _time: Duration) {}
    fn ctime(&self) -> Duration {
        self.metadata.last_meta_change_at
    }
    fn set_ctime(&self, _dentry: &Dentry, _time: Duration) {}
    fn fs(&self) -> Arc<dyn FileSystem> {
        self.fs.upgrade().unwrap()
    }
    fn extension(&self) -> &Extension {
        &self.extension
    }

    fn lookup(&self, name: &str) -> Result<Arc<dyn Inode>> {
        let fs = self.fs.upgrade().unwrap();
        let node = &fs.tree.nodes()[self.index];
        let parent = node.parent_directory().ok_or_else(|| errno!(ENOTDIR))?;
        let id = match name {
            "." => self.index,
            ".." => parent,
            name => node.child(name).ok_or_else(|| errno!(ENOENT))?,
        };
        Ok(fs.inodes[id].clone())
    }
}
