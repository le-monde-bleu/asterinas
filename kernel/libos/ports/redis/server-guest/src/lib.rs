#![no_std]
// SPDX-License-Identifier: MPL-2.0
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod network;
mod pipe;
mod rdb;
mod recovery;
mod wasi;

use alloc::vec::Vec;

use aster_libos::{
    AppExitCode,
    net::{
        IpEndpoint,
        tcp::{TcpIpv4Listener, TcpStream},
    },
};
use wasmi::{Caller, Engine, Error, Extern, Linker, Memory, Module, Store};

struct Client {
    stream: TcpStream,
    peer: IpEndpoint,
    flags: [bool; 2],
}

const LISTENER_FD: i32 = 4;
const FIRST_CLIENT_FD: i32 = LISTENER_FD + 1;
const CLIENT_SLOTS: i32 = 128;
const REALTIME_BASE: u64 = 1_796_601_600_000_000_000;

fn realtime(nanoseconds_since_boot: u64) -> u64 {
    REALTIME_BASE + nanoseconds_since_boot
}

fn realtime_seconds() -> u32 {
    (realtime(aster_libos::time::monotonic().as_nanos() as u64) / 1_000_000_000) as u32
}

struct State<'fs> {
    files: rdb::Files<'fs>,
    temp_ret: i32,
    reserved: bool,
    address: u32,
    port: u16,
    listener: Option<TcpIpv4Listener>,
    listener_flags: [bool; 2],
    clients: Vec<Option<Client>>,
    pipes: Vec<pipe::Pipe>,
}

type Guest<'a, 'fs> = Caller<'a, State<'fs>>;

fn memory(caller: &Guest<'_, '_>) -> Result<Memory, Error> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| Error::new("missing guest memory"))
}

fn load<const N: usize>(caller: &Guest<'_, '_>, address: i32) -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    memory(caller)?
        .read(caller, address as u32 as usize, &mut bytes)
        .map_err(|_| Error::new("invalid guest read"))?;
    Ok(bytes)
}

fn save(caller: &mut Guest<'_, '_>, address: i32, bytes: &[u8]) -> Result<(), Error> {
    memory(caller)?
        .write(caller, address as u32 as usize, bytes)
        .map_err(|_| Error::new("invalid guest write"))
}

fn client_index(fd: i32) -> Option<usize> {
    usize::try_from(fd.checked_sub(FIRST_CLIENT_FD)?).ok()
}

impl State<'_> {
    fn client(&self, fd: i32) -> Option<&Client> {
        self.clients.get(client_index(fd)?)?.as_ref()
    }
}

#[ostd::main]
fn main() {
    aster_libos::boot(|| {
        let result = run();
        ostd::early_println!("Redis guest ended: {:?}", result);
        AppExitCode::Failure
    });
}

fn run() -> Result<(), Error> {
    let volume = rdb::mount(realtime_seconds)?;
    let engine = Engine::default();
    let module = Module::new(&engine, include_bytes!("../redis-server.wasm").as_slice())?;
    let mut linker = Linker::new(&engine);
    recovery::install(&mut linker)?;
    network::install(&mut linker)?;
    wasi::install(&mut linker)?;
    let state = State {
        files: rdb::Files::new(&volume),
        temp_ret: 0,
        reserved: false,
        address: 0,
        port: 0,
        listener: None,
        listener_flags: [false; 2],
        clients: (0..CLIENT_SLOTS).map(|_| None).collect(),
        pipes: Vec::new(),
    };
    let mut store = Store::new(&engine, state);
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_start")?
        .call(&mut store, ())
}
