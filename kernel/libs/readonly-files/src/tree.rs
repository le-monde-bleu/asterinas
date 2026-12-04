// SPDX-License-Identifier: MPL-2.0

//! Read-only directory and file operations for the boot archive.

extern crate alloc;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec,
    vec::Vec,
};

use crate::{EntryKind, FileError, HardLinkId, IndexedBootFiles, ReadOnlyFiles, validate_path};

/// A failure constructing a directory tree from an indexed archive.
#[derive(Debug)]
pub enum TreeError {
    Archive(FileError),
    NameTooLong,
    InvalidAncestor,
    ConflictingPaths,
    MissingPayload,
}

/// An immutable directory tree and its indexed file contents.
///
/// The root has node index zero. Node indices belong to the tree that issued
/// them. Multiple names for the same hard link resolve to one node.
pub struct ArchiveTree {
    archive: IndexedBootFiles,
    nodes: Vec<Node>,
}

impl ArchiveTree {
    /// Builds a tree with the caller's byte limit on each path component.
    pub fn new(archive: IndexedBootFiles, max_name_len: usize) -> Result<Self, TreeError> {
        let nodes = build_tree(&archive, max_name_len)?;
        Ok(Self { archive, nodes })
    }

    /// Returns the nodes in index order, including the root.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Opens a regular file by node index and borrows its contents.
    pub fn open_node(&self, id: usize) -> Result<Option<OpenFile<'_>>, FileError> {
        let Some(node) = self.nodes.get(id) else {
            return Ok(None);
        };
        let NodeData::File { path, .. } = &node.data else {
            return Err(FileError::NotRegularFile);
        };
        Ok(self.archive.lookup(path)?.map(OpenFile))
    }

    /// Resolves a canonical relative path and opens a regular file.
    pub fn open(&self, path: &str) -> Result<Option<OpenFile<'_>>, FileError> {
        validate_path(path)?;
        let mut id = 0;
        for name in path.split('/') {
            let node = &self.nodes[id];
            let Some(child) = node.child(name) else {
                return Ok(None);
            };
            id = child;
        }
        self.open_node(id)
    }
}

/// A regular file borrowed from an archive tree.
pub struct OpenFile<'a>(&'a [u8]);

impl<'a> OpenFile<'a> {
    /// Returns the bytes from the given offset, or an empty slice at and beyond EOF.
    pub fn read_at(&self, offset: usize) -> &'a [u8] {
        self.0.get(offset..).unwrap_or_default()
    }
}

enum NodeData {
    Directory(Vec<(String, usize)>),
    File { path: String, size: usize },
}

/// A directory or regular file in an archive tree.
pub struct Node {
    parent: usize,
    links: usize,
    data: NodeData,
}

impl Node {
    /// Returns the parent of a directory. The root is its own parent.
    ///
    /// Regular files can have links in multiple directories.
    pub fn parent_directory(&self) -> Option<usize> {
        self.children().map(|_| self.parent)
    }

    /// Returns the number of links exposed by the tree.
    pub fn links(&self) -> usize {
        self.links
    }

    /// Returns the byte length for a regular file.
    pub fn file_size(&self) -> Option<usize> {
        match &self.data {
            NodeData::File { size, .. } => Some(*size),
            NodeData::Directory(_) => None,
        }
    }

    /// Returns a directory's children in lexical order.
    pub fn children(&self) -> Option<&[(String, usize)]> {
        match &self.data {
            NodeData::Directory(children) => Some(children),
            NodeData::File { .. } => None,
        }
    }

    /// Finds a named child of this directory.
    pub fn child(&self, name: &str) -> Option<usize> {
        let children = self.children()?;
        let index = children
            .binary_search_by(|(child, _)| child.as_str().cmp(name))
            .ok()?;
        Some(children[index].1)
    }
}

enum BuildData {
    Directory(BTreeMap<String, usize>),
    File { path: String, size: usize },
}

struct BuildNode {
    parent: usize,
    links: usize,
    data: BuildData,
}

impl BuildNode {
    fn directory(parent: usize) -> Self {
        Self {
            parent,
            links: 2,
            data: BuildData::Directory(BTreeMap::new()),
        }
    }

    fn children(&self) -> Option<&BTreeMap<String, usize>> {
        match &self.data {
            BuildData::Directory(children) => Some(children),
            BuildData::File { .. } => None,
        }
    }

    fn finish(self) -> Node {
        Node {
            parent: self.parent,
            links: self.links,
            data: match self.data {
                BuildData::Directory(children) => {
                    NodeData::Directory(children.into_iter().collect())
                }
                BuildData::File { path, size } => NodeData::File { path, size },
            },
        }
    }
}

fn build_tree(archive: &IndexedBootFiles, max_name_len: usize) -> Result<Vec<Node>, TreeError> {
    let mut nodes = vec![BuildNode::directory(0)];
    let mut links = BTreeMap::<HardLinkId, usize>::new();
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
            if name.len() > max_name_len {
                return Err(TreeError::NameTooLong);
            }

            prefix_end += name.len();
            let directory = components.peek().is_some() || matches!(kind, EntryKind::Directory);
            if directory && blocked.contains(&path[..prefix_end]) {
                return Err(TreeError::InvalidAncestor);
            }
            prefix_end += 1;
            let child = if let Some(&id) = nodes[parent]
                .children()
                .ok_or(TreeError::ConflictingPaths)?
                .get(name)
            {
                if !directory || nodes[id].children().is_none() {
                    return Err(TreeError::ConflictingPaths);
                }
                id
            } else {
                let id = if directory {
                    nodes[parent].links += 1;
                    nodes.push(BuildNode::directory(parent));
                    nodes.len() - 1
                } else if let EntryKind::File { hard_link } = kind {
                    if let Some(id) = hard_link.and_then(|key| links.get(&key).copied()) {
                        nodes[id].links += 1;
                        id
                    } else {
                        let size = archive
                            .lookup(path)
                            .map_err(TreeError::Archive)?
                            .ok_or(TreeError::MissingPayload)?
                            .len();
                        nodes.push(BuildNode {
                            parent,
                            links: 1,
                            data: BuildData::File {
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
                let BuildData::Directory(children) = &mut nodes[parent].data else {
                    unreachable!();
                };
                children.insert(String::from(name), id);
                id
            };
            parent = child;
        }
    }
    Ok(nodes.into_iter().map(BuildNode::finish).collect())
}
