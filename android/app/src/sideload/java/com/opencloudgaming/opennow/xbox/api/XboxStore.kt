package com.opencloudgaming.opennow.xbox.api

import com.opencloudgaming.opennow.xbox.XboxHttp
import com.opencloudgaming.opennow.xbox.xboxCorrelationVector
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject

private val productCode = Regex("[A-Z0-9]{12}")
private val marketCode = Regex("[A-Z]{2}")

internal fun isXboxProductId(productId: String) = productCode.matches(productId)

internal fun xboxStoreUrl(productId: String): String {
    require(isXboxProductId(productId))
    return "https://www.xbox.com/games/store/p/$productId"
}

// The public actions endpoint returns localized display strings. Request English explicitly.
// This is a hint for opening the product page only. Xbox handles the actual offer and checkout.
internal fun hasFreeXboxOffer(response: JSONObject, productId: String): Boolean {
    val actions = response.optJSONArray("productActions") ?: return false
    val offers = (0 until actions.length()).mapNotNull { actions.optJSONObject(it) }
        .filter { it.optString("kind") == "Buy" }
    val offer = offers.singleOrNull() ?: return false
    val data = offer.optJSONObject("data") ?: return false
    val display = offer.optJSONObject("display") ?: return false
    return data.optString("productId") == productId && data.optBoolean("isPreferredSku") &&
        (data.opt("skuId") as? String)?.isNotBlank() == true &&
        (data.opt("availabilityId") as? String)?.isNotBlank() == true &&
        display.optString("title") == "Get" && display.optString("price") == "Free" &&
        display.optString("listPrice") == "Free" && display.optString("afterPriceText").isBlank()
}

internal suspend fun fetchFreeXboxOffer(
    productId: String,
    market: String = Locale.getDefault().country,
    http: OkHttpClient = XboxHttp,
): Boolean = withContext(Dispatchers.IO) {
    if (!isXboxProductId(productId)) return@withContext false
    val country = market.takeIf(marketCode::matches) ?: "US"
    val request = Request.Builder()
        .url("https://storepages.xboxservices.com/api/details/$productId/actions?market=$country&language=en-US&client=Bayside")
        .header("MS-CV", xboxCorrelationVector())
        .post("""{"platformCapabilities":["Stream"],"enabledFeatures":[]}""".toRequestBody("application/json".toMediaType()))
        .build()
    http.newCall(request).apply { timeout().timeout(4, TimeUnit.SECONDS) }.execute().use {
        it.isSuccessful && hasFreeXboxOffer(JSONObject(it.body.string()), productId)
    }
}
