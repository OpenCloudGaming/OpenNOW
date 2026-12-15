package com.opencloudgaming.opennow

import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okio.ByteString.Companion.decodeBase64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class OpenNowAdPolicyTest {
    @Test
    fun installationSignsEachCheckAndRejectsResponsesForAnotherRequestOrId() {
        val key = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()
        val check = AdPolicyCheck(key)
        val request = Json.parseToJsonElement(check.request()).jsonObject
        val nonce = request.getValue("nonce").jsonPrimitive.content
        val proof = request.getValue("proof").jsonPrimitive.content.decodeBase64()!!
        assertTrue(Signature.getInstance("SHA256withECDSA").run {
            initVerify(key.public)
            update(nonce.toByteArray())
            verify(proof.toByteArray())
        })
        val response = """{"id":"${check.id}","nonce":"$nonce","standard":{"store":false,"library":true,"catalog":true,"queue":false},"video":{"personalization":false}}"""
        assertEquals(OpenNowAdPolicy(store = false, queue = false, personalization = false), check.verify(response))
        val next = AdPolicyCheck(key)
        assertEquals(check.id, next.id)
        assertThrows(IllegalArgumentException::class.java) { next.verify(response) }
        assertThrows(IllegalArgumentException::class.java) { check.verify(response.replace(check.id, "other")) }
        assertThrows(Exception::class.java) { check.verify(response.replace("queue", "unknown")) }
    }

    @Test
    fun remoteControlsApplyIndependentlyAndDoNotBecomeEarnedRewards() {
        val pending = OpenNowUiState(adPolicy = null)
        assertFalse(canShowCatalogAds(pending))
        assertFalse(pending.canCustomizeAppearance)
        val exempt = pending.copy(adPolicy = OpenNowAdPolicy(personalization = false))
        assertTrue(exempt.canCustomizeAppearance)
        val revoked = exempt.copy(adPolicy = OpenNowAdPolicy())
        assertFalse(revoked.canCustomizeAppearance)
        assertTrue(revoked.copy(appearanceCustomizationUnlocked = true).canCustomizeAppearance)
    }

    @Test
    fun topAndInlinePlacementsAreIndependentOnBothPages() {
        for (page in listOf(AppPage.Home, AppPage.Library)) {
            for (store in listOf(true, false)) for (library in listOf(true, false)) for (catalog in listOf(true, false)) {
                val policy = OpenNowAdPolicy(store = store, library = library, catalog = catalog)
                val top = if (page == AppPage.Home) store else library
                assertEquals(top, policy.topAdEnabled(page))
                assertEquals(top || catalog, canShowCatalogAds(OpenNowUiState(page = page, adPolicy = policy)))
            }
        }
    }
}
