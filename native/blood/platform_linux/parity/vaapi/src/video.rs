use crate::{DecodedVideoFrame, EncodedVideoFrame, Result, StreamFormat};

/// The part of the crate's trait that `vaapi.rs` implements.
pub trait VideoDecoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Vec<DecodedVideoFrame>>;
    fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>>;
    fn take_format_change(&mut self) -> Option<StreamFormat>;
}

#[path = "../out/rust/native/opennow-streamer/crates/opennow-streamer-platform-linux/src/video/vaapi.rs"]
pub mod vaapi;
