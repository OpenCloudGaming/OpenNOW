package com.opencloudgaming.opennow.xbox

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.opencloudgaming.opennow.GameInfo
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.StreamSettings
import com.opencloudgaming.opennow.xbox.api.xboxStoreUrl
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withTimeoutOrNull

internal class XboxGameClaim(val game: GameInfo, val productId: String, val settings: StreamSettings)

internal fun shouldCheckXboxOffer(step: String?, error: Exception): Boolean =
    step == "start_session" && error is XboxHttpFailure && !error.invalidCountry &&
        (error.status == 400 || error.status == 403)

private enum class ClaimStep { Offer, Store, Checking, Missing, Unavailable, NoBrowser }

// A browser return (including RESULT_OK) says nothing about ownership. Allow a short
// propagation delay, then let the player decide whether to check again.
internal suspend fun checkXboxClaim(productId: String, library: suspend () -> Set<String>?): Boolean? =
    withTimeoutOrNull(15_000) {
        for (wait in listOf(0L, 1_500L, 3_000L)) {
            delay(wait)
            val owned = library() ?: return@withTimeoutOrNull null
            ensureActive()
            if (productId in owned) return@withTimeoutOrNull true
        }
        false
    }

@Composable
internal fun XboxGameClaimDialog(
    claim: XboxGameClaim,
    library: suspend () -> Set<String>?,
    onVerified: () -> Unit,
    onPlayAnyway: () -> Unit,
    onDismiss: () -> Unit,
) {
    var step by rememberSaveable(claim.productId) { mutableStateOf(ClaimStep.Offer) }
    val store = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (step == ClaimStep.Store) step = ClaimStep.Checking
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    if (step == ClaimStep.Checking) {
        LaunchedEffect(claim, lifecycle) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                val result = checkXboxClaim(claim.productId, library)
                ensureActive()
                when (result) {
                    true -> onVerified()
                    false -> step = ClaimStep.Missing
                    null -> step = ClaimStep.Unavailable
                }
            }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(claim.game.title) },
        icon = if (step == ClaimStep.Checking) ({ CircularProgressIndicator() }) else null,
        text = {
            Text(stringResource(when (step) {
                ClaimStep.Offer, ClaimStep.Store -> R.string.xbox_get_free_game_hint
                ClaimStep.Checking -> R.string.xbox_checking_ownership
                ClaimStep.Missing -> R.string.xbox_game_not_claimed
                ClaimStep.Unavailable -> R.string.xbox_ownership_unavailable
                ClaimStep.NoBrowser -> R.string.xbox_store_unavailable
            }))
        },
        confirmButton = {
            when (step) {
                ClaimStep.Offer, ClaimStep.NoBrowser -> TextButton(onClick = {
                    val intent = CustomTabsIntent.Builder().build().intent
                    intent.data = Uri.parse(xboxStoreUrl(claim.productId))
                    step = ClaimStep.Store
                    try {
                        store.launch(intent)
                    } catch (_: ActivityNotFoundException) {
                        step = ClaimStep.NoBrowser
                    } catch (_: SecurityException) {
                        step = ClaimStep.NoBrowser
                    }
                }) { Text(stringResource(R.string.xbox_open_store)) }
                ClaimStep.Missing, ClaimStep.Unavailable -> TextButton(onClick = { step = ClaimStep.Checking }) {
                    Text(stringResource(R.string.action_retry))
                }
                ClaimStep.Store, ClaimStep.Checking -> Unit
            }
        },
        dismissButton = {
            when (step) {
                ClaimStep.Offer -> TextButton(onClick = onPlayAnyway) { Text(stringResource(R.string.xbox_try_play)) }
                ClaimStep.Missing -> TextButton(onClick = { step = ClaimStep.Offer }) {
                    Text(stringResource(R.string.xbox_get_free_game))
                }
                ClaimStep.NoBrowser -> TextButton(onClick = { step = ClaimStep.Checking }) {
                    Text(stringResource(R.string.xbox_check_library))
                }
                else -> Unit
            }
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}
