// SPDX-License-Identifier: MPL-2.0

//! Runs picoserve's HTTP engine on the LibOS TCP and clock services.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

mod transport;

use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use aster_libos::{
    AppExitCode, console,
    net::{Ipv4Address, Ipv4Cidr, tcp::TcpIpv4Listener},
};
use picoserve::{Config, Router, Server, routing::get};

use self::transport::{JiffiesTimer, Socket, now};

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const PREFIX_LEN: u8 = 24;
// Match the guest port in the QEMU forwarding entry in OSDK.toml.
const GUEST_PORT: u16 = 8000;
const LISTEN_BACKLOG: usize = 8;
const ACCEPT_INTERVAL: Duration = Duration::from_secs(3);
const INDEX: &str = "Asterinas LibOS memory response\n";
const ABOUT: &str = "Asterinas LibOS static files\n";

#[ostd::main]
fn main() {
    aster_libos::boot(serve);
}

fn serve() -> AppExitCode {
    let Ok(listener) = TcpIpv4Listener::bind(
        Ipv4Cidr::new(ADDRESS, PREFIX_LEN),
        GATEWAY,
        GUEST_PORT,
        LISTEN_BACKLOG,
    ) else {
        let _ = console::write(b"LibOS picoserve could not bind\r\n");
        return AppExitCode::Failure;
    };
    let app = Router::new()
        .route("/", get(|| async { INDEX }))
        .route("/index.html", get(|| async { INDEX }))
        .route("/assets/about.txt", get(|| async { ABOUT }))
        .route("/empty.txt", get(|| async { "" }));
    let config = Config::const_default().close_connection_after_response();
    let mut request_buffer = [0; 2048];
    if console::write(b"LibOS picoserve ready\r\n").is_err() {
        return AppExitCode::Failure;
    }

    loop {
        let Some(stream) = listener.accept_until(now() + ACCEPT_INTERVAL) else {
            continue;
        };
        let server = Server::custom(&app, JiffiesTimer, &config, &mut request_buffer);
        let _ = drive_picoserve_connection(&listener, server.serve(Socket(stream)));
    }
}

fn drive_picoserve_connection<F: Future>(listener: &TcpIpv4Listener, future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    let mut result = future.as_mut().poll(&mut context);
    loop {
        if let Poll::Ready(output) = result {
            return output;
        }
        // The connection's only asynchronous inputs are socket I/O and guest time.
        listener.poll();
        result = future.as_mut().poll(&mut context);
        if result.is_pending() {
            ostd::task::halt_cpu();
        }
    }
}
