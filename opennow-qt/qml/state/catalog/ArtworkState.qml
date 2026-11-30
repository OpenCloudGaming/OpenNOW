import QtQuick

QtObject {
    id: root
    required property var coreClient
    required property bool ready
    readonly property int maximumResolveRequests: 2
    readonly property int pendingTimeoutMs: 15000
    readonly property int maximumHotEntries: 1024
    property var artworkUrls: ({})
    property var artworkPending: ({})
    property var artworkRequestSources: ({})
    property var artworkQueue: ({})
    property var artworkRetrySources: ({})
    property var artworkInterests: ({})
    property Timer artworkRetryTimer: Timer {
        interval: 1000
        repeat: true
        running: root.ready && (Object.keys(root.artworkRetrySources).length > 0
            || Object.keys(root.artworkPending).length > 0)
        onTriggered: root.retryVisibleArtwork(Date.now())
    }
    onReadyChanged: if (ready) Qt.callLater(root.drainArtworkQueue)

    function artworkUrl(sourceUrl) {
        const source = String(sourceUrl || "")
        if (source === "")
            return ""
        if (!/^https?:\/\//i.test(source))
            return source
        return artworkUrls[source]?.url || ""
    }

    function cacheArtworkResult(source, result) {
        const urls = Object.assign({}, artworkUrls)
        urls[source] = {url: String(result.artworkUrl), revision: String(result.revision || "")}
        let excess = Object.keys(urls).length - maximumHotEntries
        if (excess > 0) {
            for (const key of Object.keys(urls)) {
                if (excess <= 0) break
                if (key === source || artworkInterests[key]) continue
                delete urls[key]
                excess--
            }
        }
        artworkUrls = urls
    }

    function retainArtwork(source) {
        if (!/^https?:\/\//i.test(source)) return
        const interests = Object.assign({}, artworkInterests)
        interests[source] = (interests[source] || 0) + 1
        artworkInterests = interests
    }

    function releaseArtwork(source) {
        if (!artworkInterests[source]) return
        const interests = Object.assign({}, artworkInterests)
        if ((interests[source] || 0) > 1) interests[source]--
        else {
            delete interests[source]
            if (artworkQueue[source] !== undefined) {
                const queue = Object.assign({}, artworkQueue)
                delete queue[source]
                artworkQueue = queue
            }
            const retries = Object.assign({}, artworkRetrySources)
            delete retries[source]
            artworkRetrySources = retries
        }
        artworkInterests = interests
    }

    function reportArtworkLoad(sourceUrl, resolvedUrl, failed) {
        const source = String(sourceUrl || "")
        const resolved = String(resolvedUrl || "")
        const cached = artworkUrls[source]
        if (!/^https?:\/\//i.test(source) || !/^file:/i.test(resolved) || !cached
                || String(Qt.resolvedUrl(cached.url)) !== String(Qt.resolvedUrl(resolved)))
            return
        if (failed) {
            const urls = Object.assign({}, artworkUrls)
            delete urls[source]
            artworkUrls = urls
            scheduleArtworkRetry(source, true, "decode", cached.revision)
        } else {
            if (!artworkRetrySources[source]) return
            const retries = Object.assign({}, artworkRetrySources)
            delete retries[source]
            artworkRetrySources = retries
        }
    }

    function retryDelay(failures, reason) {
        const transport = reason === "deadline_exceeded" || reason === "core_not_writable"
            || reason === "core_exited" || reason === "core_process_error"
        return Math.min(1800000, (transport ? 1000 : 30000) * Math.pow(2, failures - 1))
    }

    function scheduleArtworkRetry(source, loadFailed, reason, rejectedRevision) {
        if (!artworkInterests[source]) return
        const retries = Object.assign({}, artworkRetrySources)
        const previous = retries[source]
        const failures = Math.min(7, (previous?.failures || 0) + 1)
        const failureReason = reason || previous?.reason || ""
        retries[source] = {
            failures: failures,
            reason: failureReason,
            loadFailed: loadFailed === true || previous?.loadFailed === true,
            rejectedRevision: rejectedRevision || previous?.rejectedRevision || "",
            nextAt: Date.now() + (failures === 1 && rejectedRevision ? 0 : retryDelay(failures, failureReason))
        }
        artworkRetrySources = retries
    }

    function retryVisibleArtwork(now) {
        drainArtworkQueue()
        // Recover a lost completion with a disk lookup. The core deduplicates
        // the job if it is still downloading when this deadline expires.
        let budget = 2
        for (const source of Object.keys(artworkPending)) {
            const deadline = artworkPending[source]
            if (deadline === true || deadline > now) continue
            clearPending(source)
            if (artworkInterests[source] && !artworkRetrySources[source]) {
                requestArtwork(source, true)
                if (--budget === 0) return
            }
        }
        for (const source of Object.keys(artworkRetrySources)) {
            const retry = artworkRetrySources[source]
            if (!artworkInterests[source] || retry.nextAt > now || artworkPending[source] || artworkUrls[source]
                    || artworkQueue[source] !== undefined) continue
            retry.nextAt = now + retryDelay(retry.failures, retry.reason)
            requestArtwork(source, true)
            if (--budget === 0) return
        }
    }

    function clearPending(source) {
        if (artworkPending[source] === undefined) return
        const pending = Object.assign({}, artworkPending)
        delete pending[source]
        artworkPending = pending
    }

    function requestArtwork(sourceUrl, retryDue) {
        const source = String(sourceUrl || "")
        const resolved = artworkUrls[source]
        if (!ready || !/^https?:\/\//i.test(source) || artworkPending[source]
                || (!retryDue && artworkRetrySources[source])
                || resolved !== undefined || artworkQueue[source] !== undefined)
            return ""
        if (Object.keys(artworkRequestSources).length >= maximumResolveRequests) {
            const queue = Object.assign({}, artworkQueue)
            queue[source] = retryDue === true
            artworkQueue = queue
            return ""
        }
        const params = {sourceUrl: source}
        const rejected = artworkRetrySources[source]?.rejectedRevision
        if (rejected) params.rejectedRevision = rejected
        const requestId = coreClient.request("artwork.resolve", params, 8000)
        if (requestId === "") {
            scheduleArtworkRetry(source, false, "core_not_writable")
            return ""
        }
        const pending = Object.assign({}, artworkPending)
        const requests = Object.assign({}, artworkRequestSources)
        pending[source] = true
        requests[requestId] = source
        artworkPending = pending
        artworkRequestSources = requests
        return requestId
    }

    function drainArtworkQueue() {
        if (!ready) return
        // Artwork shares the background request budget with the catalog.
        // Admit small batches so a Home or Store visit cannot flood that lane.
        for (const source of Object.keys(artworkQueue)) {
            if (Object.keys(artworkRequestSources).length >= maximumResolveRequests) return
            const queue = Object.assign({}, artworkQueue)
            const retryDue = queue[source]
            delete queue[source]
            artworkQueue = queue
            if (artworkInterests[source]) requestArtwork(source, retryDue)
        }
    }

    function finishArtworkRequest(requestId, result, failed, failureCode) {
        const source = artworkRequestSources[requestId]
        if (source === undefined) return false
        const requests = Object.assign({}, artworkRequestSources)
        delete requests[requestId]
        artworkRequestSources = requests
        if (result?.status === "pending") {
            // An event can arrive ahead of its request's pending response.
            if (artworkPending[source] === true) {
                const pending = Object.assign({}, artworkPending)
                pending[source] = Date.now() + pendingTimeoutMs
                artworkPending = pending
            }
        } else {
            clearPending(source)
            if (failed) scheduleArtworkRetry(source, false, failureCode)
            else applyArtworkResult(source, result)
        }
        Qt.callLater(root.drainArtworkQueue)
        return true
    }

    function acceptArtworkResult(payload) {
        const source = String(payload?.sourceUrl || "")
        if (!source) return
        clearPending(source)
        applyArtworkResult(source, payload)
    }

    function applyArtworkResult(source, result) {
        if (result?.cached === true && /^file:/i.test(result.artworkUrl || "")) {
            // Preserve an error's backoff until Qt actually decodes the file.
            if (artworkRetrySources[source] && !artworkRetrySources[source].loadFailed) {
                const retries = Object.assign({}, artworkRetrySources)
                delete retries[source]
                artworkRetrySources = retries
            }
            cacheArtworkResult(source, result)
        } else if (result?.cached === false && !artworkUrls[source]) {
            scheduleArtworkRetry(source, false, result.fallbackReason)
        }
    }
}
