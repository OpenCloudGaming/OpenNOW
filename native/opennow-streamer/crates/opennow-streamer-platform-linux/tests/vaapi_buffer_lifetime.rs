#![cfg(feature = "vaapi")]
//! Decodes pictures with several slices through the real H.264 VA-API backend. The `va*`
//! functions below replace libva's: this executable's symbols win over the shared library's.

use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::{Arc, Mutex, MutexGuard};

use cros_codecs::backend::vaapi::decoder::VaapiBackend;
use cros_codecs::decoder::stateless::h264::H264;
use cros_codecs::decoder::stateless::{DecodeError, StatelessDecoder, StatelessVideoDecoder};
use cros_codecs::decoder::{BlockingMode, DecodedHandle, DecoderEvent};
use cros_codecs::libva::{self, Display, Surface, VAStatus, VASurfaceID};
use cros_codecs::video_frame::{ReadMapping, VideoFrame, WriteMapping};
use cros_codecs::{Fourcc, Resolution};

/// Three 64x64 pictures of four slices each, one IDR followed by two P:
/// `ffmpeg -f lavfi -i testsrc=size=64x64:rate=30 -frames:v 3 -pix_fmt yuv420p -c:v libx264
/// -preset ultrafast -tune zerolatency
/// -x264-params threads=1:slices=4:repeat-headers=1:keyint=30
/// -bsf:v filter_units=remove_types=6 -f h264 multi_slice_64x64.h264`
const BITSTREAM: &[u8] = include_bytes!("fixtures/multi_slice_64x64.h264");
const PICTURES: usize = 3;
/// Picture parameters, IQ matrix, and parameters and data for each of the four slices.
const BUFFERS_PER_PICTURE: usize = 2 + 2 * 4;
const SUCCESS: VAStatus = libva::VA_STATUS_SUCCESS as VAStatus;

#[derive(Default)]
struct Driver {
    next_id: c_uint,
    live: BTreeSet<c_uint>,
    rendered: Vec<c_uint>,
    submitted: Vec<Vec<c_uint>>,
    outlived_submission: BTreeSet<c_uint>,
}

static DRIVER: Mutex<Driver> = Mutex::new(Driver {
    next_id: 0,
    live: BTreeSet::new(),
    rendered: Vec::new(),
    submitted: Vec::new(),
    outlived_submission: BTreeSet::new(),
});

fn driver() -> MutexGuard<'static, Driver> {
    DRIVER.lock().unwrap()
}

