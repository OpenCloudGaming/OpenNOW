//! Lets a queued command end the bundle worker's wait for a datagram.
//!
//! Windows rounds a 1 ms socket receive timeout up to 12 ms or more, so input
//! queued during a quiet receive reached the network late and in bursts. There
//! the worker waits for either a datagram or a command. The socket itself stays
//! blocking, because its sends rely on that. Other systems keep a short receive
//! timeout, which they honour.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

#[cfg(windows)]
pub(super) use windows_wait::{CommandSignal, ReceiveWait};

#[cfg(not(windows))]
pub(super) struct CommandSignal;

#[cfg(not(windows))]
impl CommandSignal {
    pub(super) fn new() -> Self {
        Self
    }

    pub(super) fn notify(&self) {}
}

#[cfg(not(windows))]
pub(super) struct ReceiveWait;

#[cfg(not(windows))]
impl ReceiveWait {
    pub(super) fn new(_: &UdpSocket) -> Self {
        Self
    }

    /// Relies on the read timeout already set on the socket.
    pub(super) fn receive(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut [u8],
        _: Duration,
        _: &CommandSignal,
    ) -> io::Result<(usize, SocketAddr)> {
        socket.recv_from(buffer)
    }
}

#[cfg(windows)]
mod windows_wait {
    use super::*;
    use std::os::windows::io::{AsRawSocket, RawSocket};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::Networking::WinSock::{
        MSG_PEEK, SOCKET, WSA_IO_PENDING, WSABUF, WSAEMSGSIZE, WSAGetLastError,
        WSAGetOverlappedResult, WSARecv,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

    struct Event(HANDLE);

    // SAFETY: an event handle may be used from any thread.
    unsafe impl Send for Event {}
    unsafe impl Sync for Event {}

    impl Event {
        /// A failed creation leaves a null handle, which makes the wait fail
        /// and the receive fall back to the socket's own timeout.
        fn new(manual_reset: bool) -> Self {
            Self(unsafe { CreateEventW(null(), i32::from(manual_reset), 0, null()) })
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    pub(in super::super) struct CommandSignal(Event);

    impl CommandSignal {
        pub(in super::super) fn new() -> Self {
            Self(Event::new(false))
        }

        pub(in super::super) fn notify(&self) {
            unsafe { SetEvent(self.0.0) };
        }
    }

    /// Keeps one zero-byte peek outstanding. It completes when a datagram is
    /// ready and leaves that datagram for the normal receive.
    pub(in super::super) struct ReceiveWait {
        socket: RawSocket,
        // Boxed because Windows holds its address while the peek is pending.
        overlapped: Box<OVERLAPPED>,
        ready: Event,
        pending: bool,
    }

    impl ReceiveWait {
        /// Must be dropped before `socket` is closed.
        pub(in super::super) fn new(socket: &UdpSocket) -> Self {
            Self {
                socket: socket.as_raw_socket(),
                overlapped: Box::default(),
                ready: Event::new(true),
                pending: false,
            }
        }

        fn start_peek(&mut self) {
            *self.overlapped = OVERLAPPED::default();
            self.overlapped.hEvent = self.ready.0;
            let buffer = WSABUF {
                len: 0,
                buf: null_mut(),
            };
            let mut flags = MSG_PEEK as u32;
            let result = unsafe {
                WSARecv(
                    self.socket as SOCKET,
                    &buffer,
                    1,
                    null_mut(),
                    &mut flags,
                    &mut *self.overlapped,
                    None,
                )
            };
            self.pending = result == 0 || unsafe { WSAGetLastError() } == WSA_IO_PENDING;
        }

        fn finish_peek(&mut self, wait: bool) -> Option<i32> {
            self.pending = false;
            let (mut length, mut flags) = (0, 0);
            let completed = unsafe {
                WSAGetOverlappedResult(
                    self.socket as SOCKET,
                    &*self.overlapped,
                    &mut length,
                    i32::from(wait),
                    &mut flags,
                )
            };
            (completed == 0).then(|| unsafe { WSAGetLastError() })
        }

        /// Returns `TimedOut` when a command arrives or `wait` ends first.
        pub(in super::super) fn receive(
            &mut self,
            socket: &UdpSocket,
            buffer: &mut [u8],
            wait: Duration,
            commands: &CommandSignal,
        ) -> io::Result<(usize, SocketAddr)> {
            if !self.pending {
                self.start_peek();
            }
            if self.pending {
                let events = [self.ready.0, commands.0.0];
                let milliseconds =
                    u32::try_from(wait.as_micros().div_ceil(1_000)).unwrap_or(u32::MAX - 1);
                const COMMAND: u32 = WAIT_OBJECT_0 + 1;
                match unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, milliseconds) } {
                    WAIT_OBJECT_0 => match self.finish_peek(false) {
                        // A zero-byte peek always reports a waiting datagram as too long.
                        None | Some(WSAEMSGSIZE) => {}
                        Some(error) => return Err(io::Error::from_raw_os_error(error)),
                    },
                    COMMAND | WAIT_TIMEOUT => return Err(io::ErrorKind::TimedOut.into()),
                    _ => {}
                }
            }
            // The peek failed to start, the wait failed, or a datagram is ready.
            socket.recv_from(buffer)
        }
    }

    impl Drop for ReceiveWait {
        fn drop(&mut self) {
            if self.pending {
                unsafe { CancelIoEx(self.socket as HANDLE, &*self.overlapped) };
                self.finish_peek(true);
            }
        }
    }
}
