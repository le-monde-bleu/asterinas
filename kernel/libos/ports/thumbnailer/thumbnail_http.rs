// SPDX-License-Identifier: MPL-2.0

use alloc::{format, string::String, vec, vec::Vec};
use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use aster_libos::{
    AppExitCode, block, console, ext2,
    files::{
        BootFiles, FileError, IndexedBootFiles, ReadOnlyFiles, virtiofs,
        writable::{self, File, FileSystem},
    },
    net::{
        Ipv4Address, Ipv4Cidr,
        tcp::{TcpIpv4Listener, TcpStream},
    },
};
use picoserve::{
    Config, Router, Server,
    extract::{Json, Query},
    io::Write,
    response::{Content, StatusCode},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use super::{
    transport::{MonotonicTimer, Socket, now},
    worker::{MAX_INPUT, MAX_OUTPUT, REQUEST_HEADER, RESPONSE_HEADER, Worker, field},
};

type HttpError = (StatusCode, &'static str);
const BAD_REQUEST: HttpError = (StatusCode::BAD_REQUEST, "invalid thumbnail event");
const NOT_FOUND: HttpError = (StatusCode::NOT_FOUND, "object not found");
const INVALID_JPEG: HttpError = (StatusCode::BAD_REQUEST, "invalid JPEG");
const STORAGE_ERROR: HttpError = (StatusCode::INTERNAL_SERVER_ERROR, "object storage failed");
const WORKER_ERROR: HttpError = (StatusCode::INTERNAL_SERVER_ERROR, "thumbnail worker failed");
const MAX_DIMENSION: u32 = 4096;
const BUCKET: &str = "thumbnailer";

#[derive(Deserialize)]
struct Event {
    bucket: Bucket,
    object: Object,
}

#[derive(Deserialize)]
struct Bucket {
    bucket: String,
    input: String,
    output: String,
}

#[derive(Deserialize)]
struct Object {
    key: String,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
struct Output {
    result: ResultObject,
    measurement: Measurement,
}

#[derive(Serialize)]
struct ResultObject {
    bucket: &'static str,
    key: String,
}

#[derive(Serialize)]
struct Measurement {
    download_time: u64,
    compute_time: u32,
    encode_time: u32,
    upload_time: u64,
    download_size: usize,
    upload_size: usize,
}

#[derive(Deserialize)]
struct Lookup {
    key: String,
}

struct Storage {
    input: Input,
    output: writable::Ext2,
    next_id: Cell<u64>,
}

enum Input {
    Virtiofs(virtiofs::SharedRoot),
    Archive(IndexedBootFiles),
}

impl Input {
    fn open() -> Result<Self, HttpError> {
        match BootFiles::open() {
            Ok(archive) => archive
                .index()
                .map(Self::Archive)
                .map_err(|_| STORAGE_ERROR),
            Err(FileError::MissingArchive) => virtiofs::SharedRoot::from_tag("aster-virtiofs")
                .map(Self::Virtiofs)
                .map_err(|_| STORAGE_ERROR),
            Err(_) => Err(STORAGE_ERROR),
        }
    }

    fn append_object(&self, path: &str, request: &mut Vec<u8>) -> Result<(), HttpError> {
        match self {
            Self::Virtiofs(root) => {
                let file = root.open(path).map_err(|error| match error {
                    virtiofs::Error::NotFound => NOT_FOUND,
                    _ => STORAGE_ERROR,
                })?;
                let result = read_body(request, MAX_INPUT, |offset, bytes| {
                    file.read_at(offset as u64, bytes)
                        .map_err(|_| STORAGE_ERROR)
                });
                file.close().map_err(|_| STORAGE_ERROR)?;
                result
            }
            Self::Archive(archive) => {
                let contents = archive
                    .lookup(path)
                    .map_err(|_| STORAGE_ERROR)?
                    .ok_or(NOT_FOUND)?;
                if contents.len() > MAX_INPUT {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "object exceeds size limit"));
                }
                request
                    .try_reserve(contents.len())
                    .map_err(|_| STORAGE_ERROR)?;
                request.extend_from_slice(contents);
                Ok(())
            }
        }
    }
}

pub(super) fn serve(worker: &Worker) -> AppExitCode {
    let (Ok(input), Some(disk)) = (Input::open(), block::lookup_by_name("vda")) else {
        ostd::early_println!("thumbnailer cannot open its input or output volume");
        return AppExitCode::Failure;
    };
    let Ok(output) = ext2::Ext2::mount(disk, ext2::Access::ReadWrite) else {
        ostd::early_println!("thumbnailer cannot mount its ext2 output");
        return AppExitCode::Failure;
    };
    let storage = Storage {
        input,
        output: writable::Ext2::new(output, || 1_700_000_000),
        next_id: Cell::new(0),
    };
    let Ok(listener) = TcpIpv4Listener::bind(
        Ipv4Cidr::new(Ipv4Address::new(10, 0, 2, 15), 24),
        Ipv4Address::new(10, 0, 2, 2),
        8000,
        32,
    ) else {
        ostd::early_println!("thumbnailer cannot bind TCP port 8000");
        return AppExitCode::Failure;
    };
    let storage = &storage;
    let app = Router::new()
        .route("/", get(|| async { "SeBS 210.thumbnailer\n" }))
        .route(
            "/invoke",
            post(move |Json(event): Json<Event>| async move {
                invoke(storage, worker, event).map(Json)
            }),
        )
        .route(
            "/result",
            get(move |Query(lookup): Query<Lookup>| async move { retrieve(storage, &lookup.key) }),
        );
    let config = Config::const_default().close_connection_after_response();
    let mut buffer = [0; 4096];
    let _ = console::write(b"LibOS thumbnailer ready\n");
    loop {
        if let Some(stream) = listener.accept_until(now() + Duration::from_secs(3)) {
            let deadline = Cell::new(None);
            let server = Server::custom(&app, MonotonicTimer(&deadline), &config, &mut buffer);
            let _ = drive(&stream, &deadline, server.serve(Socket(&stream)));
        }
    }
}

fn drive<F: Future>(stream: &TcpStream, deadline: &Cell<Option<Duration>>, future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    stream.drive_on_events(|| {
        deadline.set(None);
        let ready = match future.as_mut().poll(&mut context) {
            Poll::Ready(result) => Some(result),
            Poll::Pending => None,
        };
        (ready, deadline.get())
    })
}

fn object_path(path: &str) -> bool {
    path.len() <= 240
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-' | b'.'))
        })
}

