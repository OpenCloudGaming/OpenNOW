//! Parses and decodes every stream on standard input with cros-codecs and prints what it did.
//! `../parity.blood` prints the same for the Blood port. A stream is a 32-bit little-endian length
//! and that many bytes.
use std::fmt::Write;
use std::io::{Cursor, Read};
use std::rc::Rc;
use std::sync::Arc;

use cros_codecs::codec::h264::dpb::{Dpb, DpbEntry};
use cros_codecs::codec::h264::parser::*;
use cros_codecs::codec::h264::picture::{Field, PictureData, Reference};
use cros_codecs::decoder::stateless::h264::{StatelessH264DecoderBackend, H264};
use cros_codecs::decoder::stateless::*;
use cros_codecs::decoder::{BlockingMode, DecodedHandle, DecoderEvent, StreamInfo};
use cros_codecs::libva::{Display, Surface};
use cros_codecs::video_frame::{ReadMapping, VideoFrame, WriteMapping};
use cros_codecs::{Fourcc, Resolution};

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
        vec![]
    }
    fn get_plane_pitch(&self) -> Vec<usize> {
        vec![]
    }
    fn map<'a>(&'a self) -> Result<Box<dyn ReadMapping<'a> + 'a>, String> {
        Err(String::new())
    }
    fn map_mut<'a>(&'a mut self) -> Result<Box<dyn WriteMapping<'a> + 'a>, String> {
        Err(String::new())
    }
    fn to_native_handle(&self, _: &Arc<Display>) -> Result<Self::NativeHandle, String> {
        Err(String::new())
    }
}

/// A picture is its number.
#[derive(Clone)]
struct Handle(u64);

