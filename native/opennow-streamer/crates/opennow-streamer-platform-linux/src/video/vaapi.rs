use std::borrow::Borrow;
use std::fmt;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex, Weak};

use cros_codecs::backend::vaapi::decoder::{INITIAL_CONTEXT_SIZE, VaapiBackend};
use cros_codecs::decoder::stateless::h264::H264;
use cros_codecs::decoder::stateless::{DecodeError, StatelessDecoder, StatelessVideoDecoder};
use cros_codecs::decoder::{DecodedHandle, DecoderEvent};
use cros_codecs::libva::{self, Display, Surface, UsageHint};
use cros_codecs::video_frame::{ReadMapping, VideoFrame, WriteMapping};
use cros_codecs::{Fourcc, Resolution};

use super::VideoDecoder;
use crate::{
    ChromaLocation, DecodedVideoFrame, DmaBufFrame, DmaBufLayer, DmaBufObject, DmaBufPlane,
    EncodedVideoFrame, Error, PixelFormat, Result, StreamFormat, Subsystem,
};

const MAX_DECODE_RETRIES: usize = 16;

// Mesa radeonsi rejects H.264 decode contexts below 64x64 and V4L2-backed
// drivers (Qualcomm iris) below 96x96; a smaller probe hid working decoders.
const _: () = assert!(INITIAL_CONTEXT_SIZE >= 96);

fn h264_access_unit_payload(data: &[u8]) -> &[u8] {
    let end = data
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(data.len(), |index| index + 1);
    &data[..end]
}

/// One DMA-BUF object of a DRM-PRIME export. Mirrors cros-libva's descriptor,
/// which cannot be constructed outside that crate.
struct ExportedObject {
    fd: OwnedFd,
    size: u32,
    drm_format_modifier: u64,
}

/// One layer of a DRM-PRIME export.
struct ExportedLayer {
    drm_format: u32,
    num_planes: u32,
    object_index: [u8; 4],
    offset: [u32; 4],
    pitch: [u32; 4],
}

struct ExportedSurface {
    objects: Vec<ExportedObject>,
    layers: Vec<ExportedLayer>,
}

/// Exports a VA surface as DRM-PRIME.
///
/// This must only be called once the surface has been decoded into. Drivers are
/// permitted to defer the real buffer allocation until the surface is bound to
/// a decode context, so an export taken at allocation time can describe backing
/// that is subsequently discarded.
fn export_prime(
    display: &Display,
    id: libva::VASurfaceID,
) -> std::result::Result<ExportedSurface, String> {
    let mut descriptor: libva::VADRMPRIMESurfaceDescriptor = Default::default();
    // Safe because `display` is a live VADisplay, `id` is one of its surfaces,
    // and `descriptor` matches the memory type requested below.
    let status = unsafe {
        libva::vaExportSurfaceHandle(
            display.handle(),
            id,
            libva::VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
            libva::VA_EXPORT_SURFACE_READ_ONLY | libva::VA_EXPORT_SURFACE_COMPOSED_LAYERS,
            &mut descriptor as *mut _ as *mut std::ffi::c_void,
        )
    };
    if status != libva::VA_STATUS_SUCCESS as libva::VAStatus {
        return Err(format!(
            "VA-API could not export the decoded surface as DRM PRIME (status {status})"
        ));
    }
    let objects = (0..descriptor.num_objects as usize)
        .take(4)
        .map(|index| descriptor.objects[index])
        .map(|object| ExportedObject {
            // Safe because `vaExportSurfaceHandle` returned this descriptor and
            // transfers ownership of its file descriptors to the caller.
            fd: unsafe { OwnedFd::from_raw_fd(object.fd) },
            size: object.size,
            drm_format_modifier: object.drm_format_modifier,
        })
        .collect();
    let layers = (0..descriptor.num_layers as usize)
        .take(4)
        .map(|index| descriptor.layers[index])
        .map(|layer| ExportedLayer {
            drm_format: layer.drm_format,
            num_planes: layer.num_planes,
            object_index: [
                layer.object_index[0] as u8,
                layer.object_index[1] as u8,
                layer.object_index[2] as u8,
                layer.object_index[3] as u8,
            ],
            offset: layer.offset,
            pitch: layer.pitch,
        })
        .collect();
    Ok(ExportedSurface { objects, layers })
}