fn invoke(storage: &Storage, worker: &Worker, event: Event) -> Result<Output, HttpError> {
    let Event { bucket, object } = event;
    if bucket.bucket != BUCKET
        || !object_path(&bucket.input)
        || !object_path(&bucket.output)
        || !object_path(&object.key)
        || !(1..=MAX_DIMENSION).contains(&object.width)
        || !(1..=MAX_DIMENSION).contains(&object.height)
    {
        return Err(BAD_REQUEST);
    }
    let download_start = now();
    let path = format!("{}/{}", bucket.input, object.key);
    let mut request = vec![0; REQUEST_HEADER];
    storage.input.append_object(&path, &mut request)?;
    let download_size = request.len() - REQUEST_HEADER;
    if download_size == 0 {
        return Err(INVALID_JPEG);
    }
    request[..4].copy_from_slice(&(download_size as u32).to_le_bytes());
    request[4..8].copy_from_slice(&object.width.to_le_bytes());
    request[8..12].copy_from_slice(&object.height.to_le_bytes());
    let download_time = elapsed_us(download_start);

    let response = worker.exchange(request).ok_or(WORKER_ERROR)?;
    match field(&response, 0) {
        0 => {}
        1 => return Err(INVALID_JPEG),
        _ => return Err(WORKER_ERROR),
    }
    let jpeg = &response[RESPONSE_HEADER..];
    if jpeg.is_empty() {
        return Err(WORKER_ERROR);
    }
    let upload_start = now();
    let key = publish(storage, &bucket.output, jpeg)?;
    Ok(Output {
        result: ResultObject {
            bucket: BUCKET,
            key,
        },
        measurement: Measurement {
            download_time,
            compute_time: field(&response, 8),
            encode_time: field(&response, 12),
            upload_time: elapsed_us(upload_start),
            download_size,
            upload_size: jpeg.len(),
        },
    })
}

