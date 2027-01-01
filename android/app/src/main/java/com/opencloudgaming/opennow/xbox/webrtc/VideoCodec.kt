package com.opencloudgaming.opennow.xbox.webrtc

/** The video codec the negotiated answer actually carries, read back from its SDP. */
object VideoCodec {

    private val videoEncodings = setOf("H264", "H265", "HEVC", "AV1", "VP9", "VP8")

    /** `a=rtpmap:<payloadType> H264/90000` — the payload type is chosen by the server. */
    fun fromSdp(sdp: String): String {
        var encoding: String? = null
        for (raw in sdp.lineSequence()) {
            if (encoding != null) break
            val line = raw.trim()
            if (!line.startsWith("a=rtpmap:")) continue
            val parts = line.removePrefix("a=rtpmap:").split(' ', limit = 2)
            if (parts.size != 2) continue
            val name = parts[1].substringBefore('/').uppercase()
            if (name in videoEncodings) encoding = name
        }
        return when (encoding) {
            "H264" -> "H.264"
            "H265", "HEVC" -> "H.265"
            "AV1" -> "AV1"
            "VP9" -> "VP9"
            "VP8" -> "VP8"
            else -> ""
        }
    }
}
