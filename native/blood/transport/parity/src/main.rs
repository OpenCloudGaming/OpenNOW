//! Runs the shipped Rust video receiver over the traces `generate` writes.
//!
//!     transport-parity generate DIR [SEED]   write fuzz.traces, input.steps and the benchmark traces
//!     transport-parity parity FILE           print every result of every trace
//!     transport-parity input FILE            print every result of every input, audio and cursor step
//!     transport-parity bench FILE N          time N passes over the first trace, in nanoseconds
//!     transport-parity decrypt FILE N        time N passes of SRTP alone
//!     transport-parity allocations FILE      heap allocations of one pass
//!     transport-parity serve CLIENT SCENARIO [SEED]  play one session with a client program
//!     transport-parity connect FILE          be that client
//!     transport-parity offers FILE           print the answer to every WebRTC offer and candidate
//!     transport-parity serve-peer CLIENT SCENARIO [SEED]  play one WebRTC session with a client program
//!     transport-parity peer FILE             be that client
//!     transport-parity upload HZ LOSS OUTAGE ROUND_TRIP SECONDS SEED  play on a link that loses uploads, see upload.py
#![allow(dead_code, unused_imports)]

include!(concat!(env!("OUT_DIR"), "/transport/lib.rs"));

mod generate;
mod input;

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static CLOCK: Cell<(Option<Instant>, u64)> = const { Cell::new((None, 0)) };
}

/// The instant `ns` after the start of the program's only timeline.
fn trace_at(ns: u64) -> Instant {
    CLOCK.with(|clock| {
        let origin = clock.get().0.unwrap_or_else(Instant::now);
        clock.set((Some(origin), clock.get().1));
        origin + Duration::from_nanos(ns)
    })
}

fn set_trace_now(ns: u64) {
    trace_at(0);
    CLOCK.with(|clock| clock.set((clock.get().0, ns)));
}

static LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets the transport see the real clock from here on.
fn go_live() {
    LIVE.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn trace_now() -> Instant {
    if LIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return Instant::now();
    }
    trace_at(CLOCK.with(|clock| clock.get().1))
}

/// Receives for the server. A receive that times out on Windows can lose the datagram that arrives at that
/// moment, so the server waits first there. The Rust client does not, because the shipped crate does not.
fn receive(socket: &std::net::UdpSocket, buffer: &mut [u8]) -> std::io::Result<(usize, std::net::SocketAddr)> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{POLLRDNORM, WSAPOLLFD, WSAPoll};
        let mut poll = WSAPOLLFD { fd: socket.as_raw_socket() as _, events: POLLRDNORM, revents: 0 };
        if unsafe { WSAPoll(&mut poll, 1, 1) } == 0 {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
    }
    socket.recv_from(buffer)
}

#[cfg(feature = "count-allocations")]
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    pub static CALLS: AtomicU64 = AtomicU64::new(0);
    pub static BYTES: AtomicU64 = AtomicU64::new(0);
    struct Counting;
    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    fn count(size: usize) {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size as u64, Relaxed);
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count(layout.size());
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count(layout.size());
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            count(size);
            unsafe { System.realloc(pointer, layout, size) }
        }
        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) }
        }
    }
}

fn allocations() -> (u64, u64) {
    #[cfg(feature = "count-allocations")]
    return (
        counting::CALLS.load(std::sync::atomic::Ordering::Relaxed),
        counting::BYTES.load(std::sync::atomic::Ordering::Relaxed),
    );
    #[cfg(not(feature = "count-allocations"))]
    panic!("build with --features count-allocations");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = |at: usize| args.get(at).map(String::as_str);
    // As in the app, which does this while it plays. Otherwise a wait of a few milliseconds can take 16.
    #[cfg(windows)]
    if matches!(text(0), Some("connect" | "peer" | "serve" | "serve-peer")) {
        assert_eq!(unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) }, 0);
    }
    match (text(0), text(1)) {
        (Some("generate"), Some(directory)) => {
            let seed = text(2).map_or(1, |seed| seed.parse().expect("seed"));
            generate::write(directory, seed);
            webrtc::harness::write_offers(directory, seed);
        }
        (Some("parity"), Some(file)) => nvst::harness::parity(&std::fs::read(file).expect("traces")),
        (Some("input"), Some(file)) => input::run(&std::fs::read(file).expect("steps")),
        (Some("bench"), Some(file)) => {
            nvst::harness::bench(&std::fs::read(file).expect("trace"), text(2).expect("N").parse().expect("N"));
        }
        (Some("decrypt"), Some(file)) => {
            nvst::harness::decrypt(&std::fs::read(file).expect("trace"), text(2).expect("N").parse().expect("N"));
        }
        (Some("allocations"), Some(file)) => nvst::harness::count(&std::fs::read(file).expect("trace")),
        (Some("connect"), Some(file)) => nvst::harness::live::connect(file),
        (Some("offers"), Some(file)) => webrtc::harness::offers(file),
        (Some("peer"), Some(file)) => webrtc::harness::connect(file),
        (Some("serve-peer"), Some(program)) => {
            let seed = text(3).map_or(1, |seed| seed.parse().expect("seed"));
            webrtc::harness::serve(program, text(2).expect("SCENARIO"), seed);
        }
        (Some("upload"), Some(_)) => {
            let number = |at: usize| text(at).expect("HZ LOSS OUTAGE ROUND_TRIP SECONDS SEED").parse().expect("number");
            nvst::harness::upload::run(number(1), number(2), number(3), number(4), number(5), number(6));
        }
        (Some("serve"), Some(program)) => {
            let seed = text(3).map_or(1, |seed| seed.parse().expect("seed"));
            nvst::harness::live::serve(program, text(2).expect("SCENARIO"), seed);
        }
        _ => panic!("usage: generate DIR [SEED] | parity FILE | input FILE | bench FILE N | decrypt FILE N | allocations FILE | serve CLIENT SCENARIO [SEED] | connect FILE"),
    }
}
