package com.opencloudgaming.opennow.xbox.webrtc

/**
 * Pure-Kotlin SDP helper to prioritize H.264 payloads (for Amlogic hardware c2.amlogic.avc.decoder)
 * and inject a clean b=AS:<kbps> bandwidth cap while preserving CRLF line endings.
 */
object SdpMunger {

    fun preferH264AndSetBitrate(sdp: String, maxBitrateKbps: Int): String {
        val lines = sdp.split("\r\n", "\n").toMutableList()
        val mVideoIdx = lines.indexOfFirst { it.startsWith("m=video ") }
        if (mVideoIdx < 0) return sdp

        val nextMediaIdx = ((mVideoIdx + 1) until lines.size)
            .firstOrNull { lines[it].startsWith("m=") }
            ?: lines.size

        // Find H264 payload types in the video media section
        val h264Payloads = mutableListOf<String>()
        val h264Regex = Regex("^a=rtpmap:(\\d+) H264/", RegexOption.IGNORE_CASE)
        for (i in (mVideoIdx + 1) until nextMediaIdx) {
            val match = h264Regex.find(lines[i])
            if (match != null) {
                h264Payloads.add(match.groupValues[1])
            }
        }

        // Reorder m=video payload list so H264 payloads appear first
        if (h264Payloads.isNotEmpty()) {
            val parts = lines[mVideoIdx].split(" ")
            if (parts.size > 3) {
                val header = parts.take(3)
                val existing = parts.drop(3)
                val prioritized = h264Payloads.filter { it in existing }
                val rest = existing.filterNot { it in prioritized }
                lines[mVideoIdx] = (header + prioritized + rest).joinToString(" ")
            }
        }

        // Replace or insert b=AS:<maxBitrateKbps> right after c= line (or m=video line)
        if (maxBitrateKbps > 0) {
            val existingB = ((mVideoIdx + 1) until nextMediaIdx).firstOrNull { lines[it].startsWith("b=AS:") }
            if (existingB != null) {
                lines[existingB] = "b=AS:$maxBitrateKbps"
            } else {
                val cLineIdx = ((mVideoIdx + 1) until nextMediaIdx).firstOrNull { lines[it].startsWith("c=") }
                val insertAt = (cLineIdx ?: mVideoIdx) + 1
                lines.add(insertAt, "b=AS:$maxBitrateKbps")
            }
        }

        val joined = lines.filterIndexed { idx, line -> idx < lines.lastIndex || line.isNotEmpty() }
            .joinToString("\r\n")
        return "$joined\r\n"
    }
}
