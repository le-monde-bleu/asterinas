// SPDX-License-Identifier: MPL-2.0

//! Runs picoserve's HTTP engine on the LibOS TCP and clock services.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

mod transport;

use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use aster_libos::{
    AppExitCode, console,
    net::{
        Ipv4Address, Ipv4Cidr,
        tcp::{TcpIpv4Listener, TcpStream},
    },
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

    #[cfg(feature = "wait-metrics")]
    let mut metrics = WaitMetrics::default();
    loop {
        let Some(stream) = listener.accept_until(now() + ACCEPT_INTERVAL) else {
            continue;
        };
        let deadline = Cell::new(None);
        let server = Server::custom(&app, JiffiesTimer(&deadline), &config, &mut request_buffer);
        let _ = drive_picoserve_connection(
            &stream,
            &deadline,
            server.serve(Socket(&stream)),
            #[cfg(feature = "wait-metrics")]
            &mut metrics,
        );
        #[cfg(feature = "wait-metrics")]
        metrics.finish_connection();
    }
}

fn drive_picoserve_connection<F: Future>(
    stream: &TcpStream,
    deadline: &Cell<Option<Duration>>,
    future: F,
    #[cfg(feature = "wait-metrics")] metrics: &mut WaitMetrics,
) -> F::Output {
    let mut future = pin!(future);
    // This port's futures are driven by socket events and the deadlines
    // reported by JiffiesTimer. Its handlers do not await other wake sources.
    let mut context = Context::from_waker(Waker::noop());
    let mut poll = || {
        deadline.set(None);
        let result = future.as_mut().poll(&mut context);
        #[cfg(feature = "wait-metrics")]
        {
            metrics.polls += 1;
            metrics.pending += usize::from(result.is_pending());
        }
        result
    };

    #[cfg(all(feature = "background-net", not(feature = "poll-connection")))]
    {
        stream.drive_on_events(|| {
            let result = match poll() {
                Poll::Ready(result) => Some(result),
                Poll::Pending => None,
            };
            (result, deadline.get())
        })
    }

    #[cfg(any(not(feature = "background-net"), feature = "poll-connection"))]
    {
        let mut result = poll();
        loop {
            if let Poll::Ready(output) = result {
                return output;
            }
            stream.poll();
            result = poll();
            if result.is_pending() {
                ostd::task::halt_cpu();
            }
        }
    }
}

#[cfg(feature = "wait-metrics")]
#[derive(Default)]
struct WaitMetrics {
    connections: usize,
    polls: usize,
    pending: usize,
}

#[cfg(feature = "wait-metrics")]
impl WaitMetrics {
    fn finish_connection(&mut self) {
        self.connections += 1;
        if self.connections.is_multiple_of(16) {
            extern crate alloc;

            let line = alloc::format!(
                "LibOS wait metrics {} {} {}\r\n",
                self.connections,
                self.polls,
                self.pending,
            );
            let _ = console::write(line.as_bytes());
        }
    }
}
