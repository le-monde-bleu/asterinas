// SPDX-License-Identifier: MPL-2.0

//! Socket and clock futures driven by the port's connection loop.
//!
//! The driver polls these futures after socket progress or the current timeout.

use core::{
    cell::Cell,
    fmt,
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
    time::Duration,
};

use aster_libos::net::tcp::{TcpError, TcpStream};
use ostd::timer::Jiffies;
use picoserve::{
    Timeouts,
    io::{ErrorKind, ErrorType, Read, Write},
    time,
};

pub(super) struct Socket<'a>(pub &'a TcpStream);

#[derive(Debug)]
pub(super) struct IoError(TcpError);

impl fmt::Display for IoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "LibOS TCP error: {:?}", self.0)
    }
}

impl core::error::Error for IoError {}

impl picoserve::io::Error for IoError {
    fn kind(&self) -> ErrorKind {
        match self.0 {
            TcpError::ConnectionReset => ErrorKind::ConnectionReset,
            _ => ErrorKind::Other,
        }
    }
}

pub(super) struct StreamHalf<'a>(&'a TcpStream);

impl ErrorType for StreamHalf<'_> {
    type Error = IoError;
}

impl Read for StreamHalf<'_> {
    async fn read(&mut self, bytes: &mut [u8]) -> Result<usize, IoError> {
        poll_fn(|_| match self.0.recv(bytes) {
            Ok(Some(count)) => Poll::Ready(Ok(count)),
            Ok(None) => Poll::Pending,
            Err(error) => Poll::Ready(Err(IoError(error))),
        })
        .await
    }
}

impl Write for StreamHalf<'_> {
    async fn write(&mut self, bytes: &[u8]) -> Result<usize, IoError> {
        poll_fn(|_| match self.0.send(bytes) {
            Ok(Some(count)) => Poll::Ready(Ok(count)),
            Ok(None) => Poll::Pending,
            Err(error) => Poll::Ready(Err(IoError(error))),
        })
        .await
    }

    async fn flush(&mut self) -> Result<(), IoError> {
        poll_fn(|_| match self.0.is_send_drained() {
            Ok(true) => Poll::Ready(Ok(())),
            Ok(false) => Poll::Pending,
            Err(error) => Poll::Ready(Err(IoError(error))),
        })
        .await
    }
}

impl picoserve::io::Socket<()> for Socket<'_> {
    type Error = IoError;
    type ReadHalf<'a>
        = StreamHalf<'a>
    where
        Self: 'a;
    type WriteHalf<'a>
        = StreamHalf<'a>
    where
        Self: 'a;

    fn split(&mut self) -> (Self::ReadHalf<'_>, Self::WriteHalf<'_>) {
        (StreamHalf(self.0), StreamHalf(self.0))
    }

    async fn abort<T: time::Timer<()>>(
        self,
        _: &Timeouts,
        _: &mut T,
    ) -> Result<(), picoserve::Error<IoError>> {
        self.0.abort();
        Ok(())
    }

    async fn shutdown<T: time::Timer<()>>(
        self,
        timeouts: &Timeouts,
        timer: &mut T,
    ) -> Result<(), picoserve::Error<IoError>> {
        self.0
            .shutdown_send()
            .map_err(|error| picoserve::Error::Write(IoError(error)))?;

        let mut remaining = [0; 128];
        let mut peer_closed = false;
        let drain = poll_fn(|_| {
            while !peer_closed {
                match self.0.recv(&mut remaining) {
                    Ok(Some(0)) => peer_closed = true,
                    Ok(Some(_)) => continue,
                    Ok(None) => return Poll::Pending,
                    Err(error) => return Poll::Ready(Err(IoError(error))),
                }
            }
            if self.0.is_closed() {
                Poll::Ready(Ok(()))
            } else {
                Poll::Pending
            }
        });
        match timer.run_with_timeout(timeouts.read_request, drain).await {
            Ok(result) => result.map_err(picoserve::Error::Read),
            Err(error) => {
                self.0.abort();
                Err(picoserve::Error::ReadTimeout(error))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct JiffiesTimer<'a>(pub &'a Cell<Option<Duration>>);

impl time::Timer<()> for JiffiesTimer<'_> {
    async fn delay(&self, duration: time::Duration) {
        let _ = self
            .run_with_timeout(duration, core::future::pending::<()>())
            .await;
    }

    async fn run_with_timeout<F: Future>(
        &self,
        duration: time::Duration,
        future: F,
    ) -> Result<F::Output, time::TimeoutError> {
        let deadline = now() + Duration::from_millis(duration.as_millis());
        let mut future = pin!(future);
        poll_fn(|context| {
            if now() >= deadline {
                Poll::Ready(Err(time::TimeoutError))
            } else {
                let result = future.as_mut().poll(context).map(Ok);
                if result.is_pending() {
                    self.0.set(Some(
                        self.0.get().map_or(deadline, |other| other.min(deadline)),
                    ));
                }
                result
            }
        })
        .await
    }
}

pub(super) fn now() -> Duration {
    Jiffies::elapsed().as_duration()
}
