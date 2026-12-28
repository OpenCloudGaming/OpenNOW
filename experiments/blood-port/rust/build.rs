//! Lifts the benchmarked items out of the shipping sources, so the Rust side of every comparison is
//! the code OpenNOW ships and not a copy that can drift.
//!
//! The sources are rustfmt-formatted: an item starts at column 0 and ends at the first column-0
//! `}` or, for one-line items and consts, at the first line ending in `;`.

use std::{env, fs, path::Path};

const NVST: &str = "../../../native/opennow-streamer/crates/opennow-streamer-transport/src/nvst.rs";
const NVST_LIB: &str = "../../../native/opennow-streamer/crates/opennow-streamer-transport/src/lib.rs";
const NVST_INVALIDATION: &str =
    "../../../native/opennow-streamer/crates/opennow-streamer-transport/src/nvst_invalidation.rs";
const GFN: &str = "../../../native/opennow-core/src/gfn.rs";
const CATALOG: &str = "../../../native/opennow-core/src/gfn/catalog.rs";
const CATALOG_ACTIONS: &str = "../../../native/opennow-core/src/gfn/catalog_actions.rs";

const NVST_ITEMS: &[&str] = &[
    "const RTP_FIXED_HEADER_LEN",
    "const NV_VIDEO_PACKET_LEN",
    "const NVST_FEC_RTP_HEADER_ALLOWANCE",
    "const MAX_NVST_VIDEO_PACKET_SIZE",
    "const MAX_PENDING_FEC_BLOCKS",
    "const MAX_REORDER_WINDOW",
    "const MJOLNIR_REORDER_DEQUEUE_TIMEOUT",
    "const FLAG_CONTAINS_PIC_DATA",
    "const FLAG_EOF",
    "const FLAG_SOF",
    "const STREAM_PACKET_INDEX_MASK",
    "const GS_VIDEO_EXTENSION_PROFILE",
    "const MAX_GS_FRAME_HEADER_BYTES",
    "const GS_SHORT_FRAME_HEADER_BYTES",
    "const GFN_EXTENDED_FRAME_HEADER_BYTES",
    "fn diagnostic_hex",
    "enum NvstVideoCodec",
    "enum NvstUnsupportedFeature",
    "struct EncodedVideoAccessUnit",
    "enum NvstDropReason",
    "enum RtpParseError",
    "enum NvstRecovery",
    "struct RtpHeader",
    "impl RtpHeader",
    "struct RtpPacket",
    "enum RtpPacketOrigin",
    "struct NvVideoPacket",
    "impl NvVideoPacket",
    "struct VideoAccessUnitAssembler",
    "struct GsFrameHeader",
    "impl GsFrameHeader",
    "const MAX_SENDER_EXTENSION_BYTES",
    "const MAX_ASSEMBLED_FRAME_PREFIX_BYTES",
    "struct AssembledVideoPayload",
    "fn assembled_video_payload",
    "impl VideoAccessUnitAssembler",
    "fn strip_trailing_access_unit_delimiter",
    "fn video_picture_payload",
    "fn video_access_unit_is_keyframe",
    "struct RtpReorderBuffer",
    "struct ReorderResult",
    "impl RtpReorderBuffer",
    "struct FecPacketLayout",
    "impl FecPacketLayout",
    "struct FecBlock",
    "fn gf256_multiply",
    "fn gf256_inverse",
    "fn gf256_axpy",
    "fn gf256_scale",
    "fn nvst_cauchy_coefficient",
    "fn reconstruct_nvst_cauchy_data",
    "impl FecBlock",
    "struct FecReorderBuffer",
    "impl FecReorderBuffer",
];

fn is_item_start(line: &str, item: &str) -> bool {
    let line = line
        .strip_prefix("pub(super) ")
        .or_else(|| line.strip_prefix("pub(crate) "))
        .or_else(|| line.strip_prefix("pub "))
        .unwrap_or(line);
    line.strip_prefix(item)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn extract(path: &str, items: &[&str]) -> String {
    println!("cargo::rerun-if-changed={path}");
    let source = fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let lines: Vec<&str> = source.lines().collect();
    let mut output = String::new();
    for item in items {
        let start = lines
            .iter()
            .position(|line| is_item_start(line, item))
            .unwrap_or_else(|| panic!("{path} no longer has `{item}` at column 0"));
        let mut first = start;
        while first > 0 && lines[first - 1].starts_with("#[") {
            first -= 1;
        }
        let ends_with_semicolon = item.starts_with("const ");
        let end = (start..lines.len())
            .find(|&index| {
                if ends_with_semicolon {
                    lines[index].ends_with(';') || lines[index].contains("; //")
                } else {
                    lines[index] == "}"
                }
            })
            .unwrap_or_else(|| panic!("{path}: `{item}` has no end"));
        for line in &lines[first..=end] {
            output.push_str(line);
            output.push('\n');
        }
        output.push('\n');
    }
    output
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var("OUT_DIR").unwrap();
    let write = |name: &str, text: String| fs::write(Path::new(&out).join(name), text).unwrap();

    let mut nvst = extract(NVST, NVST_ITEMS);
    if env::var_os("CARGO_FEATURE_SAME_SHAPE").is_none() {
        nvst += &extract(
            NVST,
            &["struct Gf256Tables", "fn gf256_tables", "fn find_annex_b_start_code"],
        );
    }
    nvst += &extract(NVST_LIB, &["struct SenderFrameTiming"]);
    nvst += &extract(NVST_INVALIDATION, &["enum NvstFrameType", "impl NvstFrameType"]);
    write("nvst_items.rs", nvst);

    write(
        "gfn_items.rs",
        extract(
            GFN,
            &[
                "fn gfn_feature_enabled",
                "fn image_values",
                "fn sized_artwork_url",
                "fn first_image",
                "fn string_array",
            ],
        ),
    );
    write("catalog_items.rs", extract(CATALOG, &["fn app_to_game", "fn complete_games"]));
    write("catalog_actions_items.rs", extract(CATALOG_ACTIONS, &["fn requires_paid_membership"]));
}