/// Surfaces kept for later pictures, those still on screen included. More than a
/// full queue and the pictures a presenter works on never wait here.
const MOST_IDLE_SURFACES: usize = 8;

struct IdleSurface {
    surface: Surface<()>,
    size: Resolution,
    /// Shared with the `VaFrame` that shows this surface.
    shown: Arc<()>,
}

/// Surfaces no picture of the decoder uses, oldest first.
///
/// A new surface costs the kernel fresh memory, most of a 4K picture's time, so
/// the next picture takes one of these once nobody shows it.
#[derive(Default)]
struct SurfacePool(Mutex<Vec<IdleSurface>>);

impl SurfacePool {
    fn take(&self, size: Resolution) -> Option<Surface<()>> {
        let mut idle = self.0.lock().ok()?;
        let at = idle
            .iter()
            .position(|kept| kept.size == size && Arc::strong_count(&kept.shown) == 1)?;
        Some(idle.remove(at).surface)
    }

    fn put(&self, kept: IdleSurface) {
        let Ok(mut idle) = self.0.lock() else {
            return;
        };
        idle.push(kept);
        let oldest = (idle.len() > MOST_IDLE_SURFACES).then(|| idle.remove(0));
        drop(idle);
        drop(oldest);
    }

    fn clear(&self) {
        if let Ok(mut idle) = self.0.lock() {
            idle.clear();
        }
    }
}

/// A decode surface that returns to its pool when the decoder drops it.
struct PooledSurface {
    kept: Option<IdleSurface>,
    pool: Weak<SurfacePool>,
}

impl Borrow<Surface<()>> for PooledSurface {
    fn borrow(&self) -> &Surface<()> {
        &self
            .kept
            .as_ref()
            .expect("a pooled surface is taken once")
            .surface
    }
}

impl From<PooledSurface> for Surface<()> {
    fn from(mut pooled: PooledSurface) -> Self {
        pooled
            .kept
            .take()
            .expect("a pooled surface is taken once")
            .surface
    }
}

impl Drop for PooledSurface {
    fn drop(&mut self) {
        if let (Some(kept), Some(pool)) = (self.kept.take(), self.pool.upgrade()) {
            pool.put(kept);
        }
    }
}

struct VaFrame {
    visible: Resolution,
    coded: Resolution,
    stride: usize,
    surface: Mutex<Option<(Arc<Display>, libva::VASurfaceID)>>,
    exported: Mutex<Option<Arc<ExportedSurface>>>,
    shown: Arc<()>,
    pool: Weak<SurfacePool>,
}

impl VaFrame {
    fn new(visible: Resolution, coded: Resolution, pool: Weak<SurfacePool>) -> Self {
        let coded_width = align(coded.width.max(visible.width), 16);
        let coded_height = align(coded.height.max(visible.height), 16);
        let stride = align(coded_width, 64) as usize;
        Self {
            visible,
            coded: Resolution::from((coded_width, coded_height)),
            stride,
            surface: Mutex::new(None),
            exported: Mutex::new(None),
            shown: Arc::new(()),
            pool,
        }
    }

