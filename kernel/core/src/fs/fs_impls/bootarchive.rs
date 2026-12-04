// SPDX-License-Identifier: MPL-2.0

//! Root-readable snapshot of the regular files in a raw boot archive.

use core::time::Duration;

use aster_readonly_files::{Archive, EntryKind, FileError, IndexedBootFiles, ReadOnlyFiles};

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
        BootArchiveFs::new(archive).map(|fs| fs as Arc<dyn FileSystem>)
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

struct BootArchiveFs {
    archive: IndexedBootFiles,
    inodes: Vec<Arc<BootInode>>,
    sb: SuperBlock,
    _device_id: AnonDeviceId,
    stats: FsEventSubscriberStats,
}

impl BootArchiveFs {
    fn new(archive: IndexedBootFiles) -> Result<Arc<Self>> {
        let nodes = build_tree(&archive)?;
        let device_id = AnonDeviceId::acquire().ok_or_else(|| errno!(ENOSPC))?;
        let mut sb = SuperBlock::new(MAGIC, BLOCK_SIZE, NAME_MAX, device_id.id());
        sb.files = nodes.len();

        Ok(Arc::new_cyclic(move |fs| {
            let inodes = nodes
                .into_iter()
                .enumerate()
                .map(|(index, node)| {
                    let ino = index as u64 + 1;
                    // A privileged mount of a boot archive exposes a root-readable view
                    // with no execute bits on regular files.
                    let mut metadata = match &node.data {
                        NodeData::Directory(_) => {
                            Metadata::new_dir(ino, mkmod!(u+rx), BLOCK_SIZE, sb.container_dev_id)
                        }
                        NodeData::File { size, .. } => {
                            let mut metadata = Metadata::new_file(
                                ino,
                                mkmod!(u+r),
                                BLOCK_SIZE,
                                sb.container_dev_id,
                            );
                            metadata.size = *size;
                            metadata
                        }
                    };
                    metadata.nr_hard_links = node.links;
                    let data = match node.data {
                        NodeData::Directory(children) => {
                            InodeData::Directory(children.into_iter().collect())
                        }
                        NodeData::File { path, .. } => InodeData::File(path),
                    };
                    Arc::new(BootInode {
                        fs: fs.clone(),
                        parent: node.parent,
                        data,
                        metadata,
                        extension: Extension::new(),
                    })
                })
                .collect();
            Self {
                archive,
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

enum NodeData {
    Directory(BTreeMap<String, usize>),
    File { path: String, size: usize },
}

struct Node {
    parent: usize,
    links: usize,
    data: NodeData,
}

impl Node {
    fn directory(parent: usize) -> Self {
        Self {
            parent,
            links: 2,
            data: NodeData::Directory(BTreeMap::new()),
        }
    }

    fn children(&self) -> Result<&BTreeMap<String, usize>> {
        match &self.data {
            NodeData::Directory(children) => Ok(children),
            NodeData::File { .. } => Err(errno!(ENOTDIR)),
        }
    }

    fn children_mut(&mut self) -> Result<&mut BTreeMap<String, usize>> {
        match &mut self.data {
            NodeData::Directory(children) => Ok(children),
            NodeData::File { .. } => Err(errno!(ENOTDIR)),
        }
    }
}

fn build_tree(archive: &IndexedBootFiles) -> Result<Vec<Node>> {
    let mut nodes = vec![Node::directory(0)];
    let mut links = BTreeMap::new();
    let blocked: BTreeSet<_> = archive
        .entries()
        .filter_map(|(path, kind)| matches!(kind, EntryKind::Other).then_some(path))
        .collect();
    for (path, kind) in archive.entries() {
        if matches!(kind, EntryKind::Other) {
            continue;
        }

        let mut prefix_end = 0;
        let mut components = path.split('/').peekable();
        let mut parent = 0;
        while let Some(name) = components.next() {
            if name.len() > NAME_MAX {
                return Err(errno!(ENAMETOOLONG));
            }

            prefix_end += name.len();
            let directory = components.peek().is_some() || matches!(kind, EntryKind::Directory);
            if directory && blocked.contains(&path[..prefix_end]) {
                return Err(errno!(EINVAL, "non-directory bootarchive ancestor"));
            }
            prefix_end += 1;
            let child = if let Some(&id) = nodes[parent].children()?.get(name) {
                if !directory || nodes[id].children().is_err() {
                    return Err(errno!(EINVAL, "conflicting bootarchive paths"));
                }
                id
            } else {
                let id = if directory {
                    nodes[parent].links += 1;
                    nodes.push(Node::directory(parent));
                    nodes.len() - 1
                } else if let EntryKind::File { hard_link } = kind {
                    if let Some(id) = hard_link.and_then(|key| links.get(&key).copied()) {
                        let inode: &mut Node = &mut nodes[id];
                        inode.links += 1;
                        id
                    } else {
                        let size = archive
                            .lookup(path)
                            .map_err(file_error)?
                            .ok_or_else(|| errno!(EIO))?
                            .len();
                        nodes.push(Node {
                            parent,
                            links: 1,
                            data: NodeData::File {
                                path: String::from(path),
                                size,
                            },
                        });
                        let id = nodes.len() - 1;
                        if let Some(key) = hard_link {
                            links.insert(key, id);
                        }
                        id
                    }
                } else {
                    unreachable!()
                };
                nodes[parent].children_mut()?.insert(String::from(name), id);
                id
            };
            parent = child;
        }
    }
    Ok(nodes)
}

enum InodeData {
    Directory(Vec<(String, usize)>),
    File(String),
}

struct BootInode {
    fs: Weak<BootArchiveFs>,
    parent: usize,
    data: InodeData,
    metadata: Metadata,
    extension: Extension,
}

impl BootInode {
    fn children(&self) -> Result<&[(String, usize)]> {
        match &self.data {
            InodeData::Directory(children) => Ok(children),
            InodeData::File(_) => Err(errno!(ENOTDIR)),
        }
    }
}

impl FileOps for BootInode {
    fn read_at(&self, offset: usize, writer: &mut VmWriter, _flags: StatusFlags) -> Result<usize> {
        let InodeData::File(path) = &self.data else {
            return Err(errno!(EISDIR));
        };
        let fs = self.fs.upgrade().unwrap();
        let bytes = fs
            .archive
            .lookup(path)
            .map_err(file_error)?
            .ok_or_else(|| errno!(EIO))?;
        let Some(bytes) = bytes.get(offset..) else {
            return Ok(0);
        };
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
        let children = self.children()?;
        let fs = self.fs.upgrade().unwrap();
        let parent = &fs.inodes[self.parent];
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
        let children = self.children()?;
        let id = match name {
            "." => self.ino() as usize - 1,
            ".." => self.parent,
            name => {
                let index = children
                    .binary_search_by(|(child, _)| child.as_str().cmp(name))
                    .map_err(|_| errno!(ENOENT))?;
                children[index].1
            }
        };
        Ok(self.fs.upgrade().unwrap().inodes[id].clone())
    }
}
