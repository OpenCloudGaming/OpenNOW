package com.opencloudgaming.opennow

import android.content.Context
import android.content.ContextWrapper
import androidx.test.platform.app.InstrumentationRegistry
import java.util.Collections
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class CatalogFirstPageInstrumentedTest {
    @Test
    fun rejectedCatalogSignInExposesAnAuthenticationError() {
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            Response.Builder()
                .request(chain.request())
                .protocol(Protocol.HTTP_1_1)
                .code(401)
                .message("Unauthorized")
                .body("""{"errors":[{"message":"Unauthorized"}]}""".toResponseBody())
                .build()
        }.build()
        val repository = GfnCatalogRepository(
            http = http,
            serverInfoRepository = GfnServerInfoRepository(fetch = { _, _ ->
                GfnServerInfo(vpcId = "NP-AMS-06", regions = emptyList())
            }),
        )

        assertThrows(GfnGraphQlUnauthorizedException::class.java) {
            runBlocking {
                repository.browseCatalog("token", "https://example.test/", searchQuery = "")
            }
        }
    }

    @Test
    fun catalog401RefreshesUnexpiredCredentialsOnceForConcurrentReads() = runBlocking {
        val context = object : ContextWrapper(InstrumentationRegistry.getInstrumentation().targetContext) {
            override fun getApplicationContext(): Context = this
            override fun getSharedPreferences(name: String, mode: Int) =
                super.getSharedPreferences("catalog-auth-recovery-test-$name", mode)
        }
        // Keep the fixture independent of both the real credential store and any legacy migration.
        context.getSharedPreferences("opennow_auth_secure", Context.MODE_PRIVATE).edit()
            .putString("auth", "{}").putString("gfn_device_id", "fixture-device").commit()
        val authStore = AuthStore(context)
        val rejected = AuthSession(
            provider = defaultProvider(),
            tokens = AuthTokens(
                accessToken = "old-access",
                idToken = "rejected-id",
                clientToken = "client-token",
                expiresAt = Long.MAX_VALUE,
                clientTokenExpiresAt = Long.MAX_VALUE,
            ),
            user = AuthUser(userId = "fixture-user", displayName = "Fixture", membershipTier = "FREE"),
        )
        authStore.upsertSession(rejected)
        val refreshCalls = AtomicInteger()
        val rejectedReads = AtomicInteger()
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val (code, body) = when {
                request.url.encodedPath == "/token" -> {
                    refreshCalls.incrementAndGet()
                    200 to """{"access_token":"fresh-access","expires_in":3600}"""
                }
                request.url.encodedPath == "/userinfo" -> 200 to """{"sub":"fixture-user"}"""
                request.header("Authorization") == "GFNJWT rejected-id" -> {
                    rejectedReads.incrementAndGet()
                    401 to "{}"
                }
                request.header("Authorization") == "GFNJWT fresh-access" ->
                    200 to """{"data":{"apps":{"items":[{"id":"game","title":"Fixture Game"}]}}}"""
                else -> error("Unexpected fixture request to ${request.url.encodedPath}")
            }
            Response.Builder().request(request).protocol(Protocol.HTTP_1_1)
                .code(code).message("Fixture").body(body.toResponseBody()).build()
        }.build()
        val auth = GfnAuthRepository(context, authStore, http)
        val catalog = GfnCatalogRepository(http, GfnServerInfoRepository(fetch = { _, _ ->
            GfnServerInfo(vpcId = "NP-AMS-06", regions = emptyList())
        }))
        try {
            val results = withTimeout(5_000) {
                List(2) {
                    async {
                        retryGfnCatalogUnauthorized(rejected, refresh = {
                            auth.restore(removeExpiredSessionOnFailure = false, rejectedSession = it)
                        }) { token ->
                            catalog.browseCatalog(
                                token, "https://example.test/", searchQuery = "", includeSupplementalPublicVariants = false,
                            )
                        }
                    }
                }.awaitAll()
            }
            results.forEach { assertEquals(listOf("game"), it.games.map(GameInfo::id)) }
            assertEquals(2, rejectedReads.get())
            assertEquals(1, refreshCalls.get())
            assertEquals("fresh-access", authStore.activeSession()?.gfnRequestToken())
        } finally {
            authStore.clear()
        }
    }

    @Test
    fun firstPageIsPublishedBeforeTheRemainingPagesAndSupplementalMetadata() = runBlocking {
        val events = Collections.synchronizedList(mutableListOf<String>())
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val payload = Buffer().apply { request.body?.writeTo(this) }.readUtf8()
            val json = when {
                request.url.host == "static.nvidiagrid.net" -> {
                    events += "metadata"
                    "[]"
                }
                "GetFilterGroupAndSortOrderDefinitions" in payload -> """{"data":{}}"""
                "\"cursor\":\"\"" in payload -> """{"data":{"apps":{
                    "items":[{"id":"first","title":"First Game"}],
                    "pageInfo":{"hasNextPage":true,"endCursor":"next","totalCount":2}
                }}}"""
                else -> {
                    events += "next page"
                    """{"data":{"apps":{"items":[{"id":"second","title":"Second Game"}],
                        "pageInfo":{"hasNextPage":false,"totalCount":2}}}}"""
                }
            }
            Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(200)
                .message("OK")
                .body(json.toResponseBody("application/json".toMediaType()))
                .build()
        }.build()
        val repository = GfnCatalogRepository(
            http = http,
            serverInfoRepository = GfnServerInfoRepository(fetch = { _, _ ->
                GfnServerInfo(vpcId = "NP-AMS-06", regions = emptyList())
            }),
        )
        val result = withTimeout(5_000) {
            repository.browseCatalog("token", "https://example.test/", searchQuery = "", onFirstPage = { first ->
                assertEquals(listOf("first"), first.games.map { it.id })
                assertTrue(first.hasNextPage)
                events += "first page ready"
            })
        }

        assertEquals(listOf("first page ready", "next page", "metadata"), events)
        assertEquals(listOf("first", "second"), result.games.map { it.id })
    }
}
