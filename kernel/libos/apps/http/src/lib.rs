// SPDX-License-Identifier: MPL-2.0

//! A LibOS HTTP example with a built-in or archive-backed response body.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

use alloc::{borrow::Cow, format};
use core::time::Duration;

use aster_libos::{
    AppExitCode, console,
    net::{
        Ipv4Address, Ipv4Cidr,
        tcp::{TcpIpv4Listener, TcpStream},
    },
};
use ostd::{task, timer::Jiffies};

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const GUEST_PORT: u16 = 8000;
const LISTEN_BACKLOG: usize = 8;
const MAX_REQUEST_BYTES: usize = 2048;
const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    let Some(index) = index_body() else {
        let _ = console::write(b"LibOS HTTP could not load index.html\r\n");
        return AppExitCode::Failure;
    };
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

    let mut deadline = now() + FIRST_REQUEST_TIMEOUT;
    let mut served = false;
    while now() < deadline {
        listener.poll();
        if let Some(stream) = listener.accept()
            && respond(
                &listener,
                &stream,
                &index,
                (now() + CONNECTION_TIMEOUT).min(deadline),
            )
            .is_some()
        {
            served = true;
            deadline = now() + IDLE_TIMEOUT;
        }
        task::halt_cpu();
    }

    if served {
        let _ = console::write(b"LibOS HTTP finished\r\n");
        AppExitCode::Success
    } else {
        let _ = console::write(b"LibOS HTTP timed out\r\n");
        AppExitCode::Failure
    }
}

fn index_body() -> Option<Cow<'static, [u8]>> {
    #[cfg(feature = "files")]
    {
        use aster_libos::files::BootFiles;

        BootFiles::open()
            .ok()?
            .read("index.html")
            .ok()?
            .map(Cow::Owned)
    }
    #[cfg(not(feature = "files"))]
    Some(Cow::Borrowed(b"Asterinas LibOS memory response\n"))
}

fn respond(
    listener: &TcpIpv4Listener,
    stream: &TcpStream,
    index: &[u8],
    deadline: Duration,
) -> Option<()> {
    let mut request = [0; MAX_REQUEST_BYTES];
    let mut received = 0;
    let request_line = loop {
        if now() >= deadline || received == request.len() {
            return None;
        }
        match stream.recv(&mut request[received..]).ok()? {
            Some(0) => return None,
            Some(count) => {
                received += count;
                if let Some(end) = request[..received]
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                {
                    let header = &request[..end];
                    let line_end = header.windows(2).position(|w| w == b"\r\n");
                    break &header[..line_end.unwrap_or(end)];
                }
            }
            None => {
                listener.poll();
                task::halt_cpu();
            }
        }
    };

    let mut words = request_line.split(|byte| *byte == b' ');
    let (status, body): (_, &[u8]) = match (words.next(), words.next(), words.next(), words.next())
    {
        (Some(b"GET"), Some(b"/" | b"/index.html"), Some(b"HTTP/1.0" | b"HTTP/1.1"), None) => {
            ("200 OK", index)
        }
        (Some(b"GET"), Some(path), Some(b"HTTP/1.0" | b"HTTP/1.1"), None)
            if path.starts_with(b"/") =>
        {
            ("404 Not Found", b"Not Found\n")
        }
        _ => ("400 Bad Request", b"Bad Request\n"),
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n",
        body.len()
    );
    for mut bytes in [header.as_bytes(), body] {
        while !bytes.is_empty() {
            if now() >= deadline {
                return None;
            }
            if let Some(written) = stream.send(bytes).ok()? {
                bytes = &bytes[written..];
            } else {
                listener.poll();
                task::halt_cpu();
            }
        }
    }
    Some(())
}

fn now() -> Duration {
    Jiffies::elapsed().as_duration()
}
