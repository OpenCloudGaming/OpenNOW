package com.opencloudgaming.opennow

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.*
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.*
import org.junit.Test

class ControllerPresetSecurityTest {
    @Test fun rejectsUnsafeAndMalformedDocumentsBeforeRendering() {
        val prefix = "format: opennow-touch\nversion: 1\nname: Test\ncontrols: "
        val valid = prefix + "{opacity: 0.5}"
        assertNotNull(importCommunityPreset(valid))
        for (code in listOf(
            valid.substringAfter("opennow-touch"),
            valid.replace("version: 1", ""),
            valid + "\nname: Duplicate",
            valid.replace("Test", "Hidden\u202ename"),
            valid.replace("Test", "Hidden\u200fname"),
            prefix + "{buttonAppearances: {bogus: {label: Go}}}",
            prefix + "{buttonAppearances: {A: {customIcon: 'iVBORw0KGgo!!!!!!!payload!!!!'}}}",
            prefix + "{hiddenButtons: [unknown]}",
            prefix + "{extraButtonCombos: {'9': {actions: [A]}}}",
            prefix + "{extraButtonCombos: {'1': {actions: [" + List(13) { "A" }.joinToString() + "]}}}",
            prefix + "!unknown {}",
            prefix + "&recursive {offsets: *recursive}",
            prefix + "{opacity: 0.5, opacity: 1}",
            prefix + "{offsets: " + "[".repeat(10000) + "]".repeat(10000) + "}",
            prefix + "{keyboardButtons: [{id: k, actionId: arbitrary}]}",
            prefix + "{buttonAppearances: {A: {icon: 'file:///private'}}}",
            prefix + "{buttonAppearances: {A: {label: 'Too long for a button'}}}",
            prefix + "{offsets: {face_landscape: {x: 1e30}}}",
            prefix + "{script: 'ignored'}",
            valid + " ".repeat(MAX_TOUCH_PRESET_CODE),
        )) {
            assertNull(code.take(90), importTouchPreset(code))
            assertNull(importCommunityPreset(code))
        }
    }

    @Test fun uploadedArtStaysLocalAndCustomKeysRoundTrip() {
        val key = KeyboardOverlayButton("custom", "mouse_left", 7)
        val icon = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        val settings = AndroidTouchSettings(keyboardButtons = listOf(key))
            .withButtonAppearance(key.appearanceKey(), TouchButtonAppearance("Fire", customIcon = icon))
        val custom = newTouchPreset("Custom", settings)
        val code = exportTouchPreset(custom)
        assertNotNull(importTouchPreset(code))
        assertNull(importCommunityPreset(code))
        val restored = checkNotNull(importCommunityPreset(publicTouchPresetJson(custom))).controls
        assertEquals(custom.controls.keyboardButtons, restored.keyboardButtons)
        assertEquals(TouchButtonAppearance("Fire"), restored.buttonAppearances[key.appearanceKey()])
    }

    @Test fun voteCredentialsStayOnListAndVoteAndRedirectsAreRefused() = runBlocking {
        val id = java.util.UUID.randomUUID().toString()
        val key = "b".repeat(64)
        val requests = mutableListOf<okhttp3.Request>()
        val responses = ArrayDeque(listOf(
            200 to "[]",
            200 to """{"voted":true,"votes":3}""",
            200 to """{"id":"other","yaml":"bad"}""",
            302 to "[]",
        ))
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            requests.add(request)
            val (code, body) = responses.removeFirst()
            Response.Builder().request(request).code(code).message("OK").protocol(Protocol.HTTP_1_1)
                .header("Location", "https://example.org/")
                .body("""{"status":true,"data":$body}""".toResponseBody()).build()
        }.build()
        val api = ControllerPresetsApi(client) { key }
        assertTrue(runCatching { api.vote("../pick", true) }.isFailure)
        assertTrue(requests.isEmpty())
        assertTrue(api.list().isEmpty())
        assertEquals(PresetVote(3, true), api.vote(id, true))
        assertTrue(runCatching { api.download(id) }.isFailure)
        assertTrue(runCatching { api.list() }.exceptionOrNull() is ControllerRequestError)
        assertEquals(listOf("GET", "PUT", "GET", "GET"), requests.map { it.method })
        assertEquals(listOf(key, key, null, key), requests.map { it.header("X-OpenNOW-Preset-Voter") })
        assertTrue(requests.all { it.url.isHttps && it.url.host == "api.printedwaste.com" && key !in it.url.toString() })
    }
}
