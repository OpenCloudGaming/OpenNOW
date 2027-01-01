package com.opencloudgaming.opennow.xbox

import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

/** A play POST can allocate a server even when the caller is cancelled before the response. */
internal suspend fun withXboxSession(
    start: suspend () -> String,
    stop: suspend (String) -> Unit,
    use: suspend (String) -> Unit,
) {
    currentCoroutineContext().ensureActive()
    val path = withContext(NonCancellable) { start() }
    try {
        currentCoroutineContext().ensureActive()
        use(path)
    } finally {
        withContext(NonCancellable) { stop(path) }
    }
}
