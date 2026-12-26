use std::io;
use std::net::{SocketAddr, UdpSocket};

/// Like [`UdpSocket::recv_from`], within the socket's read timeout.
///
/// A receive that times out on Windows can lose the datagram that arrives at that moment, so there the
/// timeout passes in `WSAPoll` and the receive itself never waits.
pub(crate) fn recv_from(socket: &UdpSocket, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
    #[cfg(windows)]
    wait_readable(socket)?;
    socket.recv_from(buffer)
}

#[cfg(windows)]
fn wait_readable(socket: &UdpSocket) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        POLLRDNORM, WSAGetLastError, WSAPOLLFD, WSAPoll,
    };

    let Some(timeout) = socket.read_timeout()? else {
        return Ok(());
    };
    let timeout = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let mut poll = WSAPOLLFD {
        fd: socket.as_raw_socket() as usize,
        events: POLLRDNORM,
        revents: 0,
    };
    match unsafe { WSAPoll(&mut poll, 1, timeout) } {
        0 => Err(io::ErrorKind::TimedOut.into()),
        1.. => Ok(()),
        _ => Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() })),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Media::{TIMERR_NOERROR, timeBeginPeriod, timeEndPeriod};

    /// Aims each datagram at the end of a wait: a little later after one that came in time, a little
    /// earlier after one that did not. A receive that loses datagrams there loses several in 1000.
    #[test]
    fn a_datagram_that_arrives_as_the_wait_ends_is_not_lost() {
        const STEP: Duration = Duration::from_micros(5);
        let wait = Some(Duration::from_millis(1));
        assert_eq!(unsafe { timeBeginPeriod(1) }, TIMERR_NOERROR);
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        let (aim_at, aims) = mpsc::channel::<Instant>();
        let (report, sent) = mpsc::channel();
        let sender = std::thread::spawn(move || {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            for due in aims {
                while Instant::now() < due {
                    std::hint::spin_loop();
                }
                socket.send_to(b"datagram", address).unwrap();
                report.send(()).unwrap();
            }
        });
        let mut buffer = [0_u8; 64];
        // Rounds start as a wait ends, so that they all last about as long.
        let mut wait_out = || {
            let started = Instant::now();
            socket.set_read_timeout(wait).unwrap();
            assert!(recv_from(&socket, &mut buffer).is_err());
            started.elapsed()
        };
        let mut waits: Vec<_> = (0..15).map(|_| wait_out()).collect();
        waits.sort();
        let mut aim = waits[waits.len() / 2];
        let mut late = 0;
        for round in 0..1000 {
            wait_out();
            aim_at.send(Instant::now() + aim).unwrap();
            let in_time = recv_from(&socket, &mut [0_u8; 64]).is_ok();
            sent.recv().unwrap();
            if in_time {
                aim += STEP;
                continue;
            }
            late += 1;
            aim = aim.saturating_sub(STEP);
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            if let Err(error) = recv_from(&socket, &mut [0_u8; 64]) {
                panic!("round {round}: the datagram sent as the wait ended is gone: {error}");
            }
        }
        drop(aim_at);
        sender.join().unwrap();
        unsafe { timeEndPeriod(1) };
        assert!(late > 0, "no wait ended before its datagram");
    }
}
