package com.opencloudgaming.opennow

import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class NvstTransportTest {
    @Test fun nativeBitrateRampsOnlyForDynamicSessionsAndPreservesCustomFloor() {
        val session = SessionInfo("seat", 2, serverIp = "", signalingServer = "", signalingUrl = "")
        for (resolution in listOf("2560x1440", "3840x2160")) {
            for (custom in listOf(false, true)) {
                val settings = StreamSettings(resolution = resolution, maxBitrateMbps = 100,
                    experimentalNvst = true, experimentalDynamicNetworkAdjustment = custom,
                    experimentalDynamicMinimumBitrateMbps = 60)
                val context = OpenNowJson.parseToJsonElement(nvstSessionContext(session, settings)).jsonObject
                val policy = context.getValue("settings").jsonObject.getValue("networkAdaptation").jsonObject
                assertEquals(if (custom) 60_000 else 100_000, policy.getValue("initialBitrateKbps").jsonPrimitive.int)
                assertEquals(if (custom) 60_000 else 5_000, policy.getValue("minimumBitrateKbps").jsonPrimitive.int)
                assertEquals(if (custom) 1 else 0, policy.getValue("dynamicStreamingMode").jsonPrimitive.int)
                // WebRTC retains its independent startup ramp.
                if (!custom) assertEquals(25_000, StreamNetworkAdaptation.bitrateRange(settings).initialKbps)
            }
        }
        val ramp = StreamNetworkAdaptation.nvstBitrateRange(StreamSettings(maxBitrateMbps = 100,
            experimentalDynamicNetworkAdjustment = true, experimentalDynamicMinimumBitrateMbps = 2))
        assertEquals(StreamBitrateRange(2_000, 25_000, 100_000), ramp)
        val clamped = StreamNetworkAdaptation.nvstBitrateRange(StreamSettings(maxBitrateMbps = 3,
            experimentalDynamicNetworkAdjustment = true, experimentalDynamicMinimumBitrateMbps = 60))
        assertEquals(StreamBitrateRange(3_000, 3_000, 3_000), clamped)
    }
    @Test fun nvstHdrDoesNotRequestAiHdrConversion() {
        val settings = StreamSettings(experimentalNvst = true, codec = VideoCodec.H265,
            colorQuality = ColorQuality.TenBit420, hdrEnabled = true)
        val request = buildMinimalClaimRequestBody("123", "device", settings)["sessionRequestData"]!!.jsonObject
        assertEquals(1, request.getValue("sdrHdrMode").jsonPrimitive.int)
        assertEquals(10, request.getValue("requestedStreamingFeatures").jsonObject.getValue("bitDepth").jsonPrimitive.int)
        assertFalse(request["requestedStreamingFeatures"]!!.jsonObject["trueHdr"]!!.jsonPrimitive.boolean)
    }

    @Test fun endpointSelectionUsesSessionOrderAndIpBeforeResourceAndIgnoresMedia() {
        val connections = OpenNowJson.parseToJsonElement("""[
          {"usage":15,"appLevelProtocol":6,"resourcePath":"rtsps://media.example:322"},
          {"usage":14,"appLevelProtocol":6,"ip":"seat.partner.example","resourcePath":"rtsps://stale.example:322","port":48322},
          {"usage":14,"appLevelProtocol":6,"ip":"","resourcePath":"rtsps://seat.partner.example:322","port":0},
          {"usage":16,"ip":"backup.partner.example","port":0},
          {"usage":14,"appLevelProtocol":4,"ip":"webrtc.example","port":443},
          {"usage":16,"resourcePath":"rtsps://user:password@invalid.example:322"},
          {"usage":16,"resourcePath":"/nvst/"}
        ]""").jsonArray
        assertEquals(listOf("rtsps://seat.partner.example:48322", "rtsps://seat.partner.example:322",
            "rtsps://backup.partner.example:322"), nvstRtspEndpoints(connections))
    }

    @Test fun networkMetricsKeepMeasuredRttIndependentOfVideoArrival() {
        assertEquals(NvstNetworkMetrics(null, null, 23), parseNvstNetworkMetrics(",,22.6"))
        assertEquals(NvstNetworkMetrics(0.4, 0.0, 15), parseNvstNetworkMetrics("0.4,0,15.2"))
        assertEquals(NvstNetworkMetrics(0.4, 0.0, null), parseNvstNetworkMetrics("0.4,0,"))
        assertEquals(NvstNetworkMetrics(null, null, null), parseNvstNetworkMetrics("NaN,101,Infinity"))
        assertEquals(NvstNetworkMetrics(null, null, null), parseNvstNetworkMetrics("-1,-1,-1"))
        assertEquals(NvstNetworkMetrics(0.4, 0.0, 3407, 12), parseNvstNetworkMetrics("0.4,0,3407,12"))
        assertEquals(NvstNetworkMetrics(null, null, 23), parseNvstNetworkMetrics(",,23,-1"))
    }

    @Test fun partnerNegotiationIsOptedInOnlyByNamedAllianceProviderContext() {
        val session = SessionInfo("seat", 2, serverIp = "203.0.113.10",
            signalingServer = "seat.example:443", signalingUrl = "wss://seat.example/nvst/")
        for (base in listOf(null, "", "https://prod.cloudmatchbeta.nvidiagrid.net",
            "https://np-sjc-01.cloudmatch.nvidiagrid.net", "https://203.0.113.10", "https://[2001:db8::10]")) {
            val context = OpenNowJson.parseToJsonElement(nvstSessionContext(session.copy(streamingBaseUrl = base), StreamSettings())).jsonObject
            assertNull(context.getValue("session").jsonObject["alliancePartner"])
        }
        val settings = StreamSettings(experimentalNvst = false)
        val context = OpenNowJson.parseToJsonElement(nvstSessionContext(
            session.copy(streamingBaseUrl = "https://my-yes.yes.geforcenow.nvidiagrid.net"), settings)).jsonObject
        assertEquals("true", context.getValue("session").jsonObject.getValue("alliancePartner").jsonPrimitive.content)
        assertFalse(settings.experimentalNvst)
    }

    @Test fun everyCloudMatchMappingReachesNativeWithItsProtocol() {
        // The connection list of a YES seat: native needs the UDP control port, not only VIDEO and BUNDLE.
        val payload = OpenNowJson.parseToJsonElement("""{"connectionInfo":[
            {"usage":14,"protocol":1,"ip":"203.0.113.2","port":322,"resourcePath":"rtsps://seat.yes.example:322"},
            {"usage":2,"protocol":2,"ip":"203.0.113.2","port":13897},
            {"usage":17,"protocol":2,"ip":"203.0.113.2","port":11231},
            {"usage":1,"protocol":1,"ip":"203.0.113.2","port":13900},
            {"usage":1,"protocol":2,"ip":"203.0.113.2","port":13944},
            {"usage":3,"protocol":2,"ip":"203.0.113.2","port":0}
        ]}""").jsonObject
        val route = resolveGfnSessionConnections(payload)!!
        val base = "https://my-yes.yes.geforcenow.nvidiagrid.net/"
        val session = SessionInfo("seat", 2, serverIp = route.serverIp,
            signalingServer = route.signalingServer, signalingUrl = route.signalingUrl,
            bundleConnectionInfo = route.bundleConnectionInfo, streamingBaseUrl = base,
            nvstConnections = myYesNvstConnections(base, payload))
        for (other in listOf("https://prod.yes.geforcenow.nvidiagrid.net", "https://prod.cloudmatch.nvidiagrid.net",
            "https://other.partner.example", "https://203.0.113.2", base.dropLast(1) + ".example")) {
            assertTrue(myYesNvstConnections(other, payload).isEmpty())
            val legacy = OpenNowJson.parseToJsonElement(nvstSessionContext(
                session.copy(streamingBaseUrl = other), StreamSettings())).jsonObject.getValue("session").jsonObject
            assertNull(legacy["myYes"])
            assertEquals(17, legacy.getValue("connectionInfo").jsonArray.single().jsonObject.getValue("usage").jsonPrimitive.int)
        }
        assertTrue(OpenNowJson.parseToJsonElement(nvstSessionContext(session, StreamSettings())).jsonObject
            .getValue("session").jsonObject.getValue("myYes").jsonPrimitive.boolean)
        val sent = OpenNowJson.parseToJsonElement(nvstSessionContext(session, StreamSettings())).jsonObject
            .getValue("session").jsonObject.getValue("connectionInfo").jsonArray.map {
                Triple(it.jsonObject.getValue("usage").jsonPrimitive.int,
                    it.jsonObject.getValue("protocol").jsonPrimitive.int,
                    it.jsonObject.getValue("port").jsonPrimitive.int)
            }
        assertEquals(listOf(Triple(14, 1, 322), Triple(2, 2, 13897), Triple(17, 2, 11231),
            Triple(1, 1, 13900), Triple(1, 2, 13944)), sent)
    }

    @Test fun newAndLegacyProfilesDefaultOff() {
        for (raw in listOf(null, "invalid", "{}", """{"stream":{"fps":120,"experimentalNvst":true}}""")) {
            val loaded = loadSettingsWithNvstDefault(raw)
            assertFalse(loaded.stream.experimentalNvst)
            assertEquals(NVST_OPT_IN_VERSION, loaded.nvstOptInVersion)
        }
    }

    @Test fun upgradePersistsResetWithoutRequiringASettingsEdit() {
        val previous = AppSettings(
            stream = StreamSettings(experimentalNvst = true, fps = 120, maxBitrateMbps = 42),
            favoriteGameIds = listOf("123"),
        )
        var disk = OpenNowJson.encodeToString(previous)
        var writes = 0
        val migrated = loadSettingsWithNvstDefault(disk) {
            writes++
            disk = OpenNowJson.encodeToString(it)
        }
        assertEquals(previous.copy(
            stream = previous.stream.copy(experimentalNvst = false),
            nvstOptInVersion = NVST_OPT_IN_VERSION,
        ), migrated)
        assertEquals(1, writes)
        assertEquals(migrated, loadSettingsWithNvstDefault(disk) { writes++ })
        assertEquals(1, writes)
    }

    @Test fun explicitChoicesAfterMigrationSurviveRestartAndFutureVersions() {
        for (version in listOf(NVST_OPT_IN_VERSION, NVST_OPT_IN_VERSION + 1)) {
            for (choice in listOf(false, true)) {
                val settings = AppSettings(
                    stream = StreamSettings(experimentalNvst = choice), nvstOptInVersion = version,
                )
                assertEquals(settings, loadSettingsWithNvstDefault(OpenNowJson.encodeToString(settings)) {
                    fail("Already migrated settings should not be rewritten")
                })
            }
        }
    }

    @Test fun serverResolutionFallbackCannotRepeatedlyRestartTheDecoder() {
        val session = SessionInfo("id", 3, serverIp = "", signalingServer = "", signalingUrl = "",
            negotiatedStreamProfile = NegotiatedStreamProfile(resolution = "1366x768"))
        val requested = StreamSettings(resolution = "1680x720")
        assertEquals(1366 to 768, nvstDecoderInitialSize(session, requested))
        assertEquals(streamResolutionPixels(requested), nvstDecoderInitialSize(
            session.copy(negotiatedStreamProfile = null), requested))
        var released = 0
        for (keyframe in listOf(true, false, false)) {
            val frame = nvstEncodedImage(java.nio.ByteBuffer.allocateDirect(16), 123L, keyframe) { released++ }
            // AndroidVideoDecoder reinitializes if positive frame dimensions disagree with its
            // decoded dimensions. Unknown access-unit sizes must let the bitstream decide.
            assertFalse(frame.encodedWidth * frame.encodedHeight > 0 &&
                (frame.encodedWidth != 1366 || frame.encodedHeight != 768))
            assertEquals(123L, frame.captureTimeNs)
            frame.release()
        }
        assertEquals(3, released)
    }

    @Test fun nvstClaimRequestsSecureRtspWithoutWebRtcOverride() {
        for (nvst in listOf(false, true)) {
            val settings = StreamSettings(experimentalNvst = nvst)
            val request = buildMinimalClaimRequestBody("123", "device", settings)["sessionRequestData"]!!.jsonObject
            assertEquals(nvst, request["secureRTSPSupported"]!!.jsonPrimitive.boolean)
            assertEquals(if (nvst) "14" else "1", request["streamerVersion"]!!.jsonPrimitive.content)
            assertEquals(if (nvst) "2.0" else "1.0", request["sdkVersion"]!!.jsonPrimitive.content)
            assertEquals(if (nvst) 0 else 1, request["enhancedStreamMode"]!!.jsonPrimitive.int)
            val streamer = request["metaData"]!!.jsonArray.firstOrNull { it.jsonObject["key"]?.jsonPrimitive?.content == "GSStreamerType" }
            assertEquals(!nvst, streamer != null)
            assertEquals(nvst, settings.requiresNativeDesktopCloudMatchMode())
            if (nvst) {
                val features = request["requestedStreamingFeatures"]!!.jsonObject
                assertEquals(0, features["dynamicStreamingMode"]!!.jsonPrimitive.int)
            }
        }
    }

    @Test fun experimentalDynamicAdjustmentIsPersistedAndConsistentAcrossNativeRequests() {
        val settings = StreamSettings(
            experimentalNvst = true,
            experimentalDynamicNetworkAdjustment = true,
            experimentalDynamicMinimumBitrateMbps = 2,
        )
        val restored = OpenNowJson.decodeFromString<StreamSettings>(OpenNowJson.encodeToString(settings))
        assertTrue(restored.experimentalDynamicNetworkAdjustment)
        assertEquals(2, restored.experimentalDynamicMinimumBitrateMbps)
        assertFalse(OpenNowJson.decodeFromString<StreamSettings>("{}").experimentalDynamicNetworkAdjustment)

        val request = buildMinimalClaimRequestBody("123", "device", restored)["sessionRequestData"]!!.jsonObject
        val features = request["requestedStreamingFeatures"]!!.jsonObject
        assertEquals(1, features["dynamicStreamingMode"]!!.jsonPrimitive.int)

        val session = SessionInfo("id", 3, serverIp = "", signalingServer = "", signalingUrl = "")
        val context = OpenNowJson.parseToJsonElement(nvstSessionContext(session, restored)).jsonObject
        val adaptation = context["settings"]!!.jsonObject["networkAdaptation"]!!.jsonObject
        assertEquals(1, adaptation["dynamicStreamingMode"]!!.jsonPrimitive.int)
        assertEquals(2_000, adaptation["minimumBitrateKbps"]!!.jsonPrimitive.int)
        val preserved = StreamSettings().withUserStreamOptionsFrom(restored)
        assertTrue(preserved.experimentalDynamicNetworkAdjustment)
        assertEquals(2, preserved.experimentalDynamicMinimumBitrateMbps)
        assertFalse(restored.loweredSessionLaunchProfile().experimentalDynamicNetworkAdjustment)
        assertTrue(streamSettingsSessionSignature(restored).contains("dynamic=1"))
        assertTrue(streamSettingsSessionSignature(restored).contains("minBitrate=2"))
        assertFalse(streamSettingsSessionSignature(StreamSettings()).contains("dynamic="))
    }

    @Test fun deviceRecommendationsPreserveTransportChoice() {
        val user = StreamSettings(experimentalNvst = true, microphoneMode = MicrophoneMode.Disabled)
        assertTrue(StreamSettings().withUserStreamOptionsFrom(user).experimentalNvst)
        assertFalse(StreamSettings(experimentalNvst = true).withUserStreamOptionsFrom(user.copy(experimentalNvst = false)).experimentalNvst)
    }

    @Test fun capturedRtspControlPortsCannotBecomeMediaPeers() {
        val connections = OpenNowJson.parseToJsonElement("""[
            {"protocol":1,"appLevelProtocol":6,"ip":null,"resourcePath":"rtsps://seat.nvidiagrid.net:322","usage":14,"port":322},
            {"protocol":1,"appLevelProtocol":6,"ip":null,"resourcePath":"rtsps://seat.nvidiagrid.net:48322","usage":14,"port":48322}
        ]""").jsonArray.map { it.jsonObject }
        assertEquals(2, nvstRtspEndpoints(JsonArray(connections)).size)
        assertTrue(webRtcMediaFallbackConnections(connections).isEmpty())
        val rawRtsp = OpenNowJson.parseToJsonElement("""{"usage":14,"appLevelProtocol":1,"ip":"8.8.8.8","port":48010}""").jsonObject
        assertTrue(webRtcMediaFallbackConnections(listOf(rawRtsp)).isEmpty())
        val webRtc = OpenNowJson.parseToJsonElement("""{"usage":14,"ip":"8.8.8.8","port":49003,"resourcePath":"/nvst/"}""").jsonObject
        assertEquals(listOf(webRtc), webRtcMediaFallbackConnections(connections + webRtc))
        // Some responses identify RTSP only by resourcePath or by application protocol.
        for (connection in connections) {
            assertTrue(webRtcMediaFallbackConnections(listOf(JsonObject(connection - "resourcePath"))).isEmpty())
            assertTrue(webRtcMediaFallbackConnections(listOf(JsonObject(connection - "appLevelProtocol"))).isEmpty())
        }
    }

    @Test fun endpointParsingRetainsRtspServiceAndIpv6Port() {
        val connections = OpenNowJson.parseToJsonElement("""[
          {"usage":14,"ip":"1.2.3.4","port":443,"resourcePath":"/nvst/"},
          {"usage":16,"ip":"2001:4860:4860::8888","port":322},
          {"appLevelProtocol":6,"resourcePath":"rtsps://seat.nvidiagrid.net:48010"},
          {"usage":2,"ip":"1.2.3.4","port":49005}
        ]""").jsonArray
        assertEquals(listOf("rtsps://[2001:4860:4860::8888]:322", "rtsps://seat.nvidiagrid.net:48010"), nvstRtspEndpoints(connections))
        assertTrue(nvstRtspEndpoints(null).isEmpty())
    }

    @Test fun transportChoiceParticipatesInSessionReuseSignature() {
        val webRtc = StreamSettings()
        assertNotEquals(streamSettingsSessionSignature(webRtc), streamSettingsSessionSignature(webRtc.copy(experimentalNvst = true)))
    }

    @Test fun nvstContextPreservesSelectedProfileAndEndpoints() {
        val session = SessionInfo("session", 2, serverIp = "8.8.8.8", signalingServer = "", signalingUrl = "",
            rtspsEndpoints = listOf("rtsps://seat.nvidiagrid.net:322"), mediaConnectionInfo = MediaConnectionInfo("8.8.4.4", 49003))
        val settings = StreamSettings(experimentalNvst = true, fps = 360, resolution = "2560x1440", codec = VideoCodec.H265, colorQuality = ColorQuality.TenBit420)
        val context = OpenNowJson.parseToJsonElement(nvstSessionContext(session, settings)).jsonObject
        assertEquals(49003, context["session"]!!.jsonObject["mediaConnectionInfo"]!!.jsonObject["port"]!!.jsonPrimitive.int)
        assertEquals(360, context["settings"]!!.jsonObject["fps"]!!.jsonPrimitive.int)
        assertEquals("10bit_420", context["settings"]!!.jsonObject["colorQuality"]!!.jsonPrimitive.content)
        val adaptation = context["settings"]!!.jsonObject["networkAdaptation"]!!.jsonObject
        assertEquals(0, adaptation["dynamicStreamingMode"]!!.jsonPrimitive.int)
        assertEquals(5000, adaptation["minimumBitrateKbps"]!!.jsonPrimitive.int)
        assertEquals(75000, adaptation["initialBitrateKbps"]!!.jsonPrimitive.int)
        assertEquals(session.rtspsEndpoints.first(), context["session"]!!.jsonObject["rtspsEndpoints"]!!.jsonArray.first().jsonPrimitive.content)
    }
}
