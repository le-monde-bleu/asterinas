// SPDX-License-Identifier: MPL-2.0

//! A LibOS HTTP example serving embedded or archive-backed static files.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

use alloc::{borrow::Cow, format};
use core::{str, time::Duration};

#[cfg(not(any(feature = "scan-files", feature = "tree-files")))]
use aster_libos::files::ReadOnlyFiles;
use aster_libos::{
    AppExitCode, console,
    net::{
        Ipv4Address, Ipv4Cidr,
        tcp::{TcpIpv4Listener, TcpStream},
    },
};
use ostd::timer::Jiffies;

#[cfg(feature = "scan-files")]
type Files = aster_libos::files::BootFiles;
#[cfg(all(feature = "tree-files", not(feature = "scan-files")))]
type Files = aster_libos::files::ArchiveTree;
#[cfg(all(
    feature = "files",
    not(any(feature = "scan-files", feature = "tree-files"))
))]
type Files = aster_libos::files::IndexedBootFiles;
#[cfg(not(feature = "files"))]
type Files = aster_libos::files::StaticFiles<'static>;

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const GUEST_PORT: u16 = 8000;
const LISTEN_BACKLOG: usize = 8;
const MAX_REQUEST_BYTES: usize = 2048;
#[cfg(all(feature = "tree-files", not(feature = "scan-files")))]
const ARCHIVE_NAME_MAX_BYTES: usize = 255;
const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    let setup_started = ostd::arch::read_tsc();
    #[cfg(feature = "scan-files")]
    let files = match Files::open() {
        Ok(files) => files,
        Err(_) => {
            let _ = console::write(b"LibOS HTTP could not open boot files\r\n");
            return AppExitCode::Failure;
        }
    };
    #[cfg(all(feature = "files", not(feature = "scan-files")))]
    let files = {
        use aster_libos::files::BootFiles;

        let Ok(files) = BootFiles::open().and_then(|archive| archive.index()) else {
            let _ = console::write(b"LibOS HTTP could not index boot files\r\n");
            return AppExitCode::Failure;
        };
        #[cfg(feature = "tree-files")]
        let Ok(files) = Files::new(files, ARCHIVE_NAME_MAX_BYTES) else {
            let _ = console::write(b"LibOS HTTP could not build the archive tree\r\n");
            return AppExitCode::Failure;
        };
        files
    };
    #[cfg(not(feature = "files"))]
    let files = aster_libos::files::StaticFiles::new(&[
        ("index.html", b"Asterinas LibOS memory response\n"),
        ("assets/about.txt", b"Asterinas LibOS static files\n"),
        ("empty.txt", b""),
    ]);
    let setup_ticks = ostd::arch::read_tsc().wrapping_sub(setup_started);
    let _ = console::write(format!("LibOS HTTP file setup ticks {setup_ticks}\r\n").as_bytes());

    serve(&files)
}

fn lookup<'a>(files: &'a Files, path: &str) -> Option<Cow<'a, [u8]>> {
    #[cfg(feature = "scan-files")]
    return files.read(path).ok().flatten().map(Cow::Owned);
    #[cfg(all(feature = "tree-files", not(feature = "scan-files")))]
    return files
        .open(path)
        .ok()
        .flatten()
        .map(|file| Cow::Borrowed(file.read_at(0)));
    #[cfg(not(any(feature = "scan-files", feature = "tree-files")))]
    files.lookup(path).ok().flatten().map(Cow::Borrowed)
}

fn serve(files: &Files) -> AppExitCode {
    if lookup(files, "index.html").is_none() {
        let _ = console::write(b"LibOS HTTP could not load index.html\r\n");
        return AppExitCode::Failure;
    }
    let Ok(listener) = TcpIpv4Listener::bind(
        Ipv4Cidr::new(ADDRESS, 24),
        GATEWAY,
        GUEST_PORT,
        LISTEN_BACKLOG,
    ) else {
        let _ = console::write(b"LibOS HTTP could not bind\r\n");
        return AppExitCode::Failure;
    };
    if console::write(b"LibOS HTTP ready\r\n").is_err() {
        return AppExitCode::Failure;
    }

    if cfg!(feature = "persistent") {
        loop {
            if let Some(stream) = listener.accept_until(now() + IDLE_TIMEOUT) {
                let _ = respond(&stream, files, now() + CONNECTION_TIMEOUT);
            }
        }
    }

    let mut deadline = now() + FIRST_REQUEST_TIMEOUT;
    let mut served = false;
    while let Some(stream) = listener.accept_until(deadline) {
        if respond(&stream, files, (now() + CONNECTION_TIMEOUT).min(deadline)).is_some() {
            served = true;
            deadline = now() + IDLE_TIMEOUT;
        }
    }

    if served {
        let _ = console::write(b"LibOS HTTP finished\r\n");
        AppExitCode::Success
    } else {
        let _ = console::write(b"LibOS HTTP timed out\r\n");
        AppExitCode::Failure
    }
}

fn respond(stream: &TcpStream, files: &Files, deadline: Duration) -> Option<()> {
    let mut request = [0; MAX_REQUEST_BYTES];
    let mut received = 0;
    let request_line = loop {
        if received == request.len() {
            return None;
        }
        let count = stream
            .recv_until(&mut request[received..], deadline)
            .ok()??;
        if count == 0 {
            return None;
        }
        received += count;
        if let Some(end) = request[..received]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
        {
            let header = &request[..end];
            let line_end = header.windows(2).position(|w| w == b"\r\n");
            break &header[..line_end.unwrap_or(end)];
        }
    };

    let mut words = request_line.split(|byte| *byte == b' ');
    let (status, body) = match (words.next(), words.next(), words.next(), words.next()) {
        (Some(b"GET"), Some(path), Some(b"HTTP/1.0" | b"HTTP/1.1"), None)
            if path.starts_with(b"/") =>
        {
            let path = if path == b"/" {
                b"index.html"
            } else {
                &path[1..]
            };
            match str::from_utf8(path)
                .ok()
                .and_then(|path| lookup(files, path))
            {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", Cow::Borrowed(&b"Not Found\n"[..])),
            }
        }
        _ => ("400 Bad Request", Cow::Borrowed(&b"Bad Request\n"[..])),
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n",
        body.len()
    );
    for mut bytes in [header.as_bytes(), body.as_ref()] {
        while !bytes.is_empty() {
            let written = stream.send_until(bytes, deadline).ok()??;
            bytes = &bytes[written..];
        }
    }
    Some(())
}

fn now() -> Duration {
    Jiffies::elapsed().as_duration()
}
