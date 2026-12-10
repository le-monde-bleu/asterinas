// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "speedtest")]
mod benchmark;
mod host;

use aster_libos::{
    AppExitCode, console,
    files::writable::{Error, File, FileSystem},
};
use wasmi::{Config, Engine, Linker, Module, Store};

use self::host::{Host, add_imports};

#[cfg(any(
    all(feature = "ramfs", feature = "ext2"),
    not(any(feature = "ramfs", feature = "ext2"))
))]
compile_error!("select one SQLite storage backend");
#[cfg(all(feature = "speedtest", feature = "recovery-probe"))]
compile_error!("select either speedtest or the rollback recovery probe");

const ENGINE: &[u8] = include_bytes!(env!("SQLITE_PROBE_WASM"));
const DATABASE: &str = "/probe.db";
const JOURNAL: &str = "/probe.db-journal";

enum ProbeOutcome {
    Initialized,
    Reopened,
    Interrupted,
    Recovered,
    #[cfg(feature = "speedtest")]
    Benchmark,
}

#[ostd::main]
fn main() {
    aster_libos::boot(run);
}

fn run() -> AppExitCode {
    #[cfg(feature = "ramfs")]
    let result = run_probe(&aster_libos::files::ramfs::SharedRamFs::new());
    #[cfg(feature = "ext2")]
    let result = run_ext2_probe();
    match result {
        Ok(outcome) => {
            let marker: &[u8] = match outcome {
                ProbeOutcome::Initialized => b"LibOS SQLite transaction and reopen passed\r\n",
                ProbeOutcome::Reopened => b"LibOS SQLite cold reboot readback passed\r\n",
                ProbeOutcome::Interrupted => {
                    b"LibOS SQLite interrupted after durable database write\r\n"
                }
                ProbeOutcome::Recovered => b"LibOS SQLite rollback and integrity check passed\r\n",
                #[cfg(feature = "speedtest")]
                ProbeOutcome::Benchmark => b"LibOS SQLite speedtest passed\r\n",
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
fn run_ext2_probe() -> Result<ProbeOutcome, wasmi::Error> {
    let fs = mount_ext2()?;
    let result = run_probe(&fs);
    // A simulated crash must leave the volume in its pre-unmount state.
    if !matches!(result, Ok(ProbeOutcome::Interrupted)) {
        fs.unmount()
            .map_err(|error| wasmi::Error::new(alloc::format!("unmount ext2: {error:?}")))?;
    }
    result
}

#[cfg(feature = "ext2-io-diagnostics")]
fn diagnostic_switch(name: &str, value: &str) -> Result<bool, wasmi::Error> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(wasmi::Error::new(alloc::format!("{name} must be 0 or 1"))),
    }
}

#[cfg(feature = "ext2")]
fn mount_ext2() -> Result<aster_libos::files::writable::Ext2, wasmi::Error> {
    use aster_libos::{block, ext2, files::writable};

    let mut options = ext2::MountOptions::default();
    for arg in ostd::boot::boot_info()
        .kernel_cmdline
        .split_ascii_whitespace()
        .take_while(|arg| *arg != "--")
    {
        let (name, value) = arg.split_once('=').unwrap_or((arg, ""));
        match name {
            "libos.ext2_clean_policy" => {
                options.clean_policy = match value {
                    "per-commit" => ext2::CleanPolicy::PerCommit,
                    "until-unmount" => ext2::CleanPolicy::UntilUnmount,
                    _ => {
                        return Err(wasmi::Error::new(
                            "libos.ext2_clean_policy must be per-commit or until-unmount",
                        ));
                    }
                };
            }
            #[cfg(feature = "ext2-io-diagnostics")]
            "libos.ext2_directory_cache" => {
                options.set_directory_cache(diagnostic_switch(name, value)?)
            }
            #[cfg(feature = "ext2-io-diagnostics")]
            "libos.ext2_merge_allocation_writes" => {
                options.set_allocation_write_merging(diagnostic_switch(name, value)?)
            }
            #[cfg(not(feature = "ext2-io-diagnostics"))]
            "libos.ext2_directory_cache" | "libos.ext2_merge_allocation_writes" => {
                return Err(wasmi::Error::new(alloc::format!(
                    "{name} requires the ext2-io-diagnostics feature"
                )));
            }
            _ => {}
        }
    }
    let disk = block::lookup_by_name("vda").ok_or_else(|| wasmi::Error::new("vda not found"))?;
    let mounted = ext2::Ext2::mount_with_options(disk, ext2::Access::ReadWrite, options)
        .map_err(|error| wasmi::Error::new(alloc::format!("mount ext2: {error:?}")))?;
    #[cfg(feature = "ext2-io-diagnostics")]
    ostd::early_println!("SQLite ext2 mount: {:?}", options);
    #[cfg(not(feature = "ext2-io-diagnostics"))]
    ostd::early_println!("SQLite ext2 clean policy: {:?}", options.clean_policy);
    Ok(writable::Ext2::new(mounted, || 1_700_000_000))
}

fn run_probe<F: FileSystem + 'static>(filesystem: &F) -> Result<ProbeOutcome, wasmi::Error> {
    let existing = match filesystem.open(DATABASE) {
        Ok(_) => true,
        Err(Error::NotFound) => false,
        Err(error) => {
            return Err(wasmi::Error::new(alloc::format!(
                "open database: {error:?}"
            )));
        }
    };
    let has_journal = match filesystem.open(JOURNAL) {
        Ok(mut journal) => {
            let size = journal
                .size()
                .map_err(|_| wasmi::Error::new("journal size"))?;
            ostd::early_println!(
                "LibOS SQLite journal present before recovery: {} bytes",
                size
            );
            size != 0
        }
        Err(Error::NotFound) => false,
        Err(_) => return Err(wasmi::Error::new("open rollback journal")),
    };
    if cfg!(feature = "speedtest") && (existing || has_journal) {
        return Err(wasmi::Error::new(
            "speedtest requires a fresh database directory",
        ));
    }
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, ENGINE)?;
    let mut linker = Linker::new(&engine);
    add_imports(&mut linker)?;
    #[cfg(feature = "speedtest")]
    benchmark::link(&mut linker)?;
    #[cfg(feature = "speedtest")]
    let (fuel, file_limit) = (benchmark::fuel()?, benchmark::file_limit()?);
    #[cfg(not(feature = "speedtest"))]
    let (fuel, file_limit) = (100_000_000, 16 * 1024 * 1024);
    let mut store = Store::new(&engine, Host::new(filesystem, file_limit));
    store.set_fuel(fuel)?;
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_initialize")?
        .call(&mut store, ())?;
    #[cfg(feature = "speedtest")]
    if cfg!(feature = "speedtest") {
        let scale = benchmark::scale()?;
        ostd::early_println!("LibOS SQLite speedtest size {}", scale);
        ostd::early_println!("LibOS SQLite speedtest per-file limit {} bytes", file_limit);
        let status = match benchmark::cache_pages()? {
            Some(pages) => {
                let speedtest = instance
                    .get_typed_func::<(i32, i32), i32>(&store, "run_speedtest_with_cache")
                    .map_err(|_| {
                        wasmi::Error::new("rebuild the speedtest Wasm to set its cache size")
                    })?;
                ostd::early_println!("LibOS SQLite speedtest cache pages {}", pages);
                speedtest.call(&mut store, (scale, pages))
            }
            None => {
                let speedtest = instance.get_typed_func::<i32, i32>(&store, "run_speedtest")?;
                ostd::early_println!("LibOS SQLite speedtest cache pages module default");
                speedtest.call(&mut store, scale)
            }
        };
        if let Some(memory) = instance.get_memory(&store, "memory") {
            ostd::early_println!(
                "LibOS SQLite speedtest linear memory {} bytes",
                memory.data_size(&store)
            );
        }
        ostd::early_println!(
            "LibOS SQLite speedtest fuel consumed {} of {}",
            fuel - store.get_fuel()?,
            fuel
        );
        let status = status?;
        if status != 0 || !store.data().is_closed() {
            return Err(wasmi::Error::new(alloc::format!(
                "speedtest returned {status} or left a file open"
            )));
        }
        return Ok(ProbeOutcome::Benchmark);
    }
    let probe = instance.get_typed_func::<i32, i32>(&store, "probe")?;
    for initialize in [true, false]
        .into_iter()
        .filter(|value| !*value || !existing)
    {
        store.data_mut().reset_database_write();
        let rc = probe.call(&mut store, i32::from(initialize))?;
        if rc != 0 {
            return Err(wasmi::Error::new(alloc::format!("sqlite status {rc}")));
        }
        if !store.data().is_closed() {
            return Err(wasmi::Error::new("SQLite left handles open"));
        }
    }
    if has_journal && (!existing || !store.data().database_written()) {
        return Err(wasmi::Error::new(
            "the existing journal did not cause a database write during recovery",
        ));
    }
    if !existing && !store.data().journal_written_with_database_open() {
        return Err(wasmi::Error::new(
            "journal write did not overlap database handle",
        ));
    }
    if !matches!(filesystem.open(JOURNAL), Err(Error::NotFound)) {
        return Err(wasmi::Error::new("rollback journal was not removed"));
    }
    if cfg!(feature = "recovery-probe") && !existing {
        store.data_mut().arm_interruption();
        match probe.call(&mut store, 2) {
            Err(_) if store.data().interrupted() => return Ok(ProbeOutcome::Interrupted),
            Err(error) => return Err(error),
            Ok(status) => {
                return Err(wasmi::Error::new(alloc::format!(
                    "SQLite returned {status} before the interruption boundary"
                )));
            }
        }
    }
    Ok(if has_journal {
        ProbeOutcome::Recovered
    } else if existing {
        ProbeOutcome::Reopened
    } else {
        ProbeOutcome::Initialized
    })
}
