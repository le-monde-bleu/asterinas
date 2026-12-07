// SPDX-License-Identifier: MPL-2.0

use alloc::vec::Vec;
use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use aster_libos::{
    AppExitCode, console,
    net::{Ipv4Address, Ipv4Cidr, tcp::TcpIpv4Listener},
};
use picoserve::{
    Config, Router, Server,
    extract::Json,
    io::Write,
    response::{Content, IntoResponse, Response, StatusCode},
    routing::post,
};
use serde::Deserialize;

use super::{
    transport::{MonotonicTimer, Socket, now},
    worker::{REQUEST_HEADER, RESPONSE_HEADER, Worker, field},
};

#[derive(Deserialize)]
struct Event {
    size: u32,
    seed: u64,
}

type HttpError = (StatusCode, &'static str);
const WORKER_ERROR: HttpError = (StatusCode::INTERNAL_SERVER_ERROR, "BFS worker failed");

pub(super) fn serve(worker: &Worker) -> AppExitCode {
    let Ok(listener) = TcpIpv4Listener::bind(
        Ipv4Cidr::new(Ipv4Address::new(10, 0, 2, 15), 24),
        Ipv4Address::new(10, 0, 2, 2),
        8000,
        32,
    ) else {
        ostd::early_println!("graph BFS cannot bind TCP port 8000");
        return AppExitCode::Failure;
    };
    let app = Router::new().route(
        "/invoke",
        post(move |Json(event): Json<Event>| async move { invoke(worker, event) }),
    );
    let config = Config::const_default().close_connection_after_response();
    let mut buffer = [0; 2048];
    let _ = console::write(b"LibOS graph BFS ready\n");
    loop {
        let Some(stream) = listener.accept_until(now() + Duration::from_secs(3)) else {
            continue;
        };
        let deadline = Cell::new(None);
        let server = Server::custom(&app, MonotonicTimer(&deadline), &config, &mut buffer);
        let mut task = pin!(server.serve(Socket(&stream)));
        let mut context = Context::from_waker(Waker::noop());
        let _ = stream.drive_on_events(|| {
            deadline.set(None);
            let ready = match task.as_mut().poll(&mut context) {
                Poll::Ready(value) => Some(value),
                Poll::Pending => None,
            };
            (ready, deadline.get())
        });
    }
}

fn invoke(worker: &Worker, event: Event) -> Result<impl IntoResponse, HttpError> {
    if !(1..=100_000).contains(&event.size) {
        return Err((StatusCode::BAD_REQUEST, "size must be 1 through 100000"));
    }
    let mut request = Vec::with_capacity(REQUEST_HEADER);
    request.extend_from_slice(&event.size.to_le_bytes());
    request.extend_from_slice(&event.seed.to_le_bytes());
    let response = worker.exchange(request).ok_or(WORKER_ERROR)?;
    if field(&response, 0) != 0 || response.len() <= RESPONSE_HEADER {
        return Err(WORKER_ERROR);
    }
    let serialization = field(&response, 8);
    Ok(Response::ok(GraphJson(response)).with_header("X-SeBS-Serialization-Us", serialization))
}

struct GraphJson(Vec<u8>);

impl Content for GraphJson {
    fn content_type(&self) -> &'static str {
        "application/json"
    }

    fn content_length(&self) -> usize {
        self.0.len() - RESPONSE_HEADER
    }

    async fn write_content<W: Write>(self, mut writer: W) -> Result<(), W::Error> {
        writer.write_all(&self.0[RESPONSE_HEADER..]).await
    }
}