impl DecodedHandle for Handle {
    type Frame = Frame;
    fn video_frame(&self) -> Arc<Frame> {
        Arc::new(Frame)
    }
    fn timestamp(&self) -> u64 {
        self.0
    }
    fn coded_resolution(&self) -> Resolution {
        Resolution::from((0, 0))
    }
    fn display_resolution(&self) -> Resolution {
        Resolution::from((0, 0))
    }
    fn is_ready(&self) -> bool {
        true
    }
    fn sync(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

thread_local!(static OUT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

macro_rules! say {
    ($($arg:tt)*) => { OUT.with(|out| writeln!(out.borrow_mut(), $($arg)*).unwrap()) };
}

fn join<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) -> String {
    items.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}

/// What the VA-API backend's `fill_va_h264_pic` derives from a picture.
fn describe(pic: &PictureData, picture: Option<u64>, merge: bool) -> String {
    let (index, reference) = match pic.reference() {
        Reference::LongTerm => (pic.long_term_frame_idx, 2),
        Reference::ShortTerm => (pic.frame_num, 1),
        Reference::None => (pic.frame_num, 0),
    };
    let other = if merge { pic.other_field() } else { None };
    let (shape, top, bottom) = match (pic.field, other) {
        (Field::Frame, _) => (0, pic.top_field_order_cnt, pic.bottom_field_order_cnt),
        (Field::Top, Some(other)) => (0, pic.top_field_order_cnt, other.borrow().bottom_field_order_cnt),
        (Field::Top, None) => (1, pic.top_field_order_cnt, 0),
        (Field::Bottom, Some(other)) => (0, other.borrow().top_field_order_cnt, pic.bottom_field_order_cnt),
        (Field::Bottom, None) => (2, 0, pic.bottom_field_order_cnt),
    };
    format!("{}:{index}:{reference}:{shape}:{top}:{bottom}", picture.unwrap_or(0))
}

fn describe_entry(entry: &DpbEntry<Handle>, merge: bool) -> String {
    describe(&entry.pic.borrow(), entry.reference.as_ref().map(|h| h.0), merge)
}

#[derive(Default)]
struct Backend {
    pictures: u64,
}

impl StatelessDecoderBackend for Backend {
    type Handle = Handle;
    fn stream_info(&self) -> Option<&StreamInfo> {
        None
    }
    fn reset_backend(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
}

impl StatelessDecoderBackendPicture<H264> for Backend {
    type Picture = Handle;
}

impl StatelessH264DecoderBackend for Backend {
    fn new_sequence(&mut self, sps: &Rc<Sps>) -> StatelessBackendResult<()> {
        say!("sequence {} {}x{}", sps.profile_idc, sps.width(), sps.height());
        Ok(())
    }
    fn new_picture(&mut self, timestamp: u64, _: &mut dyn FnMut() -> Option<Frame>) -> NewPictureResult<Handle> {
        self.pictures += 1;
        say!("new {} {timestamp}", self.pictures);
        Ok(Handle(self.pictures))
    }
    fn new_field_picture(&mut self, timestamp: u64, first: &Handle) -> NewPictureResult<Handle> {
        self.pictures += 1;
        say!("new {} {timestamp} into {}", self.pictures, first.0);
        Ok(Handle(self.pictures))
    }
    fn start_picture(
        &mut self,
        picture: &mut Handle,
        data: &PictureData,
        _: &Sps,
        pps: &Pps,
        dpb: &Dpb<Handle>,
        hdr: &SliceHeader,
    ) -> StatelessBackendResult<()> {
        let short = dpb.short_term_refs_iter().filter(|h| {
            let pic = h.pic.borrow();
            !pic.nonexisting && !pic.is_second_field()
        });
        let long = dpb.long_term_refs_iter().filter(|h| !h.pic.borrow().is_second_field());
        say!(
            "start {} pps {} field {} frame_num {} ref {} is {} refs {}",
            picture.0,
            pps.pic_parameter_set_id,
            hdr.field_pic_flag as u8,
            hdr.frame_num,
            (data.nal_ref_idc != 0) as u8,
            describe(data, Some(picture.0), false),
            join(short.chain(long).map(|entry| describe_entry(entry, true)))
        );
        Ok(())
    }
    fn decode_slice(
        &mut self,
        picture: &mut Handle,
        slice: &Slice,
        _: &Sps,
        _: &Pps,
        list0: &[&DpbEntry<Handle>],
        list1: &[&DpbEntry<Handle>],
    ) -> StatelessBackendResult<()> {
        say!(
            "slice {} {} bytes l0 {} l1 {}",
            picture.0,
            slice.nalu.size,
            join(list0.iter().map(|entry| describe_entry(entry, false))),
            join(list1.iter().map(|entry| describe_entry(entry, false)))
        );
        Ok(())
    }
    fn submit_picture(&mut self, picture: Handle) -> StatelessBackendResult<Handle> {
        say!("submit {}", picture.0);
        Ok(picture)
    }
}

fn hrd(present: bool, h: &HrdParams) -> String {
    if !present {
        return "-".into();
    }
    let buffers = (0..=h.cpb_cnt_minus1 as usize)
        .map(|i| format!("{}:{}:{}", h.bit_rate_value_minus1[i], h.cpb_size_value_minus1[i], h.cbr_flag[i] as u8));
    format!(
        "{}/{}/{}/{}/{}/{}/{}",
        h.bit_rate_scale,
        h.cpb_size_scale,
        join(buffers),
        h.initial_cpb_removal_delay_length_minus1,
        h.cpb_removal_delay_length_minus1,
        h.dpb_output_delay_length_minus1,
        h.time_offset_length
    )
}

fn lists(a: &[[u8; 16]; 6], b: &[[u8; 64]; 6]) -> String {
    format!("{} {}", join(a.iter().flatten()), join(b.iter().flatten()))
}

fn sps(s: &Sps) {
    let flags = [
        s.constraint_set0_flag,
        s.constraint_set1_flag,
        s.constraint_set2_flag,
        s.constraint_set3_flag,
        s.constraint_set4_flag,
        s.constraint_set5_flag,
        s.separate_colour_plane_flag,
        s.qpprime_y_zero_transform_bypass_flag,
        s.seq_scaling_matrix_present_flag,
        s.delta_pic_order_always_zero_flag,
        s.gaps_in_frame_num_value_allowed_flag,
        s.frame_mbs_only_flag,
        s.mb_adaptive_frame_field_flag,
        s.direct_8x8_inference_flag,
        s.frame_cropping_flag,
        s.vui_parameters_present_flag,
    ];
    let numbers = [
        s.seq_parameter_set_id as i64,
        s.profile_idc as i64,
        s.level_idc as i64,
        s.chroma_format_idc as i64,
        s.bit_depth_luma_minus8 as i64,
        s.bit_depth_chroma_minus8 as i64,
        s.log2_max_frame_num_minus4 as i64,
        s.pic_order_cnt_type as i64,
        s.log2_max_pic_order_cnt_lsb_minus4 as i64,
        s.offset_for_non_ref_pic as i64,
        s.offset_for_top_to_bottom_field as i64,
        s.expected_delta_per_pic_order_cnt_cycle as i64,
        s.max_num_ref_frames as i64,
        s.pic_width_in_mbs_minus1 as i64,
        s.pic_height_in_map_units_minus1 as i64,
        s.frame_crop_left_offset as i64,
        s.frame_crop_right_offset as i64,
        s.frame_crop_top_offset as i64,
        s.frame_crop_bottom_offset as i64,
    ];
    let offsets = &s.offset_for_ref_frame[..s.num_ref_frames_in_pic_order_cnt_cycle as usize];
    let visible = s.visible_rectangle();
    // The size `VaapiBackend::new_sequence` reports.
    let shown = (visible.max.x.wrapping_sub(visible.min.x), visible.max.y.wrapping_sub(visible.min.y));
    say!(
        "sps {} {} {} {} shows {}x{} dpb {} reorder {}",
        join(flags.map(u8::from)),
        join(numbers),
        join(offsets),
        lists(&s.scaling_lists_4x4, &s.scaling_lists_8x8),
        shown.0,
        shown.1,
        s.max_dpb_frames(),
        s.max_num_order_frames()
    );
    if !s.vui_parameters_present_flag {
        return;
    }
    let v = &s.vui_parameters;
    let flags = [
        v.aspect_ratio_info_present_flag,
        v.overscan_info_present_flag,
        v.overscan_appropriate_flag,
        v.video_signal_type_present_flag,
        v.video_full_range_flag,
        v.colour_description_present_flag,
        v.chroma_loc_info_present_flag,
        v.timing_info_present_flag,
        v.fixed_frame_rate_flag,
        v.low_delay_hrd_flag,
        v.pic_struct_present_flag,
        v.bitstream_restriction_flag,
        v.motion_vectors_over_pic_boundaries_flag,
    ];
    let numbers = [
        v.aspect_ratio_idc as u32,
        v.sar_width as u32,
        v.sar_height as u32,
        v.video_format as u32,
        v.colour_primaries as u32,
        v.transfer_characteristics as u32,
        v.matrix_coefficients as u32,
        v.chroma_sample_loc_type_top_field as u32,
        v.chroma_sample_loc_type_bottom_field as u32,
        v.num_units_in_tick,
        v.time_scale,
        v.max_bytes_per_pic_denom,
        v.max_bits_per_mb_denom,
        v.log2_max_mv_length_horizontal,
        v.log2_max_mv_length_vertical,
        v.max_num_reorder_frames,
        v.max_dec_frame_buffering,
    ];
    say!(
        "vui {} {} {} {}",
        join(flags.map(u8::from)),
        join(numbers),
        hrd(v.nal_hrd_parameters_present_flag, &v.nal_hrd_parameters),
        hrd(v.vcl_hrd_parameters_present_flag, &v.vcl_hrd_parameters)
    );
}

fn pps(p: &Pps) {
    let flags = [
        p.entropy_coding_mode_flag,
        p.bottom_field_pic_order_in_frame_present_flag,
        p.weighted_pred_flag,
        p.deblocking_filter_control_present_flag,
        p.constrained_intra_pred_flag,
        p.redundant_pic_cnt_present_flag,
        p.transform_8x8_mode_flag,
        p.pic_scaling_matrix_present_flag,
    ];
    let numbers = [
        p.pic_parameter_set_id as i64,
        p.seq_parameter_set_id as i64,
        p.num_ref_idx_l0_default_active_minus1 as i64,
        p.num_ref_idx_l1_default_active_minus1 as i64,
        p.weighted_bipred_idc as i64,
        p.pic_init_qp_minus26 as i64,
        p.pic_init_qs_minus26 as i64,
        p.chroma_qp_index_offset as i64,
        p.second_chroma_qp_index_offset as i64,
    ];
    say!("pps {} {} {}", join(flags.map(u8::from)), join(numbers), lists(&p.scaling_lists_4x4, &p.scaling_lists_8x8));
}

fn modifications(list: &[RefPicListModification]) -> String {
    join(list.iter().map(|m| format!("{}:{}:{}", m.modification_of_pic_nums_idc, m.abs_diff_pic_num_minus1, m.long_term_pic_num)))
}

fn slice(h: &SliceHeader) {
    let flags = [
        h.field_pic_flag,
        h.bottom_field_flag,
        h.direct_spatial_mv_pred_flag,
        h.num_ref_idx_active_override_flag,
        h.ref_pic_list_modification_flag_l0,
        h.ref_pic_list_modification_flag_l1,
        h.sp_for_switch_flag,
        h.dec_ref_pic_marking.no_output_of_prior_pics_flag,
        h.dec_ref_pic_marking.long_term_reference_flag,
        h.dec_ref_pic_marking.adaptive_ref_pic_marking_mode_flag,
    ];
    let numbers = [
        h.first_mb_in_slice as i64,
        h.slice_type as i64,
        h.pic_parameter_set_id as i64,
        h.colour_plane_id as i64,
        h.frame_num as i64,
        h.idr_pic_id as i64,
        h.pic_order_cnt_lsb as i64,
        h.delta_pic_order_cnt_bottom as i64,
        h.delta_pic_order_cnt[0] as i64,
        h.delta_pic_order_cnt[1] as i64,
        h.redundant_pic_cnt as i64,
        h.num_ref_idx_l0_active_minus1 as i64,
        h.num_ref_idx_l1_active_minus1 as i64,
        h.cabac_init_idc as i64,
        h.slice_qp_delta as i64,
        h.slice_qs_delta as i64,
        h.disable_deblocking_filter_idc as i64,
        h.slice_alpha_c0_offset_div2 as i64,
        h.slice_beta_offset_div2 as i64,
        h.max_pic_num as i64,
        h.header_bit_size as i64,
    ];
    let marking = h.dec_ref_pic_marking.inner.iter().map(|m| {
        format!(
            "{}:{}:{}:{}:{}",
            m.memory_management_control_operation,
            m.difference_of_pic_nums_minus1,
            m.long_term_pic_num,
            m.long_term_frame_idx,
            m.max_long_term_frame_idx.to_value_plus1()
        )
    });
    let w = &h.pred_weight_table;
    say!(
        "header {} {} [{}] [{}] [{}]",
        join(flags.map(u8::from)),
        join(numbers),
        modifications(&h.ref_pic_list_modification_l0),
        modifications(&h.ref_pic_list_modification_l1),
        join(marking)
    );
    say!(
        "weights {} {} {} {} {} {} {} {} {} {}",
        w.luma_log2_weight_denom,
        w.chroma_log2_weight_denom,
        join(w.luma_weight_l0),
        join(w.luma_offset_l0),
        join(w.chroma_weight_l0.iter().flatten()),
        join(w.chroma_offset_l0.iter().flatten()),
        join(w.luma_weight_l1),
        join(w.luma_offset_l1),
        join(w.chroma_weight_l1.iter().flatten()),
        join(w.chroma_offset_l1.iter().flatten())
    );
}

fn parse(stream: &[u8]) {
    let mut parser = Parser::default();
    let mut cursor = Cursor::new(stream);
    loop {
        let nalu = match Nalu::next(&mut cursor) {
            Ok(nalu) => nalu,
            Err(error) => {
                say!("end {error}");
                return;
            }
        };
        say!("nalu NaluType.{:?} {} {} {}", nalu.header.type_, nalu.header.ref_idc, nalu.offset, nalu.size);
        let result = match nalu.header.type_ {
            NaluType::Sps => parser.parse_sps(&nalu).map(|x| sps(x)),
            NaluType::Pps => parser.parse_pps(&nalu).map(pps),
            NaluType::Slice | NaluType::SliceDpa | NaluType::SliceDpb | NaluType::SliceDpc | NaluType::SliceIdr => {
                parser.parse_slice_header(nalu).map(|x| slice(&x.header))
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            say!("refused {error}");
        }
    }
}

fn events(decoder: &mut StatelessDecoder<H264, Backend>) {
    while let Some(event) = decoder.next_event() {
        match event {
            DecoderEvent::FrameReady(handle) => say!("show {}", handle.0),
            DecoderEvent::FormatChanged => say!("format"),
        }
    }
}

/// Drives the decoder the way `VaApiDecoder::decode` does, up to its first error.
fn decode(stream: &[u8]) {
    let mut decoder = StatelessDecoder::<H264, _>::new(Backend::default(), BlockingMode::NonBlocking).unwrap();
    let mut at = 0;
    let mut retries = 0;
    while at < stream.len() {
        match decoder.decode(at as u64, &stream[at..], &mut || Some(Frame)) {
            Ok(taken) => {
                at += taken;
                retries = 0;
            }
            Err(DecodeError::CheckEvents) => {
                retries += 1;
                if retries > 16 {
                    say!("stuck");
                    return;
                }
            }
            Err(error) => {
                let kind = if matches!(error, DecodeError::ReferenceLost(_)) { "lost" } else { "failed" };
                say!("{kind} {error}");
                return;
            }
        }
        events(&mut decoder);
    }
    match decoder.flush() {
        Ok(()) => events(&mut decoder),
        Err(error) => say!("failed {error}"),
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut input = vec![];
    std::io::stdin().read_to_end(&mut input).unwrap();
    let mut rest = &input[..];
    while let [a, b, c, d, tail @ ..] = rest {
        let (stream, after) = tail.split_at(u32::from_le_bytes([*a, *b, *c, *d]) as usize);
        rest = after;
        say!("stream {}", stream.len());
        for (name, step) in [("parse", parse as fn(&[u8])), ("decode", decode)] {
            say!("{name}");
            if std::panic::catch_unwind(|| step(stream)).is_err() {
                say!("panic");
            }
        }
        OUT.with(|out| print!("{}", std::mem::take(&mut *out.borrow_mut())));
    }
}