    /// Returns the DRM-PRIME export of this frame's surface, taking it on first
    /// use so that it describes the buffer the decoder actually wrote to.
    ///
    /// Exporting at allocation time is not equivalent: a driver may back a
    /// surface that has never been decoded into with a throwaway allocation and
    /// drop it once the surface is bound to a real decode context, and may
    /// negotiate the final capture format only on the first decoded frame. The
    /// export is stable per surface afterwards, so caching it here is sound.
    fn exported(&self) -> std::result::Result<Arc<ExportedSurface>, String> {
        let mut exported = self
            .exported
            .lock()
            .map_err(|_| "VA-API export state was poisoned".to_owned())?;
        if let Some(existing) = exported.as_ref() {
            return Ok(existing.clone());
        }
        let surface = self
            .surface
            .lock()
            .map_err(|_| "VA-API surface state was poisoned".to_owned())?;
        let (display, id) = surface
            .as_ref()
            .ok_or_else(|| "VA-API frame has no decode surface to export".to_owned())?;
        let fresh = Arc::new(export_prime(display, *id)?);
        *exported = Some(fresh.clone());
        Ok(fresh)
    }
}

impl fmt::Debug for VaFrame {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VaFrame")
            .field("visible", &self.visible)
            .field("coded", &self.coded)
            .field("stride", &self.stride)
            .finish_non_exhaustive()
    }
}

impl VideoFrame for VaFrame {
    type MemDescriptor = ();
    type NativeHandle = PooledSurface;

    fn fourcc(&self) -> Fourcc {
        Fourcc::from(b"NV12")
    }

    fn resolution(&self) -> Resolution {
        self.visible
    }

    fn get_plane_size(&self) -> Vec<usize> {
        vec![
            self.stride * self.coded.height as usize,
            self.stride * self.coded.height as usize / 2,
        ]
    }

    fn get_plane_pitch(&self) -> Vec<usize> {
        vec![self.stride, self.stride]
    }

    fn map<'a>(&'a self) -> std::result::Result<Box<dyn ReadMapping<'a> + 'a>, String> {
        Err("VA-API zero-copy frames are not CPU mappable".to_owned())
    }

    fn map_mut<'a>(&'a mut self) -> std::result::Result<Box<dyn WriteMapping<'a> + 'a>, String> {
        Err("VA-API zero-copy frames are not CPU mappable".to_owned())
    }

    fn to_native_handle(
        &self,
        display: &Arc<Display>,
    ) -> std::result::Result<Self::NativeHandle, String> {
        let reused = self.pool.upgrade().and_then(|pool| pool.take(self.coded));
        let surface = match reused {
            Some(surface) => surface,
            None => display
                .create_surfaces(
                    libva::VA_RT_FORMAT_YUV420,
                    Some(libva::VA_FOURCC_NV12),
                    self.coded.width,
                    self.coded.height,
                    Some(UsageHint::USAGE_HINT_DECODER | UsageHint::USAGE_HINT_EXPORT),
                    vec![()],
                )
                .map_err(|error| error.to_string())?
                .pop()
                .ok_or_else(|| "VA-API did not create a decode surface".to_owned())?,
        };
        // The export is deferred to `exported()`; see its documentation for why
        // it cannot be taken here.
        *self
            .surface
            .lock()
            .map_err(|_| "VA-API surface state was poisoned".to_owned())? =
            Some((display.clone(), surface.id()));
        Ok(PooledSurface {
            kept: Some(IdleSurface {
                surface,
                size: self.coded,
                shown: self.shown.clone(),
            }),
            pool: self.pool.clone(),
        })
    }
}

pub(crate) struct VaApiDecoder {
    decoder: H264VaapiDecoder,
    surfaces: Arc<SurfacePool>,
    requested_format: StreamFormat,
    allocation_visible: Resolution,
    allocation_coded: Resolution,
    pending_format_change: Option<StreamFormat>,
}

impl VaApiDecoder {
    pub fn probe() -> std::result::Result<String, String> {
        let (display, decoder) = open_h264_device()?;
        let probe_frame = VaFrame::new(
            Resolution::from((INITIAL_CONTEXT_SIZE, INITIAL_CONTEXT_SIZE)),
            Resolution::from((INITIAL_CONTEXT_SIZE, INITIAL_CONTEXT_SIZE)),
            Weak::new(),
        );
        drop(
            probe_frame
                .to_native_handle(&display)
                .map_err(|error| format!("VA-API cannot allocate an NV12 user surface: {error}"))?,
        );
        let vendor = display
            .query_vendor_string()
            .unwrap_or_else(|_| "VA-API H.264 device".to_owned());
        drop(decoder);
        Ok(vendor)
    }