unsafe fn write_new_id(output: *mut c_uint) -> VAStatus {
    let mut driver = driver();
    driver.next_id += 1;
    unsafe { *output = driver.next_id };
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaGetDisplayDRM(_: c_int) -> *mut c_void {
    std::ptr::dangling_mut()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaInitialize(
    _: *mut c_void,
    major: *mut c_int,
    minor: *mut c_int,
) -> VAStatus {
    unsafe {
        *major = 1;
        *minor = 20;
    }
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaTerminate(_: *mut c_void) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaErrorStr(_: VAStatus) -> *const c_char {
    c"mock error".as_ptr()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaCreateConfig(
    _: *mut c_void,
    _: c_int,
    _: c_uint,
    _: *mut c_void,
    _: c_int,
    id: *mut c_uint,
) -> VAStatus {
    unsafe { write_new_id(id) }
}

#[unsafe(no_mangle)]
extern "C" fn vaDestroyConfig(_: *mut c_void, _: c_uint) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaCreateContext(
    _: *mut c_void,
    _: c_uint,
    _: c_int,
    _: c_int,
    _: c_int,
    _: *mut c_uint,
    _: c_int,
    id: *mut c_uint,
) -> VAStatus {
    unsafe { write_new_id(id) }
}

#[unsafe(no_mangle)]
extern "C" fn vaDestroyContext(_: *mut c_void, _: c_uint) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaCreateSurfaces(
    _: *mut c_void,
    _: c_uint,
    _: c_uint,
    _: c_uint,
    ids: *mut VASurfaceID,
    count: c_uint,
    _: *mut c_void,
    _: c_uint,
) -> VAStatus {
    assert_eq!(count, 1);
    unsafe { write_new_id(ids) }
}

#[unsafe(no_mangle)]
extern "C" fn vaDestroySurfaces(_: *mut c_void, _: *mut VASurfaceID, _: c_int) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaCreateBuffer(
    _: *mut c_void,
    _: c_uint,
    _: c_uint,
    _: c_uint,
    _: c_uint,
    _: *mut c_void,
    id: *mut c_uint,
) -> VAStatus {
    unsafe { write_new_id(id) };
    let mut driver = driver();
    let outlived = driver
        .submitted
        .iter()
        .flatten()
        .filter(|buffer| driver.live.contains(buffer))
        .copied()
        .collect::<Vec<_>>();
    driver.outlived_submission.extend(outlived);
    driver.live.insert(unsafe { *id });
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaDestroyBuffer(_: *mut c_void, id: c_uint) -> VAStatus {
    assert!(driver().live.remove(&id), "buffer {id} destroyed twice");
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaBeginPicture(_: *mut c_void, _: c_uint, _: VASurfaceID) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaRenderPicture(
    _: *mut c_void,
    _: c_uint,
    buffers: *mut c_uint,
    count: c_int,
) -> VAStatus {
    let buffers = unsafe { std::slice::from_raw_parts(buffers, count as usize) };
    let mut driver = driver();
    assert!(buffers.iter().all(|buffer| driver.live.contains(buffer)));
    driver.rendered.extend(buffers);
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaEndPicture(_: *mut c_void, _: c_uint) -> VAStatus {
    let mut driver = driver();
    assert!(
        driver
            .rendered
            .iter()
            .all(|buffer| driver.live.contains(buffer))
    );
    let rendered = std::mem::take(&mut driver.rendered);
    driver.submitted.push(rendered);
    SUCCESS
}

#[unsafe(no_mangle)]
extern "C" fn vaSyncSurface(_: *mut c_void, _: VASurfaceID) -> VAStatus {
    SUCCESS
}

#[unsafe(no_mangle)]
unsafe extern "C" fn vaQuerySurfaceStatus(
    _: *mut c_void,
    _: VASurfaceID,
    status: *mut c_uint,
) -> VAStatus {
    unsafe { *status = libva::VASurfaceStatus::VASurfaceReady };
    SUCCESS
}

#[derive(Debug)]
struct Frame;

impl VideoFrame for Frame {
    type MemDescriptor = ();
    type NativeHandle = Surface<()>;

    fn fourcc(&self) -> Fourcc {
        Fourcc::from(b"NV12")
    }

    fn resolution(&self) -> Resolution {
        Resolution::from((64, 64))
    }

    fn get_plane_size(&self) -> Vec<usize> {
        vec![4096, 2048]
    }

    fn get_plane_pitch(&self) -> Vec<usize> {
        vec![64, 64]
    }

    fn map<'a>(&'a self) -> Result<Box<dyn ReadMapping<'a> + 'a>, String> {
        Err("test frame has no pixel storage".into())
    }

    fn map_mut<'a>(&'a mut self) -> Result<Box<dyn WriteMapping<'a> + 'a>, String> {
        Err("test frame has no pixel storage".into())
    }

    fn to_native_handle(&self, display: &Arc<Display>) -> Result<Self::NativeHandle, String> {
        display
            .create_surfaces(libva::VA_RT_FORMAT_YUV420, None, 64, 64, None, vec![()])
            .map_err(|error| error.to_string())?
            .pop()
            .ok_or_else(|| "no surface".to_owned())
    }
}

#[test]
fn submitted_picture_buffers_are_destroyed_before_the_next_picture_is_built() {
    let display = Display::open_drm_display("/dev/null").unwrap();
    let mut decoder = StatelessDecoder::<H264, VaapiBackend<Frame>>::new_vaapi(
        display,
        BlockingMode::NonBlocking,
    )
    .unwrap();
    let mut remaining = BITSTREAM;
    let mut ready = 0;
    let mut event_retries = 0;
    let mut flushed = false;
    while !flushed {
        if remaining.is_empty() {
            decoder.flush().unwrap();
            flushed = true;
        } else {
            match decoder.decode(0, remaining, &mut || Some(Frame)) {
                Ok(consumed) => remaining = &remaining[consumed..],
                Err(DecodeError::CheckEvents) => {
                    event_retries += 1;
                    assert!(
                        event_retries < 8,
                        "decoder did not leave format negotiation"
                    );
                }
                Err(error) => panic!("decode failed: {error}"),
            }
        }
        while let Some(event) = decoder.next_event() {
            if let DecoderEvent::FrameReady(handle) = event {
                handle.sync().unwrap();
                ready += 1;
            }
        }
    }
    assert_eq!(ready, PICTURES);
    drop(decoder);

    let driver = driver();
    assert_eq!(
        driver.submitted.iter().map(Vec::len).collect::<Vec<_>>(),
        [BUFFERS_PER_PICTURE; PICTURES]
    );
    assert_eq!(driver.outlived_submission, BTreeSet::new());
    assert!(driver.live.is_empty(), "leaked buffers: {:?}", driver.live);
}
