package com.opencloudgaming.opennow

import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.SecureRandom
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okio.ByteString.Companion.toByteString

private const val POLICY_URL = "https://api.printedwaste.com/opennow/ads"
private const val KEY_ALIAS = "opennow.ad-policy.v1"
private const val REFRESH_MS = 5 * 60_000L
private const val RETRY_MS = 60_000L

/** Only OpenNOW placements. Provider session ads have their own protocol and playback rules. */
data class OpenNowAdPolicy(
    val store: Boolean = true,
    val library: Boolean = true,
    val catalog: Boolean = true,
    val queue: Boolean = true,
    val personalization: Boolean = true,
)

internal fun adInstallationKey(): KeyPair {
    val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    val entry = store.getEntry(KEY_ALIAS, null) as? KeyStore.PrivateKeyEntry
    if (entry != null) return KeyPair(entry.certificate.publicKey, entry.privateKey)
    return KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").apply {
        initialize(
            KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .build(),
        )
    }.generateKeyPair()
}

/** The server derives the same public ID. Neither the private key nor provider credentials leave the app. */
internal class AdPolicyCheck(private val key: KeyPair) {
    private val publicKey = key.public.encoded.toByteString()
    val id = "ON-" + publicKey.sha256().substring(0, 16).hex()
    private val nonce = ByteArray(32).also { SecureRandom().nextBytes(it) }.toByteString().hex()

    fun request(): String {
        val proof = Signature.getInstance("SHA256withECDSA").run {
            initSign(key.private)
            update(nonce.toByteArray())
            sign().toByteString().base64()
        }
        return buildJsonObject {
            put("publicKey", publicKey.base64())
            put("nonce", nonce)
            put("proof", proof)
        }.toString()
    }

    fun verify(response: String): OpenNowAdPolicy {
        val root = Json.parseToJsonElement(response).jsonObject
        require(root.getValue("id").jsonPrimitive.content == id)
        require(root.getValue("nonce").jsonPrimitive.content == nonce)
        val standard = root.getValue("standard").jsonObject
        val video = root.getValue("video").jsonObject
        return OpenNowAdPolicy(
            store = standard.getValue("store").jsonPrimitive.boolean,
            library = standard.getValue("library").jsonPrimitive.boolean,
            catalog = standard.getValue("catalog").jsonPrimitive.boolean,
            queue = standard.getValue("queue").jsonPrimitive.boolean,
            personalization = video.getValue("personalization").jsonPrimitive.boolean,
        )
    }
}

internal class OpenNowAdPolicyRepository(http: OkHttpClient) {
    private val client = http.newBuilder()
        .followRedirects(false)
        .callTimeout(4, TimeUnit.SECONDS)
        .build()
    private val mutex = Mutex()
    private var nextCheckAt = 0L
    private var installationId: String? = null

    // One foreground loop across activity recreation. Never persist a remote exemption as an earned reward.
    suspend fun monitor(publish: (OpenNowAdPolicy, String?) -> Unit) = mutex.withLock {
        while (true) {
            delay(nextCheckAt - SystemClock.elapsedRealtime())
            val policy = try {
                withContext(Dispatchers.IO) {
                    val key = adInstallationKey()
                    val challenge = AdPolicyCheck(key)
                    installationId = challenge.id
                    val request = Request.Builder().url(POLICY_URL)
                        .post(challenge.request().toRequestBody("application/json".toMediaType()))
                        .build()
                    client.newCall(request).execute().use { response ->
                        check(response.isSuccessful)
                        val body = response.peekBody(4097).bytes()
                        require(body.size <= 4096)
                        challenge.verify(body.toString(Charsets.UTF_8))
                    }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null
            }
            publish(policy ?: OpenNowAdPolicy(), installationId)
            nextCheckAt = SystemClock.elapsedRealtime() + if (policy == null) RETRY_MS else REFRESH_MS
        }
    }
}
