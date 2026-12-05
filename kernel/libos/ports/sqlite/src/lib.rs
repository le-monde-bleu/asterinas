// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod host;

use aster_libos::{
    AppExitCode, console,
    files::writable::{Error, FileSystem},
};
use wasmi::{Config, Engine, Linker, Module, Store};

use self::host::{Host, add_imports};

#[cfg(any(
    all(feature = "ramfs", feature = "ext2"),
    not(any(feature = "ramfs", feature = "ext2"))
))]
compile_error!("select one SQLite storage backend");

const ENGINE: &[u8] = include_bytes!(env!("SQLITE_PROBE_WASM"));
const DATABASE: &str = "/probe.db";
const JOURNAL: &str = "/probe.db-journal";

#[ostd::main]
fn main() {
    aster_libos::boot(run);
}

fn run() -> AppExitCode {
    #[cfg(feature = "ramfs")]
    let result = run_probe(&aster_libos::files::ramfs::SharedRamFs::new());
    #[cfg(feature = "ext2")]
    let result = match mount_ext2() {
        Ok(fs) => run_probe(&fs),
        Err(error) => Err(wasmi::Error::new(alloc::format!("mount ext2: {error:?}"))),
    };
    match result {
        Ok(existing) => {
            let marker: &[u8] = if existing {
                b"LibOS SQLite cold reboot readback passed\r\n"
            } else {
                b"LibOS SQLite transaction and reopen passed\r\n"
            };
            if console::write(marker).is_ok() {
                AppExitCode::Success
            } else {
                AppExitCode::Failure
            }
        }
        Err(error) => {
            ostd::early_println!("LibOS SQLite probe failed: {}", error);
            AppExitCode::Failure
        }
    }
}

#[cfg(feature = "ext2")]
fn mount_ext2() -> aster_libos::files::writable::Result<aster_libos::files::writable::Ext2> {
    use aster_libos::{block, ext2, files::writable};
    let disk = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
    let mounted = ext2::Ext2::mount(disk, ext2::Access::ReadWrite)?;
    Ok(writable::Ext2::new(mounted, || 1_700_000_000))
}

fn run_probe<F: FileSystem + 'static>(filesystem: &F) -> Result<bool, wasmi::Error> {
    let existing = match filesystem.open(DATABASE) {
        Ok(_) => true,
        Err(Error::NotFound) => false,
        Err(error) => {
            return Err(wasmi::Error::new(alloc::format!(
                "open database: {error:?}"
            )));
        }
    };
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, ENGINE)?;
    let mut linker = Linker::new(&engine);
    add_imports(&mut linker)?;
    let mut store = Store::new(&engine, Host::new(filesystem));
    store.set_fuel(100_000_000)?;
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_initialize")?
        .call(&mut store, ())?;
    let probe = instance.get_typed_func::<i32, i32>(&store, "probe")?;
    for initialize in [true, false]
        .into_iter()
        .filter(|value| !*value || !existing)
    {
        let rc = probe.call(&mut store, i32::from(initialize))?;
        if rc != 0 {
            return Err(wasmi::Error::new(alloc::format!("sqlite status {rc}")));
        }
        if !store.data().is_closed() {
            return Err(wasmi::Error::new("SQLite left handles open"));
        }
    }
    if !existing && !store.data().journal_written_with_database_open() {
        return Err(wasmi::Error::new(
            "journal write did not overlap database handle",
        ));
    }
    if !matches!(filesystem.open(JOURNAL), Err(Error::NotFound)) {
        return Err(wasmi::Error::new("rollback journal was not removed"));
    }
    Ok(existing)
}
