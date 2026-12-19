package com.opencloudgaming.opennow.xbox.webrtc

import org.junit.Assert.assertEquals
import org.junit.Test

class VideoCodecTest {

    private val answer = """
        v=0
        m=video 9 UDP/TLS/RTP/SAVPF 127 96
        a=rtpmap:127 H264/90000
        a=fmtp:127 profile-level-id=42e01f
        m=audio 9 UDP/TLS/RTP/SAVPF 111
        a=rtpmap:111 opus/48000/2
    """.trimIndent()

    @Test
    fun readsTheNegotiatedVideoCodec() {
        assertEquals("H.264", VideoCodec.fromSdp(answer))
    }

    @Test
    fun mapsHevcAndLeavesAudioAlone() {
        assertEquals("H.265", VideoCodec.fromSdp("a=rtpmap:128 H265/90000"))
        assertEquals("", VideoCodec.fromSdp("a=rtpmap:111 opus/48000/2"))
    }
}
