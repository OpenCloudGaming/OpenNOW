package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SdpToolsTest {
    @Test
    fun microphoneUsesTheDedicatedMidWhenItCanReceiveAudio() {
        val offer = """
            v=0
            a=group:BUNDLE 0 3 4
            m=audio 9 UDP/TLS/RTP/SAVPF 111
            a=mid:0
            a=sendrecv
            m=audio 0 UDP/TLS/RTP/SAVPF 111
            a=mid:3
            a=bundle-only
            a=recvonly
            m=audio 9 UDP/TLS/RTP/SAVPF 111
            a=mid:4
            a=recvonly
        """.trimIndent()

        assertEquals("3", SdpTools.microphoneUplinkMid(offer.replace("\n", "\r\n")))
        assertEquals("4", SdpTools.microphoneUplinkMid(offer.replace("a=bundle-only\n", "")))
    }

    @Test
    fun microphoneSkipsDownlinkAudioAndUsesTheOfferedUplink() {
        val offer = """
            v=0
            a=sendonly
            m=audio 9 UDP/TLS/RTP/SAVPF 111
            a=mid:3
            m=video 9 UDP/TLS/RTP/SAVPF 99
            a=mid:1
            a=recvonly
            m=audio 9 UDP/TLS/RTP/SAVPF 111
            a=mid:voice
            a=recvonly
        """.trimIndent()

        assertEquals("voice", SdpTools.microphoneUplinkMid(offer))
        assertNull(SdpTools.microphoneUplinkMid(offer.replace("a=mid:voice\na=recvonly", "a=mid:voice\na=inactive")))
    }

    @Test
    fun codecSelectionPreservesOfferedFlexfecAndMatchingRetransmissionForEveryCodec() {
        for ((codec, payload) in listOf(VideoCodec.H264 to 99, VideoCodec.H265 to 103, VideoCodec.AV1 to 96)) {
            for (lineEnding in listOf("\n", "\r\n")) {
                val audio = "m=audio 47998 UDP/TLS/RTP/SAVPF 111${lineEnding}a=rtpmap:111 opus/48000/2"
                val application = "m=application 47998 UDP/DTLS/SCTP webrtc-datachannel"
                val offer = listOf(
                    audio,
                    "m=video 47998 UDP/TLS/RTP/SAVPF 99 100 103 104 96 97 98",
                    "a=rtpmap:99 H264/90000",
                    "a=rtpmap:100 rtx/90000",
                    "a=fmtp:100 apt=99",
                    "a=rtpmap:103 H265/90000",
                    "a=fmtp:103 profile-id=1;level-id=153;tier-flag=0",
                    "a=rtpmap:104 rtx/90000",
                    "a=fmtp:104 apt=103",
                    "a=rtpmap:96 AV1/90000",
                    "a=rtpmap:97 rtx/90000",
                    "a=fmtp:97 apt=96",
                    "a=rtpmap:98 flexfec-03/90000",
                    "a=fmtp:98 repair-window=10000000",
                    "a=rtcp-fb:98 transport-cc",
                    "a=rtcp-fb:* nack",
                    "a=ssrc-group:FEC-FR 1234 5678",
                    "a=ssrc:1234 cname:video",
                    "a=ssrc:5678 cname:video",
                    application,
                ).joinToString(lineEnding)

                val filtered = SdpTools.preferCodec(offer, codec)
                val lines = filtered.split(lineEnding)
                assertTrue(lines.contains("m=video 47998 UDP/TLS/RTP/SAVPF $payload ${payload + 1} 98"))
                assertTrue(lines.contains("a=fmtp:${payload + 1} apt=$payload"))
                assertTrue(lines.contains("a=rtpmap:98 flexfec-03/90000"))
                assertTrue(lines.contains("a=fmtp:98 repair-window=10000000"))
                assertTrue(lines.contains("a=rtcp-fb:98 transport-cc"))
                assertTrue(lines.contains("a=rtcp-fb:* nack"))
                assertTrue(lines.contains("a=ssrc-group:FEC-FR 1234 5678"))
                assertTrue(lines.contains("a=ssrc:5678 cname:video"))
                assertTrue(filtered.startsWith(audio + lineEnding))
                assertTrue(filtered.endsWith(application))
                for (other in listOf(99, 103, 96).filter { it != payload }) {
                    assertFalse(filtered.contains("a=rtpmap:$other "))
                    assertFalse(filtered.contains("a=rtpmap:${other + 1} "))
                    assertFalse(filtered.contains("a=fmtp:${other + 1} "))
                }
                assertEquals(filtered, SdpTools.preferCodec(filtered, codec))
            }
        }
    }

    @Test
    fun partiallyReliableGamepadMaskDefaultsToAllControllerSlots() {
        assertEquals(0x0f, SdpTools.parsePartiallyReliableGamepadMask("v=0\n"))
    }

    @Test
    fun partiallyReliableGamepadMaskParsesDecimalAndHexAttributes() {
        assertEquals(
            0x03,
            SdpTools.parsePartiallyReliableGamepadMask("a=ri.enablePartiallyReliableTransferGamepad:3\n"),
        )
        assertEquals(
            0x0f,
            SdpTools.parsePartiallyReliableGamepadMask("a=ri.enablePartiallyReliableTransferGamepad:0x0f\n"),
        )
    }

    @Test
    fun nvstGamepadTransportUsesTheMaskAdvertisedByTheNativeSdp() {
        assertEquals(
            PARTIALLY_RELIABLE_GAMEPAD_MASK_ALL,
            effectivePartiallyReliableGamepadMask(
                webRtcNegotiatedMask = 0,
                nvstTransportActive = true,
            ),
        )
        assertEquals(
            0x03,
            effectivePartiallyReliableGamepadMask(
                webRtcNegotiatedMask = 0x03,
                nvstTransportActive = false,
            ),
        )
    }

    @Test
    fun prefersEightBitH265ProfileForNonHdrAndroidStream() {
        val munged = SdpTools.preferCodec(h265Offer(), StreamSettings(codec = VideoCodec.H265, colorQuality = ColorQuality.EightBit420))

        assertEquals("m=video 9 UDP/TLS/RTP/SAVPF 97 96", munged.lineSequence().first())
    }

    @Test
    fun prefersMain10H265ProfileForHdrAndroidStream() {
        val munged = SdpTools.preferCodec(
            h265Offer(),
            StreamSettings(codec = VideoCodec.H265, colorQuality = ColorQuality.TenBit420, hdrEnabled = true),
        )

        assertEquals("m=video 9 UDP/TLS/RTP/SAVPF 96 97", munged.lineSequence().first())
    }

    @Test
    fun rewritesH265TierFlagAndClampsLevelByProfile() {
        val offer = """
            m=video 9 UDP/TLS/RTP/SAVPF 96 97
            a=rtpmap:96 H265/90000
            a=fmtp:96 profile-id=1;tier-flag=1;level-id=186
            a=rtpmap:97 H265/90000
            a=fmtp:97 profile-id=2;tier-flag=1;level-id=255
        """.trimIndent()

        val tier = SdpTools.rewriteH265TierFlag(offer, 0)
        val level = SdpTools.rewriteH265LevelIdByProfile(tier.sdp, mapOf(1 to 153, 2 to 186))

        assertEquals(2, tier.replacements)
        assertEquals(2, level.replacements)
        assertTrue(level.sdp.contains("a=fmtp:96 profile-id=1;tier-flag=0;level-id=153"))
        assertTrue(level.sdp.contains("a=fmtp:97 profile-id=2;tier-flag=0;level-id=186"))
    }

    @Test
    fun detectsNegotiatedVideoCodecInLocalAnswer() {
        val answer = """
            m=audio 9 UDP/TLS/RTP/SAVPF 111
            a=rtpmap:111 opus/48000/2
            m=video 9 UDP/TLS/RTP/SAVPF 96
            a=rtpmap:96 HEVC/90000
        """.trimIndent()

        assertTrue(SdpTools.negotiatesCodec(answer, VideoCodec.H265))
        assertFalse(SdpTools.negotiatesCodec(answer, VideoCodec.AV1))
    }

    @Test
    fun fixesPlaceholderCandidatesWithSignalingEndpointWhenMediaEndpointIsMissing() {
        val offer = """
            v=0
            c=IN IP4 0.0.0.0
            m=video 47998 UDP/TLS/RTP/SAVPF 96
            a=candidate:1 1 udp 2122260223 0.0.0.0 47998 typ host generation 0
            a=rtpmap:96 H264/90000
        """.trimIndent()

        val fixed = SdpTools.fixServerIp(
            offer,
            serverIp = "66-22-131-132.cloudmatchbeta.nvidiagrid.net",
        )

        assertTrue(fixed.contains("c=IN IP4 66.22.131.132"))
        assertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 66.22.131.132 47998 typ host generation 0"))
    }

    @Test
    fun fixesPlaceholderCandidatesWithCloudMatchMediaEndpoint() {
        val offer = """
            v=0
            c=IN IP4 0.0.0.0
            m=video 47998 UDP/TLS/RTP/SAVPF 96
            a=candidate:1 1 udp 2122260223 0.0.0.0 47998 typ host generation 0
            a=rtpmap:96 H264/90000
        """.trimIndent()

        val fixed = SdpTools.fixServerEndpoint(
            offer,
            serverIp = "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaConnectionInfo = MediaConnectionInfo("183-78-14-231.yes.geforcenow.nvidiagrid.net", 19353),
        )

        assertTrue(fixed.contains("c=IN IP4 183.78.14.231"))
        assertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183.78.14.231 19353 typ host generation 0"))
    }

    @Test
    fun leavesPrivateCandidatesWithoutCloudMatchMediaEndpoint() {
        val offer = """
            v=0
            c=IN IP4 10.0.175.0
            m=video 47998 UDP/TLS/RTP/SAVPF 96
            a=candidate:1 1 udp 2122260223 10.0.175.0 47998 typ host generation 0
            a=rtpmap:96 H264/90000
        """.trimIndent()

        val fixed = SdpTools.fixServerIp(
            offer,
            serverIp = "183-78-14-231.yes.geforcenow.nvidiagrid.net",
        )

        assertEquals(offer, fixed)
    }

    @Test
    fun fixesPrivateCandidatesWithCloudMatchMediaEndpoint() {
        val offer = """
            v=0
            c=IN IP4 10.0.175.0
            m=video 47998 UDP/TLS/RTP/SAVPF 96
            a=candidate:1 1 udp 2122260223 10.0.175.0 47998 typ host generation 0
            a=rtpmap:96 H264/90000
        """.trimIndent()

        val fixed = SdpTools.fixServerEndpoint(
            offer,
            serverIp = "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaConnectionInfo = MediaConnectionInfo("183.78.14.231", 14317),
        )

        assertTrue(fixed.contains("c=IN IP4 183.78.14.231"))
        assertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183.78.14.231 14317 typ host generation 0"))
    }

    @Test
    fun leavesResolvedCandidatesOnTheirAdvertisedEndpoint() {
        val offer = """
            v=0
            c=IN IP4 203.0.113.10
            m=video 47998 UDP/TLS/RTP/SAVPF 96
            a=candidate:1 1 udp 2122260223 203.0.113.10 47998 typ host generation 0
            a=rtpmap:96 H264/90000
        """.trimIndent()

        val fixed = SdpTools.fixServerEndpoint(
            offer,
            serverIp = "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaConnectionInfo = MediaConnectionInfo("183-78-14-231.yes.geforcenow.nvidiagrid.net", 19353),
        )

        assertEquals(offer, fixed)
    }

    @Test
    fun nvstSdpUsesConfiguredResolutionViewport() {
        val nvst = SdpTools.buildNvstSdp(
            offerSdp = "a=ri.partialReliableThresholdMs:42",
            settings = StreamSettings(resolution = "1680x720", aspectRatio = "21:9", codec = VideoCodec.H265),
            localAnswer = """
                a=ice-ufrag:testUfrag
                a=ice-pwd:testPassword
                a=fingerprint:sha-256 11:22:33
            """.trimIndent(),
        )

        assertTrue(nvst.contains("a=video.clientViewportWd:1680"))
        assertTrue(nvst.contains("a=video.clientViewportHt:720"))
        assertTrue(nvst.contains("a=vqos.dynamicStreamingMode:0"))
        assertTrue(nvst.contains("a=vqos.drc.enable:0"))
        assertTrue(nvst.contains("a=vqos.dfc.adjustResAndFps:0"))
        assertTrue(nvst.contains("a=vqos.adjustStreamingFpsDuringOutOfFocus:0"))
        assertFalse(nvst.contains("a=vqos.adjustStreamingFpsDuringOutOfFocus:1"))
        assertTrue(nvst.contains("a=vqos.resControl.cpmRtc.enable:0"))
        assertTrue(nvst.contains("a=vqos.resControl.cpmRtc.minResolutionPercent:100"))
        assertTrue(nvst.contains("a=vqos.resControl.cpmRtc.resolutionChangeHoldonMs:999999"))
        assertTrue(nvst.contains("a=vqos.grc.enable:0"))
        assertTrue(nvst.contains("a=video.scalingFeature1:0"))
        assertFalse(nvst.contains("a=video.clientViewportWd:1920"))
    }

    @Test
    fun experimentalDynamicAdjustmentChangesOnlyTheOptInAdaptationPolicy() {
        val settings = StreamSettings(
            resolution = "1680x720",
            aspectRatio = "21:9",
            fps = 60,
            maxBitrateMbps = 35,
            experimentalDynamicNetworkAdjustment = true,
            experimentalDynamicMinimumBitrateMbps = 2,
        )
        val sdp = SdpTools.buildNvstSdp("", settings, "")

        assertTrue(sdp.contains("a=vqos.dynamicStreamingMode:1"))
        assertTrue(sdp.contains("a=vqos.drc.enable:1"))
        assertTrue(sdp.contains("a=vqos.dfc.enable:0"))
        assertFalse(sdp.contains("a=vqos.resControl.cpmRtc.minResolutionPercent:100"))
        assertFalse(sdp.contains("a=vqos.resControl.cpmRtc.resolutionChangeHoldonMs:999999"))
        assertTrue(sdp.contains("a=video.clientViewportWd:1680"))
        assertTrue(sdp.contains("a=video.clientViewportHt:720"))
        assertTrue(sdp.contains("a=video.maxFPS:60"))
        assertTrue(sdp.contains("a=vqos.bw.maximumBitrateKbps:35000"))
        assertTrue(sdp.contains("a=vqos.bw.minimumBitrateKbps:2000"))
    }

    @Test
    fun nvstSdpHonorsConfiguredBitrateBelowTheRecommendedFiveMbpsFloor() {
        val nvst = buildNvstSdp(StreamSettings(maxBitrateMbps = 1))

        assertTrue(nvst.contains("a=video.initialBitrateKbps:1000"))
        assertTrue(nvst.contains("a=video.initialPeakBitrateKbps:1000"))
        assertTrue(nvst.contains("a=vqos.bw.maximumBitrateKbps:1000"))
        assertTrue(nvst.contains("a=vqos.bw.minimumBitrateKbps:1000"))
        assertTrue(nvst.contains("a=vqos.bw.peakBitrateKbps:1000"))
        assertTrue(nvst.contains("a=vqos.bw.serverPeakBitrateKbps:1000"))
    }

    @Test
    fun everyBitrateCeilingHasTheNormalFloorAndABoundedStartupRate() {
        for (mbps in 1..200) {
            val range = StreamNetworkAdaptation.bitrateRange(mbps)
            assertEquals(mbps * 1000, range.maximumKbps)
            assertEquals(minOf(5_000, range.maximumKbps), range.minimumKbps)
            assertTrue("$mbps Mbps startup out of bounds", range.initialKbps in range.minimumKbps..range.maximumKbps)
        }
        assertEquals(1000, StreamNetworkAdaptation.bitrateRange(Int.MIN_VALUE).maximumKbps)
        assertEquals(200000, StreamNetworkAdaptation.bitrateRange(Int.MAX_VALUE).maximumKbps)
    }

    @Test
    fun customDynamicBitrateFloorCannotExceedTheSelectedCeiling() {
        val settings = StreamSettings(
            maxBitrateMbps = 3,
            experimentalDynamicNetworkAdjustment = true,
            experimentalDynamicMinimumBitrateMbps = 20,
        )
        val range = StreamNetworkAdaptation.bitrateRange(settings)
        assertEquals(3000, range.minimumKbps)
        assertEquals(3000, range.initialKbps)
        assertEquals(3000, range.maximumKbps)
        assertEquals(StreamNetworkAdaptation.bitrateRange(3), StreamNetworkAdaptation.bitrateRange(settings.copy(experimentalDynamicNetworkAdjustment = false)))
    }

    @Test
    fun fourMbpsProfileStartsAndStaysAtTheSelectedRate() {
        val range = StreamNetworkAdaptation.bitrateRange(4)

        assertEquals(4_000, range.minimumKbps)
        assertEquals(4_000, range.initialKbps)
        assertEquals(4_000, range.maximumKbps)
    }

    @Test
    fun tenMbpsRecommendedProfileKeepsItsCeilingAndCanBackOffToFive() {
        val range = StreamNetworkAdaptation.bitrateRange(10)

        assertEquals(5_000, range.minimumKbps)
        assertEquals(5_000, range.initialKbps)
        assertEquals(10_000, range.maximumKbps)
    }

    @Test
    fun affectedReportProfilesUseTheRestoredBitrateFloor() {
        val threeMbps = StreamNetworkAdaptation.bitrateRange(3)
        assertEquals(3_000, threeMbps.minimumKbps)
        assertEquals(3_000, threeMbps.initialKbps)
        assertEquals(3_000, threeMbps.maximumKbps)

        val fiveMbps = StreamNetworkAdaptation.bitrateRange(5)
        assertEquals(5_000, fiveMbps.minimumKbps)
        assertEquals(5_000, fiveMbps.initialKbps)
        assertEquals(5_000, fiveMbps.maximumKbps)

        val sevenMbps = StreamNetworkAdaptation.bitrateRange(7)
        assertEquals(5_000, sevenMbps.minimumKbps)
        assertEquals(5_000, sevenMbps.initialKbps)
        assertEquals(7_000, sevenMbps.maximumKbps)
    }

    @Test
    fun threeMbpsReportProfileKeepsItsExplicitCeiling() {
        val settings = StreamSettings(resolution = "1280x720", fps = 30, maxBitrateMbps = 3)
        val nvst = buildNvstSdp(settings)
        assertTrue(nvst.lineSequence().contains("a=vqos.bw.minimumBitrateKbps:3000"))
        assertTrue(nvst.lineSequence().contains("a=vqos.bw.maximumBitrateKbps:3000"))
        assertTrue(nvst.lineSequence().contains("a=video.maxFPS:30"))
        assertEquals(3, settings.maxBitrateMbps)
        assertEquals("1280x720", settings.resolution)
    }

    @Test
    fun nvstSdpAllowsHigherBitrateProfilesToBackOffDuringCongestion() {
        val nvst = buildNvstSdp(StreamSettings(maxBitrateMbps = 18))

        assertTrue(nvst.contains("a=vqos.bw.maximumBitrateKbps:18000"))
        assertTrue(nvst.contains("a=vqos.bw.minimumBitrateKbps:5000"))
    }

    @Test
    fun everyResolutionCodecAndSupportedFpsKeepsTheRequestedProfileStable() {
        val modes = STREAM_RESOLUTION_OPTIONS.map { option ->
            Triple(option.value, option.aspectRatio, parseResolutionPixels(option.value))
        }

        for ((resolution, aspectRatio, pixels) in modes) {
            for (codec in VideoCodec.entries) {
                for (fps in listOf(30, 60, 90, 120, 240, 360)) {
                    val settings = StreamSettings(
                        resolution = resolution,
                        aspectRatio = aspectRatio,
                        fps = fps,
                        codec = codec,
                        colorQuality = if (codec == VideoCodec.H264) ColorQuality.EightBit420 else ColorQuality.TenBit420,
                    )
                    val preferred = SdpTools.preferCodec(allCodecOffer(), settings)
                    val nvst = SdpTools.buildNvstSdp(
                        offerSdp = preferred,
                        settings = settings,
                        localAnswer = """
                            a=ice-ufrag:testUfrag
                            a=ice-pwd:testPassword
                            a=fingerprint:sha-256 11:22:33
                        """.trimIndent(),
                    )

                    val case = "$resolution $codec ${fps}fps"
                    assertTrue("$case was not preferred", SdpTools.negotiatesCodec(preferred, codec))
                    assertTrue("$case width missing", nvst.contains("a=video.clientViewportWd:${pixels.first}"))
                    assertTrue("$case height missing", nvst.contains("a=video.clientViewportHt:${pixels.second}"))
                    assertTrue("$case fps missing", nvst.contains("a=video.maxFPS:$fps"))
                    assertTrue("$case must disable dynamic streaming", nvst.contains("a=vqos.dynamicStreamingMode:0"))
                    assertTrue("$case must keep resolution fixed", nvst.contains("a=vqos.drc.enable:0"))
                    assertTrue("$case must not reduce FPS", nvst.contains("a=vqos.dfc.enable:0"))
                    if (fps > 60) {
                        assertTrue("$case FPS estimate missing", nvst.contains("a=vqos.maxStreamFpsEstimate:$fps"))
                    }
                    assertTrue("$case scaling must remain disabled", nvst.contains("a=video.scalingFeature1:0"))
                    assertFalse("$case must not enable scaling", nvst.contains("a=video.scalingFeature1:1"))
                }
            }
        }
    }

    @Test
    fun nvstSdpDisablesHdrForSdrStream() {
        val nvst = buildNvstSdp(StreamSettings(hdrEnabled = false))

        assertTrue(nvst.contains("a=video.dx9EnableHdr:0"))
        assertFalse(nvst.contains("a=video.dx9EnableHdr:1"))
    }

    @Test
    fun nvstSdpEnablesTenBitBt2020ForHdr() {
        val nvst = buildNvstSdp(StreamSettings(codec = VideoCodec.H265, hdrEnabled = true))

        assertTrue(nvst.contains("a=video.dx9EnableHdr:1"))
        assertTrue(nvst.contains("a=video.dynamicRangeMode:1"))
        assertTrue(nvst.contains("a=video.encoderCscMode:5"))
        assertFalse(nvst.contains("a=video.dx9EnableHdr:0"))
        assertTrue(nvst.contains("a=video.bitDepth:10"))
    }

    @Test
    fun nvstSdpCarriesRequested360FpsEstimate() {
        val nvst = SdpTools.buildNvstSdp(
            offerSdp = "a=ri.partialReliableThresholdMs:42",
            settings = StreamSettings(resolution = "1920x1080", aspectRatio = "16:9", fps = 360, codec = VideoCodec.AV1),
            localAnswer = """
                a=ice-ufrag:testUfrag
                a=ice-pwd:testPassword
                a=fingerprint:sha-256 11:22:33
            """.trimIndent(),
        )

        assertTrue(nvst.contains("a=video.maxFPS:360"))
        assertTrue(nvst.contains("a=vqos.maxStreamFpsEstimate:360"))
        assertTrue(nvst.contains("a=video.framePacing.mode:2"))
        assertTrue(nvst.contains("a=video.framePacing.pid.minTargetFrameTimeUs:2638"))
        assertTrue(nvst.contains("a=packetPacing.version:3"))
        assertTrue(nvst.contains("a=packetPacing.enableAccurateSleep:1"))
        assertTrue(nvst.contains("a=video.videoSplitEncodeStripsPerFrame:3"))
    }

    @Test
    fun nvstSdpCarriesRequested120FpsEstimate() {
        val nvst = buildNvstSdp(StreamSettings(fps = 120, codec = VideoCodec.H265))

        assertTrue(nvst.contains("a=video.maxFPS:120"))
        assertTrue(nvst.contains("a=vqos.maxStreamFpsEstimate:120"))
    }

    @Test
    fun nvstSdpUsesWideSplitEncodeFor1440p240Av1Only() {
        val av1 = buildNvstSdp(
            StreamSettings(resolution = "2560x1440", aspectRatio = "16:9", fps = 240, codec = VideoCodec.AV1),
        )
        val h265 = buildNvstSdp(
            StreamSettings(resolution = "2560x1440", aspectRatio = "16:9", fps = 240, codec = VideoCodec.H265),
        )

        assertTrue(av1.contains("a=video.videoSplitEncodeStripsPerFrame:63"))
        assertTrue(h265.contains("a=video.videoSplitEncodeStripsPerFrame:3"))
        assertTrue(av1.contains("a=vqos.bllFec.enable:0"))
        assertTrue(h265.contains("a=vqos.bllFec.enable:0"))
    }

    @Test
    fun partiallyReliableAbsoluteMouseRequiresBothNegotiatedHidMasks() {
        val absoluteMouseMask = 1 shl InputEncoder.INPUT_MOUSE_ABS

        assertTrue(
            SdpTools.supportsPartiallyReliableHidInput(
                hidDeviceMask = absoluteMouseMask,
                partiallyReliableHidMask = absoluteMouseMask,
                inputType = InputEncoder.INPUT_MOUSE_ABS,
            ),
        )
        assertFalse(
            SdpTools.supportsPartiallyReliableHidInput(
                hidDeviceMask = absoluteMouseMask,
                partiallyReliableHidMask = 0,
                inputType = InputEncoder.INPUT_MOUSE_ABS,
            ),
        )
    }

    private fun buildNvstSdp(settings: StreamSettings): String =
        SdpTools.buildNvstSdp(
            offerSdp = "a=ri.partialReliableThresholdMs:42",
            settings = settings,
            localAnswer = """
                a=ice-ufrag:testUfrag
                a=ice-pwd:testPassword
                a=fingerprint:sha-256 11:22:33
            """.trimIndent(),
        )

    private fun h265Offer(): String =
        """
        m=video 9 UDP/TLS/RTP/SAVPF 96 97 98
        a=rtpmap:96 H265/90000
        a=fmtp:96 profile-id=2
        a=rtpmap:97 H265/90000
        a=fmtp:97 profile-id=1
        a=rtpmap:98 H264/90000
        """.trimIndent()

    private fun allCodecOffer(): String =
        """
        m=video 9 UDP/TLS/RTP/SAVPF 96 97 98 99 100 101
        a=rtpmap:96 H264/90000
        a=rtpmap:97 rtx/90000
        a=fmtp:97 apt=96
        a=rtpmap:98 H265/90000
        a=fmtp:98 profile-id=2;tier-flag=0;level-id=153
        a=rtpmap:99 rtx/90000
        a=fmtp:99 apt=98
        a=rtpmap:100 AV1/90000
        a=rtpmap:101 rtx/90000
        a=fmtp:101 apt=100
        """.trimIndent()
}
