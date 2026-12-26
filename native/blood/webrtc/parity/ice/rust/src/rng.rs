//! Takes the place of str0m-proto's generator, so that Rust draws the numbers `webrtc.Rng` would.
//! Pair ids, which nobody sees, come from a stream of their own.
use std::cell::Cell;

pub struct NonCryptographicRng;

thread_local! {
    static STATE: Cell<u64> = const { Cell::new(0) };
    static IDS: Cell<u64> = const { Cell::new(1) };
}

fn next(state: &'static std::thread::LocalKey<Cell<u64>>) -> u64 {
    let s = state.get().wrapping_add(0x9E3779B97F4A7C15);
    state.set(s);
    let z = (s ^ (s >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

impl NonCryptographicRng {
    pub fn swap_state(state: u64) -> u64 {
        STATE.replace(state)
    }
    pub fn u8() -> u8 {
        (next(&STATE) >> 56) as u8
    }
    pub fn u16() -> u16 {
        (next(&STATE) >> 48) as u16
    }
    pub fn u32() -> u32 {
        (next(&STATE) >> 32) as u32
    }
    pub fn u64() -> u64 {
        next(&STATE)
    }
    pub fn f32() -> f32 {
        (next(&IDS) >> 40) as f32 / (1u64 << 24) as f32
    }
}
