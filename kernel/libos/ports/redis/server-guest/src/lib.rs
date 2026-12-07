#![no_std]
// SPDX-License-Identifier: MPL-2.0
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod network;
mod pipe;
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

struct State {
    temp_ret: i32,
    reserved: bool,
    address: u32,
    port: u16,
    listener: Option<TcpIpv4Listener>,
    listener_flags: [bool; 2],
    clients: Vec<Option<Client>>,
    pipes: Vec<pipe::Pipe>,
}

type Guest<'a> = Caller<'a, State>;

fn memory(caller: &Guest<'_>) -> Result<Memory, Error> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| Error::new("missing guest memory"))
}

fn load<const N: usize>(caller: &Guest<'_>, address: i32) -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    memory(caller)?
        .read(caller, address as u32 as usize, &mut bytes)
        .map_err(|_| Error::new("invalid guest read"))?;
    Ok(bytes)
}

fn save(caller: &mut Guest<'_>, address: i32, bytes: &[u8]) -> Result<(), Error> {
    memory(caller)?
        .write(caller, address as u32 as usize, bytes)
        .map_err(|_| Error::new("invalid guest write"))
}

fn client_index(fd: i32) -> Option<usize> {
    usize::try_from(fd.checked_sub(4)?).ok()
}

impl State {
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
    let engine = Engine::default();
    let module = Module::new(&engine, include_bytes!("../redis-server.wasm").as_slice())?;
    let mut linker = Linker::new(&engine);
    recovery::install(&mut linker)?;
    network::install(&mut linker)?;
    wasi::install(&mut linker)?;
    let state = State {
        temp_ret: 0,
        reserved: false,
        address: 0,
        port: 0,
        listener: None,
        listener_flags: [false; 2],
        clients: (0..128).map(|_| None).collect(),
        pipes: Vec::new(),
    };
    let mut store = Store::new(&engine, state);
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_start")?
        .call(&mut store, ())
}