    pub fn open(format: StreamFormat) -> Result<Self> {
        format.validate()?;
        if format.pixel_format != PixelFormat::Nv12
            || format.color_transfer != crate::ColorTransfer::Sdr
        {
            return Err(Error::unavailable(
                Subsystem::VaApi,
                "native H.264 VAAPI decoder only supports SDR NV12; HDR requires FFmpeg VAAPI",
            ));
        }
        let (_, decoder) =
            open_h264_device().map_err(|error| Error::unavailable(Subsystem::VaApi, error))?;
        let resolution = Resolution::from((format.width, format.height));
        Ok(Self {
            decoder,
            surfaces: Arc::default(),
            requested_format: format,
            allocation_visible: resolution,
            allocation_coded: resolution,
            pending_format_change: None,
        })
    }

    fn drain_events(&mut self) -> Result<Vec<DecodedVideoFrame>> {
        let mut frames = Vec::new();
        while let Some(event) = self.decoder.next_event() {
            match event {
                DecoderEvent::FormatChanged => {
                    let info = self.decoder.stream_info().ok_or_else(|| {
                        Error::backend(Subsystem::VaApi, "format change had no stream info")
                    })?;
                    self.surfaces.clear();
                    self.allocation_visible = info.display_resolution;
                    self.allocation_coded = info.coded_resolution;
                    self.requested_format.width = info.display_resolution.width;
                    self.requested_format.height = info.display_resolution.height;
                    self.requested_format.pixel_format = PixelFormat::Nv12;
                    self.pending_format_change = Some(self.requested_format);
                }
                DecoderEvent::FrameReady(handle) => {
                    handle
                        .sync()
                        .map_err(|error| Error::backend(Subsystem::VaApi, error.to_string()))?;
                    let timestamp_us = handle.timestamp();
                    let visible = handle.display_resolution();
                    let frame = handle.video_frame();
                    let exported = frame
                        .exported()
                        .map_err(|error| Error::backend(Subsystem::VaApi, error))?;
                    let objects = exported
                        .objects
                        .iter()
                        .map(|object| DmaBufObject {
                            fd: object.fd.as_raw_fd(),
                            size: object.size as usize,
                            format_modifier: object.drm_format_modifier,
                        })
                        .collect();
                    let layers = exported
                        .layers
                        .iter()
                        .map(|layer| DmaBufLayer {
                            format: layer.drm_format,
                            planes: (0..layer.num_planes.min(4) as usize)
                                .map(|index| DmaBufPlane {
                                    object_index: layer.object_index[index] as usize,
                                    offset: layer.offset[index] as usize,
                                    pitch: layer.pitch[index] as usize,
                                })
                                .collect(),
                        })
                        .collect();
                    let dmabuf = DmaBufFrame::new(objects, layers, frame);
                    let decoded = DecodedVideoFrame {
                        format: StreamFormat {
                            width: visible.width,
                            height: visible.height,
                            pixel_format: PixelFormat::Nv12,
                            chroma_location: ChromaLocation::Left,
                            ..self.requested_format
                        },
                        planes: Vec::new(),
                        dmabuf: Some(Arc::new(dmabuf)),
                        vulkan: None,
                        timestamp_us,
                    };
                    decoded.validate()?;
                    frames.push(decoded);
                }
            }
        }
        Ok(frames)
    }
}

type H264VaapiDecoder = StatelessDecoder<H264, VaapiBackend<VaFrame>>;

fn open_h264_device() -> std::result::Result<(Arc<Display>, H264VaapiDecoder), String> {
    let mut reason = "no /dev/dri/renderD* node initialized through VA-API".to_owned();
    for index in 128..192 {
        let Ok(display) = Display::open_drm_display(format!("/dev/dri/renderD{index}")) else {
            continue;
        };
        match validate_h264_display(&display).and_then(|()| open_h264_decoder(Arc::clone(&display)))
        {
            Ok(decoder) => return Ok((display, decoder)),
            Err(error) => reason = error,
        }
    }
    Err(reason)
}

