//! The parts of the Rust crate's `video` module that its two decoders need.
use std::path::{Path, PathBuf};

use crate::{DecodedVideoFrame, EncodedVideoFrame, Result, StreamFormat, VideoCodec};

#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/video/mediacodec.rs"]
mod mediacodec;
#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/video/v4l2.rs"]
mod v4l2;
#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/video/v4l2_request.rs"]
mod v4l2_request;

pub(crate) use mediacodec::probe_mediacodec;

pub(crate) trait VideoDecoder {
    fn close(&mut self) -> Result<()> {
        Ok(())
    }
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Vec<DecodedVideoFrame>>;
    fn poll(&mut self) -> Result<Vec<DecodedVideoFrame>> {
        Ok(Vec::new())
    }
    fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>>;
    fn take_format_change(&mut self) -> Option<StreamFormat>;
}

pub(crate) fn mediacodec(codec: VideoCodec, format: StreamFormat, socket: &str) -> Result<Box<dyn VideoDecoder>> {
    Ok(Box::new(mediacodec::MediaCodecDecoder::open(codec, format, Some(Path::new(socket)))?))
}

pub(crate) fn v4l2(format: StreamFormat, device: Option<PathBuf>) -> Result<Box<dyn VideoDecoder>> {
    Ok(Box::new(v4l2::V4l2Decoder::open(format, device)?))
}

pub(crate) fn devices() -> Vec<String> {
    v4l2::probe_v4l2_devices().iter().map(|device| format!("device {}", device.description())).collect()
}

pub(crate) fn request(codec: VideoCodec, width: u32, height: u32) -> String {
    match v4l2_request::probe(codec, width, height) {
        Ok(found) => match found.max_dimensions {
            Some([width, height]) => format!("request {} up to {width}x{height}", found.detail),
            None => format!("request {}", found.detail),
        },
        Err(error) => format!("error {error}"),
    }
}
