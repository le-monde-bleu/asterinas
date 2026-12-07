// SPDX-License-Identifier: MPL-2.0

//! Runs picoserve's HTTP engine on the LibOS TCP and clock services.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

#[cfg(any(
    all(feature = "concurrent-http", not(feature = "wait-metrics")),
    feature = "file-ramfs",
    feature = "file-ext2",
    feature = "file-virtiofs"
))]
extern crate alloc;

#[cfg(any(
    feature = "file-ramfs",
    feature = "file-ext2",
    feature = "file-virtiofs"
))]
mod files;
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

use self::transport::{MonotonicTimer, Socket, now};

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const PREFIX_LEN: u8 = 24;
// Match the guest port in the QEMU forwarding entry in OSDK.toml.
const GUEST_PORT: u16 = 8000;
// Leave room in the pending connection queue for the 20-client HTTP workload.
const LISTEN_BACKLOG: usize = 32;
#[cfg(all(feature = "concurrent-http", not(feature = "wait-metrics")))]
const HTTP_WORKERS: usize = 20;
#[cfg(all(feature = "concurrent-http", not(feature = "wait-metrics")))]
static FIRST_CONNECTION: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
const ACCEPT_INTERVAL: Duration = Duration::from_secs(3);
const INDEX: &str = "Asterinas LibOS memory response\n";
const ABOUT: &str = "Asterinas LibOS static files\n";

#[ostd::main]
fn main() {
    aster_libos::boot(serve);
}

fn serve() -> AppExitCode {
    #[cfg(any(
        feature = "file-ramfs",
        feature = "file-ext2",
        feature = "file-virtiofs"
    ))]
    let files = match files::prepare() {
        Ok(files) => alloc::sync::Arc::new(files),
        Err(error) => {
            ostd::early_println!("LibOS picoserve could not initialize files: {:?}", error);
            return AppExitCode::Failure;
        }
    };

    let Ok(listener) = TcpIpv4Listener::bind(
        Ipv4Cidr::new(ADDRESS, PREFIX_LEN),
        GATEWAY,
        GUEST_PORT,
        LISTEN_BACKLOG,
    ) else {
        let _ = console::write(b"LibOS picoserve could not bind\r\n");
        return AppExitCode::Failure;
    };

    #[cfg(all(feature = "concurrent-http", not(feature = "wait-metrics")))]
    let listener = {
        let listener = alloc::sync::Arc::new(listener);
        for _ in 1..HTTP_WORKERS {
            let listener = listener.clone();
            #[cfg(any(
                feature = "file-ramfs",
                feature = "file-ext2",
                feature = "file-virtiofs"
            ))]
            let files = files.clone();
            if ostd::task::TaskOptions::new(move || {
                serve_connections(
                    &listener,
                    #[cfg(any(
                        feature = "file-ramfs",
                        feature = "file-ext2",
                        feature = "file-virtiofs"
                    ))]
                    &files,
                )
            })
            .spawn()
            .is_err()
            {
                let _ = console::write(b"LibOS picoserve could not start workers\r\n");
                return AppExitCode::Failure;
            }
        }
        listener
    };
    if console::write(b"LibOS picoserve ready\r\n").is_err() {
        return AppExitCode::Failure;
    }
    serve_connections(
        &listener,
        #[cfg(any(
            feature = "file-ramfs",
            feature = "file-ext2",
            feature = "file-virtiofs"
        ))]
        &files,
    )
}

fn serve_connections(
    listener: &TcpIpv4Listener,
    #[cfg(any(
        feature = "file-ramfs",
        feature = "file-ext2",
        feature = "file-virtiofs"
    ))]
    files: &files::Storage,
) -> ! {
    let app = Router::new()
        .route("/", get(|| async { INDEX }))
        .route("/index.html", get(|| async { INDEX }))
        .route("/assets/about.txt", get(|| async { ABOUT }))
        .route("/empty.txt", get(|| async { "" }));
    #[cfg(any(
        feature = "file-ramfs",
        feature = "file-ext2",
        feature = "file-virtiofs"
    ))]
    let app = app
        .route(
            "/4096bytes.html",
            get(move || async move { files::response(files, "/4096bytes.html", 4096) }),
        )
        .route(
            "/32768bytes.html",
            get(move || async move { files::response(files, "/32768bytes.html", 32768) }),
        )
        .route(
            "/65536bytes.html",
            get(move || async move { files::response(files, "/65536bytes.html", 65536) }),
        )
        .route(
            "/short.html",
            get(move || async move { files::response(files, "/short.html", 4096) }),
        )
        .route(
            "/missing.html",
            get(move || async move { files::response(files, "/missing.html", 4096) }),
        );
    let config = Config::const_default().close_connection_after_response();
    let mut request_buffer = [0; 2048];
    #[cfg(feature = "wait-metrics")]
    let mut metrics = WaitMetrics::default();
    loop {
        let Some(stream) = listener.accept_until(now() + ACCEPT_INTERVAL) else {
            continue;
        };
        #[cfg(all(feature = "concurrent-http", not(feature = "wait-metrics")))]
        if FIRST_CONNECTION.swap(false, core::sync::atomic::Ordering::Relaxed) {
            let _ = console::write(b"LibOS picoserve accepted its first connection\r\n");
        }
        let deadline = Cell::new(None);
        let server = Server::custom(
            &app,
            MonotonicTimer(&deadline),
            &config,
            &mut request_buffer,
        );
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
    // reported by MonotonicTimer. Its handlers do not await other wake sources.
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