fn open_h264_decoder(display: Arc<Display>) -> std::result::Result<H264VaapiDecoder, String> {
    // cros-codecs creates a placeholder context without render targets in its
    // constructor (`INITIAL_CONTEXT_SIZE` in the vendored backend). Some drivers
    // advertise H.264 and allocate surfaces but reject that context shape
    // (notably nvidia-vaapi-driver). Exercise the
    // exact operation first so an incompatible driver becomes a normal
    // capability failure instead of reaching the dependency's `expect`.
    validate_initial_context(&display)?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        H264VaapiDecoder::new_vaapi(display, cros_codecs::decoder::BlockingMode::NonBlocking)
    }))
    .map_err(|_| "VA-API decoder initialization panicked".to_owned())?
    .map_err(|error| error.to_string())
}

fn validate_initial_context(display: &Arc<Display>) -> std::result::Result<(), String> {
    let config = display
        .create_config(
            vec![libva::VAConfigAttrib {
                type_: libva::VAConfigAttribType::VAConfigAttribRTFormat,
                value: libva::VA_RT_FORMAT_YUV420,
            }],
            libva::VAProfile::VAProfileH264Main,
            libva::VAEntrypoint::VAEntrypointVLD,
        )
        .map_err(|error| format!("VA-API cannot create the H.264 decoder config: {error}"))?;
    drop(
        display
            .create_context::<()>(
                &config,
                INITIAL_CONTEXT_SIZE,
                INITIAL_CONTEXT_SIZE,
                None,
                true,
            )
            .map_err(|error| {
                format!("VA-API cannot create the initial H.264 decoder context: {error}")
            })?,
    );
    Ok(())
}

impl VideoDecoder for VaApiDecoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Vec<DecodedVideoFrame>> {
        let data = h264_access_unit_payload(&frame.data);
        let mut offset = 0;
        let mut output = Vec::new();
        let mut retries = 0;
        while offset < data.len() {
            let visible = self.allocation_visible;
            let coded = self.allocation_coded;
            let pool = Arc::downgrade(&self.surfaces);
            let mut allocate = || Some(VaFrame::new(visible, coded, pool.clone()));
            match self
                .decoder
                .decode(frame.timestamp_us, &data[offset..], &mut allocate)
            {
                Ok(consumed) if consumed > 0 => {
                    offset += consumed;
                    retries = 0;
                    output.extend(self.drain_events()?);
                }
                Ok(_) => {
                    return Err(Error::backend(
                        Subsystem::VaApi,
                        "decoder accepted zero bytes",
                    ));
                }
                Err(DecodeError::CheckEvents | DecodeError::NotEnoughOutputBuffers(_)) => {
                    output.extend(self.drain_events()?);
                    retries += 1;
                    if retries > MAX_DECODE_RETRIES {
                        return Err(Error::backend(
                            Subsystem::VaApi,
                            "decoder made no progress after handling pending events",
                        ));
                    }
                }
                Err(error) => {
                    return Err(decode_error(error));
                }
            }
        }
        self.decoder.end_access_unit().map_err(decode_error)?;
        output.extend(self.drain_events()?);
        Ok(output)
    }

    fn flush(&mut self) -> Result<Vec<DecodedVideoFrame>> {
        self.decoder
            .flush()
            .map_err(|error| Error::backend(Subsystem::VaApi, error.to_string()))?;
        self.drain_events()
    }

    fn take_format_change(&mut self) -> Option<StreamFormat> {
        self.pending_format_change.take()
    }
}

fn decode_error(error: DecodeError) -> Error {
    match error {
        DecodeError::ReferenceLost(reason) => Error::ReferenceLost {
            subsystem: Subsystem::VaApi,
            reason,
        },
        other => Error::backend(Subsystem::VaApi, other.to_string()),
    }
}

