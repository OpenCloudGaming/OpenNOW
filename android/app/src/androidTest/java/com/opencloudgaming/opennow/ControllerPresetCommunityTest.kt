package com.opencloudgaming.opennow

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import kotlinx.serialization.json.*
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class ControllerPresetCommunityTest {
    @get:Rule val compose = createComposeRule()

    @Test fun sharingRequiresExplicitAcknowledgmentBeforeUpload() {
        val uploads = java.util.concurrent.atomic.AtomicInteger()
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val body = okio.Buffer().also { request.body!!.writeTo(it) }.readUtf8()
            val selected = "preset" in Json.parseToJsonElement(body).jsonObject
            if (selected) uploads.incrementAndGet()
            val response = """{"status":true,"data":{"code":"abc123","selected":$selected,"expiresAt":9999999999999}}"""
            Response.Builder().request(request).code(200).message("OK").protocol(Protocol.HTTP_1_1)
                .body(response.toResponseBody()).build()
        }.build()
        val api = ControllerPresetsApi(client) { "b".repeat(64) }
        val layouts = listOf(newTouchPreset("Racing", AndroidTouchSettings()))
        compose.setContent { MaterialTheme {
            ControllerLinkDialog(ControllerLink.Share("a".repeat(64)), layouts, {}, {}, api)
        } }
        compose.waitUntil(5000) { compose.onAllNodesWithText("Racing").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Racing").performScrollTo().performClick()
        compose.onNodeWithText("Send for review").performClick()
        compose.onNodeWithText("irreversible ban", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()
        compose.runOnIdle { assertEquals(0, uploads.get()) }
        compose.onNodeWithText("Send for review").performClick()
        compose.onNodeWithText("I understand and agree").performClick()
        compose.waitUntil(5000) { uploads.get() == 1 }
    }

    @Test fun localIconsMustDecodeBeforePreview() {
        val icon = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        val controls = AndroidTouchSettings().withButtonAppearance("A", TouchButtonAppearance(customIcon = icon))
        val code = exportTouchPreset(newTouchPreset("Art", controls))
        assertNotNull(importLocalPreset(code))
        assertNull(importLocalPreset(code.replace(icon, icon.take(24))))
    }

    @Test fun searchFiltersCommunityPresetsAndClears() {
        val response = """{"status":true,"data":[
            {"id":"${java.util.UUID.randomUUID()}","name":"Arcade","description":"","genre":"custom"},
            {"id":"${java.util.UUID.randomUUID()}","name":"Drift","description":"Wheel","genre":"racing","author":"Alex"}
        ]}"""
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            Response.Builder().request(chain.request()).code(200).message("OK").protocol(Protocol.HTTP_1_1)
                .body(response.toResponseBody()).build()
        }.build()
        val api = ControllerPresetsApi(client) { "a".repeat(64) }
        compose.setContent { MaterialTheme { CommunityTouchPresets(emptyList(), {}, api = api) } }
        compose.waitUntil(5000) { compose.onAllNodesWithText("Arcade").fetchSemanticsNodes().isNotEmpty() }
        val field = compose.onNode(hasSetTextAction())
        for (query in listOf(" RIF ", "alex", "wheel", "racing")) {
            field.performTextReplacement(query)
            compose.onNodeWithText("Drift").assertIsDisplayed()
            compose.onNodeWithText("Arcade").assertDoesNotExist()
        }
        field.performTextReplacement("missing")
        compose.onNodeWithText("No matching presets.").assertIsDisplayed()
        compose.onNodeWithContentDescription("Clear search").performClick()
        compose.onNodeWithText("Arcade").assertIsDisplayed()
    }

    @Test fun upvoteUndoAndPreviewBeforeSaving() {
        val id = java.util.UUID.randomUUID().toString()
        val saved = newTouchPreset("Arcade", AndroidTouchSettings().withButtonAppearance("A", TouchButtonAppearance("Jump")))
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val data = when {
                request.method == "PUT" -> {
                    val body = okio.Buffer().also { request.body!!.writeTo(it) }.readUtf8()
                    val vote = Json.parseToJsonElement(body).jsonObject.getValue("voted").jsonPrimitive.boolean
                    buildJsonObject { put("voted", vote); put("votes", if (vote) 3 else 2) }
                }
                request.url.queryParameter("id") == id -> buildJsonObject {
                    put("id", id)
                    put("yaml", exportTouchPreset(saved))
                }
                else -> buildJsonArray {
                    add(buildJsonObject {
                        put("id", id); put("votes", 2); put("name", saved.name)
                        put("description", ""); put("genre", "custom")
                    })
                }
            }
            val response = buildJsonObject { put("status", true); put("data", data) }
            Response.Builder().request(request).code(200).message("OK").protocol(Protocol.HTTP_1_1)
                .body(response.toString().toResponseBody()).build()
        }.build()
        val api = ControllerPresetsApi(client, voterKey = { "a".repeat(64) })
        var presets by mutableStateOf(emptyList<TouchControlPreset>())
        compose.setContent { MaterialTheme { CommunityTouchPresets(presets, { presets = presets + it }, api = api) } }
        fun await(matcher: SemanticsMatcher) {
            compose.waitUntil(5000) { compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty() }
        }
        await(hasContentDescription("Upvote"))
        compose.onNodeWithContentDescription("Upvote").performClick()
        await(hasContentDescription("Remove upvote"))
        compose.onNodeWithText("3").assertIsSelected()
        compose.onNodeWithContentDescription("Remove upvote").performClick()
        await(hasContentDescription("Upvote"))
        compose.onNodeWithText("2").assertIsNotSelected()
        compose.onNodeWithText("Preview").performClick()
        await(hasTestTag("preset-preview"))
        val canvas = compose.onNodeWithTag("preset-preview").assertIsDisplayed()
        val size = canvas.fetchSemanticsNode().size
        assertTrue(size.width > size.height)
        compose.onNodeWithText("Jump → A").assertDoesNotExist()
        val gamepad = compose.onNodeWithContentDescription("Gamepad buttons")
        val keyboard = compose.onNodeWithContentDescription("Keyboard & mouse buttons")
        gamepad.assertIsDisplayed().assertIsOn()
        keyboard.assertIsDisplayed().assertIsOff().performClick().assertIsOn()
        gamepad.assertIsOff()
        compose.onNodeWithContentDescription("Full screen").performClick()
        compose.onNodeWithContentDescription("Full screen").assertDoesNotExist()
        compose.onNodeWithText("Exit").assertDoesNotExist()
        keyboard.assertIsDisplayed().assertIsOn()
        gamepad.assertIsDisplayed().performClick().assertIsOn()
        keyboard.assertIsOff()
        compose.onNodeWithContentDescription("Exit full screen").performClick()
        gamepad.assertIsOn()
        compose.onNodeWithContentDescription("Full screen").assertIsDisplayed()
        compose.onNodeWithText("Exit").performClick()
        compose.runOnIdle { assertTrue(presets.isEmpty()) }
        compose.onNodeWithText("Preview").performClick()
        await(hasTestTag("preset-preview"))
        keyboard.performClick().assertIsOn()
        compose.onNodeWithText("Import").performClick()
        compose.onNodeWithText("Import at your own risk").assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()
        compose.runOnIdle { assertTrue(presets.isEmpty()) }
        compose.onNodeWithText("Import").performClick()
        compose.onNodeWithText("Import anyway").performClick()
        compose.runOnIdle { assertEquals(saved.controls, presets.single().controls) }
    }
}
