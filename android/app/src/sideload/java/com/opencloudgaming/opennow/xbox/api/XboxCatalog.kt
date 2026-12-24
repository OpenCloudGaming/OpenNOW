package com.opencloudgaming.opennow.xbox.api

import org.json.JSONObject

internal data class XboxTitleEntry(
    val titleId: String,
    val productId: String,
    val entitled: Boolean,
    val recent: Boolean = false,
)

// History controls order only. A prior launch can outlive a subscription or point to an old title ID.
internal fun xboxAccountTitles(catalog: List<XboxTitleEntry>, history: List<XboxTitleEntry>): Map<String, XboxTitleEntry> {
    if (catalog.isEmpty()) return emptyMap()
    val current = linkedMapOf<String, XboxTitleEntry>()
    for (entry in catalog) {
        if (entry.entitled || entry.productId !in current) current[entry.productId] = entry
    }
    val result = linkedMapOf<String, XboxTitleEntry>()
    for (entry in history) {
        val latest = current.remove(entry.productId) ?: entry.copy(entitled = false)
        result.putIfAbsent(entry.productId, latest.copy(recent = true))
    }
    return result.apply { putAll(current) }
}

// Free streaming may be listed under TAKEHOMEWEB even when XGPU also lists paid programs.
internal fun xboxPrograms(offerings: JSONObject?): Set<String> = buildSet {
    if (offerings == null) return@buildSet
    for (key in offerings.keys()) {
        val programs = offerings.optJSONObject(key)?.optJSONArray("Programs") ?: continue
        for (i in 0 until programs.length()) add(programs.optString(i).uppercase())
    }
}

internal fun mergeXboxTitles(
    account: Map<String, XboxTitleEntry>,
    shelf: Set<String>,
    metadata: Map<String, XCloudApiClient.ProductMeta>,
): List<CloudTitle> {
    val titles = (account.keys + shelf).mapNotNull { id ->
        val entry = account[id]
        val meta = metadata[id]
        val launchId = entry?.titleId ?: meta?.cloudId ?: return@mapNotNull null
        val programs = meta?.programs.orEmpty()
        val entitled = entry?.entitled == true
        val paid = (meta != null && id in shelf) || "GPULTIMATE" in programs || "BYOG" in programs
        CloudTitle(
            titleId = launchId, productId = id, name = meta?.title ?: launchId,
            imageUrl = meta?.imageUrl.orEmpty(), publisher = meta?.publisher.orEmpty(),
            genres = meta?.genres.orEmpty(), banner = meta?.banner,
            isRecent = entry?.recent == true, entitled = entitled,
            premium = paid && !entitled && "F2P" !in programs,
        )
    }
    val (history, remaining) = titles.partition { it.isRecent }
    return history + remaining.sortedBy { it.name.lowercase() }
}