fn publish(storage: &Storage, prefix: &str, bytes: &[u8]) -> Result<String, HttpError> {
    let (key, final_name) = loop {
        let id = storage.next_id.get();
        storage.next_id.set(id.checked_add(1).ok_or(STORAGE_ERROR)?);
        let key = format!("{prefix}/thumbnail-{id:016x}.jpg");
        let final_name = format!("/{key}");
        match storage.output.open(&final_name) {
            Err(writable::Error::NotFound) => break (key, final_name),
            Ok(_) => continue,
            Err(_) => return Err(STORAGE_ERROR),
        }
    };
    let temp = format!("{final_name}.part");
    let mut file = storage.output.create(&temp).map_err(|_| STORAGE_ERROR)?;
    let stored = file
        .write_at(0, bytes)
        .map_err(|error| {
            ostd::early_println!("thumbnailer output write failed: {:?}", error);
            error
        })
        .and_then(|()| file.sync());
    drop(file);
    if stored.is_err() || storage.output.rename_file(&temp, &final_name).is_err() {
        let _ = storage.output.remove(&temp);
        return Err(STORAGE_ERROR);
    }
    if storage.output.sync().is_err() {
        let _ = storage.output.remove(&final_name);
        return Err(STORAGE_ERROR);
    }
    Ok(key)
}

fn retrieve(storage: &Storage, key: &str) -> Result<Jpeg, HttpError> {
    let valid_name = key
        .rsplit_once('/')
        .and_then(|(_, name)| name.strip_prefix("thumbnail-")?.strip_suffix(".jpg"))
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|ch| ch.is_ascii_hexdigit()));
    if !object_path(key) || !valid_name {
        return Err(NOT_FOUND);
    }
    let mut file = storage
        .output
        .open(&format!("/{key}"))
        .map_err(|error| match error {
            writable::Error::NotFound => NOT_FOUND,
            _ => STORAGE_ERROR,
        })?;
    let mut bytes = Vec::new();
    read_body(&mut bytes, MAX_OUTPUT, |offset, buffer| {
        file.read_at(offset, buffer).map_err(|_| STORAGE_ERROR)
    })?;
    Ok(Jpeg(bytes))
}

fn read_body(
    body: &mut Vec<u8>,
    limit: usize,
    mut read_at: impl FnMut(usize, &mut [u8]) -> Result<usize, HttpError>,
) -> Result<(), HttpError> {
    let mut chunk = vec![0; 64 * 1024];
    let mut offset = 0;
    loop {
        let capacity = chunk.len().min(limit + 1 - offset);
        let size = read_at(offset, &mut chunk[..capacity])?;
        if size == 0 {
            return Ok(());
        }
        if size > limit - offset {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "object exceeds size limit"));
        }
        body.try_reserve(size).map_err(|_| STORAGE_ERROR)?;
        body.extend_from_slice(&chunk[..size]);
        offset += size;
    }
}

fn elapsed_us(start: Duration) -> u64 {
    now().saturating_sub(start).as_micros() as u64
}

struct Jpeg(Vec<u8>);

impl Content for Jpeg {
    fn content_type(&self) -> &'static str {
        "image/jpeg"
    }

    fn content_length(&self) -> usize {
        self.0.len()
    }

    async fn write_content<W: Write>(self, mut writer: W) -> Result<(), W::Error> {
        writer.write_all(&self.0).await
    }
}
