package com.opencloudgaming.opennow.xbox.api

import org.json.JSONObject

internal data class XboxTitleEntry(
    val titleId: String,
    val productId: String,
    val entitled: Boolean,
    val recent: Boolean = false,
    val inLibrary: Boolean = false,
    val inputTypes: Set<String> = emptySet(),
) {
    val owned: Boolean get() = entitled || inLibrary
}

// History controls order only. A prior launch can outlive a subscription or point to an old title ID.
internal fun xboxAccountTitles(catalog: List<XboxTitleEntry>, history: List<XboxTitleEntry>): Map<String, XboxTitleEntry> {
    if (catalog.isEmpty()) return emptyMap()
    val current = linkedMapOf<String, XboxTitleEntry>()
    for (entry in catalog) {
        val previous = current[entry.productId]
        if (previous == null || entry.entitled || (entry.inLibrary && !previous.owned)) {
            current[entry.productId] = entry
        }
    }
    val result = linkedMapOf<String, XboxTitleEntry>()
    for (entry in history) {
        val latest = current.remove(entry.productId) ?: entry.copy(entitled = false, inLibrary = false)
        result.putIfAbsent(entry.productId, latest.copy(recent = true))
    }
    return result.apply { putAll(current) }
}

internal fun xboxInputTypes(details: JSONObject): Set<String> = buildSet {
    val types = details.optJSONArray("supportedInputTypes") ?: details.optJSONArray("SupportedInputTypes")
    if (types == null) {
        if (details.optBoolean("nativeTouch")) add("nativetouch")
        return@buildSet
    }
    for (index in 0 until types.length()) {
        // GenericTouch and CustomTouchOverlay describe controller layouts, not direct pointers.
        when (val type = types.optString(index).lowercase()) {
            "nativetouch", "mkb" -> add(type)
        }
    }
}

internal fun xboxWebInputTypes(offerings: JSONObject?): Set<String> = buildSet {
    if (offerings == null) return@buildSet
    for (key in listOf("XGPUWEB", "TAKEHOMEWEB", "XGPU", "CLOUDGAMING")) {
        offerings.optJSONObject(key)?.let { addAll(xboxInputTypes(it)) }
    }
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
    pinned: Set<String> = emptySet(),
    ownedIds: Set<String> = emptySet(),
    newlyAdded: Set<String> = emptySet(),
): List<CloudTitle> {
    val ranks = newlyAdded.withIndex().associate { it.value to it.index }
    val titles = (account.keys + shelf + pinned + ownedIds).mapNotNull { id ->
        val entry = account[id]
        val meta = metadata[id]
        val launchId = entry?.titleId ?: meta?.cloudId ?: return@mapNotNull null
        val programs = meta?.programs.orEmpty()
        val owned = entry?.owned == true || id in ownedIds
        val paid = (meta != null && id in shelf) || "GPULTIMATE" in programs || "BYOG" in programs
        CloudTitle(
            titleId = launchId, productId = id, name = meta?.title ?: launchId,
            imageUrl = meta?.imageUrl.orEmpty(), publisher = meta?.publisher.orEmpty(),
            genres = meta?.genres.orEmpty(), banner = meta?.banner,
            isRecent = entry?.recent == true, owned = owned, newlyAddedRank = ranks[id],
            inputTypes = entry?.inputTypes.orEmpty() + meta?.inputTypes.orEmpty(),
            premium = paid && !owned && "F2P" !in programs,
        )
    }
    val (history, remaining) = titles.partition { it.isRecent }
    return history + remaining.sortedBy { it.name.lowercase() }
}

internal fun applyXboxOwnership(
    titles: List<CloudTitle>,
    owned: Set<String>,
    extra: List<CloudTitle>,
): List<CloudTitle> {
    val updated = titles.map {
        if (!it.owned && it.productId in owned) it.copy(owned = true, premium = false) else it
    }
    if (extra.isEmpty()) return updated
    val (recent, rest) = updated.partition { it.isRecent }
    return recent + (rest + extra).sortedBy { it.name.lowercase() }
}