const fn align(value: u32, alignment: u32) -> u32 {
    value.div_ceil(alignment) * alignment
}

fn validate_h264_display(display: &Display) -> std::result::Result<(), String> {
    let profiles = display
        .query_config_profiles()
        .map_err(|error| error.to_string())?;
    if !profiles.contains(&libva::VAProfile::VAProfileH264Main) {
        return Err("VA-API device exposes no H.264 Main profile".to_owned());
    }
    let entrypoints = display
        .query_config_entrypoints(libva::VAProfile::VAProfileH264Main)
        .map_err(|error| error.to_string())?;
    if !entrypoints.contains(&libva::VAEntrypoint::VAEntrypointVLD) {
        return Err("VA-API device exposes no H.264 VLD entrypoint".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cros_codecs::codec::h264::parser::Nalu;
    use std::io::Cursor;

    #[test]
    fn h264_access_unit_padding_does_not_require_an_extra_nal() {
        for prefix in [&[0, 0, 1][..], &[0, 0, 0, 1][..]] {
            for padding in [1, 2, 1280] {
                let mut encoded = prefix.to_vec();
                encoded.extend_from_slice(&[0x65, 0x80]);
                encoded.resize(encoded.len() + padding, 0);
                let data = h264_access_unit_payload(&encoded);
                let mut offset = 0;
                let mut nals = 0;
                while offset < data.len() {
                    let nal = Nalu::next(&mut Cursor::new(&data[offset..])).unwrap();
                    offset += nal.offset + nal.size;
                    nals += 1;
                }
                assert_eq!(nals, 1);
            }
        }
    }

    #[test]
    fn h264_access_unit_payload_preserves_internal_zeroes_and_nals() {
        let encoded = [0, 0, 0, 1, 0x67, 0x80, 0, 0, 0, 1, 0x65, 0, 0, 3, 0, 0x80];
        let mut padded = encoded.to_vec();
        padded.extend_from_slice(&[0; 32]);
        let data = h264_access_unit_payload(&padded);
        assert_eq!(data, encoded);
        let first = Nalu::next(&mut Cursor::new(data)).unwrap();
        let consumed = first.offset + first.size;
        let second = Nalu::next(&mut Cursor::new(&data[consumed..])).unwrap();
        assert_eq!(consumed + second.offset + second.size, data.len());
        assert_eq!(h264_access_unit_payload(&encoded), encoded);
    }

    #[test]
    fn h264_access_unit_payload_does_not_hide_invalid_framing() {
        for encoded in [&[0, 0, 0, 0][..], &[0x65, 0x80, 0, 0][..], &[0, 0, 1][..]] {
            assert!(Nalu::next(&mut Cursor::new(h264_access_unit_payload(encoded))).is_err());
        }
    }

    #[test]
    #[ignore = "requires the isolated VA-API mock driver harness"]
    fn mocked_driver_h264_decode_reuses_surfaces_nobody_shows() {
        const SHOWN: usize = 4;
        let display = Display::open_drm_display("/dev/dri/renderD128").unwrap();
        // The mock driver numbers its surfaces in the order it makes them.
        let next_surface = || {
            display
                .create_surfaces(libva::VA_RT_FORMAT_YUV420, None, 64, 64, None, vec![()])
                .unwrap()[0]
                .id() as usize
        };
        let stream = include_bytes!("../../tests/fixtures/software_decode_64x64.h264");
        let mut starts = (0..stream.len() - 3)
            .filter(|&at| stream[at..at + 3] == [0, 0, 1])
            .collect::<Vec<_>>();
        starts.push(stream.len());
        let mut decoder = VaApiDecoder::open(StreamFormat::video_default(64, 64).unwrap()).unwrap();
        let before = next_surface();
        let mut shown = std::collections::VecDeque::new();
        let mut decoded = 0;
        let mut most_made = 0;
        for unit in starts.windows(2) {
            let frame =
                EncodedVideoFrame::new(&stream[unit[0]..unit[1]], decoded, decoded == 0).unwrap();
            for picture in decoder.decode(&frame).unwrap() {
                decoded += 1;
                shown.push_back(picture);
                if decoded as usize == 2 * SHOWN {
                    most_made = next_surface() - before;
                    assert!(most_made > 2 * SHOWN, "a surface on screen was used again");
                }
                if decoded as usize > 2 * SHOWN {
                    shown.drain(..shown.len() - SHOWN);
                }
            }
        }
        assert!(decoded > 20);
        assert!(next_surface() - before <= most_made + 3);
    }

    #[test]
    fn frame_num_gap_uses_bounded_reference_recovery() {
        let reason = "Invalid frame_num: 66. Assuming unintentional loss of pictures";
        assert!(matches!(
            decode_error(DecodeError::ReferenceLost(reason.to_owned())),
            Error::ReferenceLost { subsystem: Subsystem::VaApi, reason: actual } if actual == reason
        ));
    }

    #[test]
    fn other_decode_errors_remain_backend_failures() {
        for error in [
            DecodeError::ParseFrameError("invalid slice".to_owned()),
            DecodeError::DecoderError(anyhow::anyhow!(
                "Invalid frame_num: 66. Assuming unintentional loss of pictures"
            )),
        ] {
            let reason = error.to_string();
            assert!(matches!(
                decode_error(error),
                Error::Backend { subsystem: Subsystem::VaApi, reason: actual } if actual == reason
            ));
        }
    }

    #[test]
    #[ignore = "requires the isolated VA-API mock driver harness"]
    fn mocked_driver_h264_probe_accepts_a_usable_device() {
        assert_eq!(VaApiDecoder::probe().unwrap(), "OpenNOW mock VA-API");
        assert!(VaApiDecoder::open(StreamFormat::video_default(1920, 1080).unwrap()).is_ok());
    }

    #[test]
    #[ignore = "requires the isolated VA-API mock driver harness"]
    fn mocked_driver_h264_probe_rejects_the_initial_context_without_panicking() {
        let error = VaApiDecoder::probe().unwrap_err();
        assert!(error.contains("initial H.264 decoder context"), "{error}");
        assert!(VaApiDecoder::open(StreamFormat::video_default(1920, 1080).unwrap()).is_err());
    }

    #[test]
    #[ignore = "requires the isolated VA-API mock driver harness"]
    fn mocked_driver_h264_decode_returns_each_picture_from_its_own_access_unit() {
        let stream = include_bytes!("../../tests/fixtures/software_decode_64x64.h264");
        let slices = (0..stream.len() - 4)
            .filter(|&at| stream[at..at + 3] == [0, 0, 1] && matches!(stream[at + 3] & 0x1f, 1 | 5))
            .collect::<Vec<_>>();
        let mut decoder = VaApiDecoder::open(StreamFormat::video_default(64, 64).unwrap()).unwrap();
        let mut start = 0;
        for (index, &slice) in slices.iter().enumerate() {
            let end = (slice + 3..stream.len() - 3)
                .find(|&at| stream[at..at + 3] == [0, 0, 1])
                .unwrap_or(stream.len());
            let pictures = decoder
                .decode(
                    &EncodedVideoFrame::new(
                        &stream[start..end],
                        index as u64,
                        stream[slice + 3] & 0x1f == 5,
                    )
                    .unwrap(),
                )
                .unwrap();
            let shown = pictures.iter().map(|picture| picture.timestamp_us);
            assert_eq!(shown.collect::<Vec<_>>(), [index as u64]);
            start = end;
        }
        assert!(decoder.flush().unwrap().is_empty());
    }

    #[test]
    #[ignore = "requires the isolated VA-API mock driver harness"]
    fn mocked_driver_h264_probe_constructor_still_requires_the_initial_context() {
        let display = Display::open_drm_display("/dev/dri/renderD128").unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                H264VaapiDecoder::new_vaapi(
                    display,
                    cros_codecs::decoder::BlockingMode::NonBlocking,
                )
            }))
            .is_err()
        );
    }
}
