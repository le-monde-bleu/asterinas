// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod network;
mod wasi;

use alloc::{string::String, vec::Vec};

use aster_libos::{
    AppExitCode,
    files::ramfs::{File, SharedRamFs},
};
use wasmi::{Caller, Engine, Error, Extern, Linker, Memory, Module, Store};

struct Handle<'fs> {
    file: File<'fs>,
    cursor: usize,
    rights: u64,
    flags: u16,
}

struct State<'fs> {
    ramfs: &'fs SharedRamFs,
    directories: Vec<String>,
    files: Vec<Option<Handle<'fs>>>,
    network: network::Network,
}

type Guest<'a, 'fs> = Caller<'a, State<'fs>>;

fn memory(caller: &Guest<'_, '_>) -> Result<Memory, Error> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| Error::new("NGINX guest has no memory export"))
}

#[ostd::main]
fn main() {
    aster_libos::boot(|| {
        let result = run();
        ostd::early_println!("NGINX guest ended: {:?}", result);
        AppExitCode::Failure
    });
}

fn run() -> Result<(), Error> {
    let ramfs = SharedRamFs::default();
    let directories = ["/html", "/run"];
    for directory in directories {
        ramfs
            .create_dir(directory)
            .map_err(|_| Error::new("cannot create NGINX root directories"))?;
    }
    for (path, contents) in [
        ("/nginx.conf", include_bytes!("nginx.conf").as_slice()),
        (
            "/html/index.html",
            include_bytes!("../index.html").as_slice(),
        ),
    ] {
        ramfs
            .create(path)
            .and_then(|mut file| file.write_at(0, contents))
            .map_err(|_| Error::new("cannot populate NGINX files in RAMFS"))?;
    }
    let engine = Engine::default();
    let mut linker = Linker::new(&engine);
    network::install(&mut linker)?;
    wasi::install(&mut linker)?;
    let module = Module::new(&engine, include_bytes!("../nginx.wasm").as_slice())?;
    let mut store = Store::new(
        &engine,
        State {
            ramfs: &ramfs,
            directories: directories.iter().map(|path| String::from(*path)).collect(),
            files: Vec::new(),
            network: network::Network::new(),
        },
    );
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_start")?
        .call(&mut store, ())
}
