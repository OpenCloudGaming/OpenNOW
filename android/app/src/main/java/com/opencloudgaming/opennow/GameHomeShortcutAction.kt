package com.opencloudgaming.opennow

import android.os.Build
import android.widget.Toast
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch

internal fun needsDesktopShortcutHint(sdk: Int, manufacturer: String, brand: String): Boolean =
    sdk in Build.VERSION_CODES.O..Build.VERSION_CODES.O_MR1 &&
        (manufacturer.equals("vivo", ignoreCase = true) || brand.equals("vivo", ignoreCase = true))

internal class GameHomeShortcutAction(val enabled: Boolean, val onClick: () -> Unit)

// Keep the picker and the pin request alive when the actions menu closes.
@Composable
internal fun gameHomeShortcutAction(game: GameInfo, defaultVariantId: String?): GameHomeShortcutAction? {
    val context = LocalContext.current
    var supported by remember(context) { mutableStateOf(false) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(context, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            supported = withContext(Dispatchers.IO) { supportsGameHomeShortcutPinning(context) }
        }
    }
    val variants = remember(game.variants) { launchableGameVariants(game.variants).filter { it.id.isNotBlank() } }
    if (!supported || variants.isEmpty()) return null

    val scope = rememberCoroutineScope()
    var choosingStore by remember(game.id) { mutableStateOf(false) }
    var requesting by remember(game.id) { mutableStateOf(false) }
    fun pin(variant: GameVariant) {
        choosingStore = false
        requesting = true
        scope.launch {
            try {
                val submitted = requestGameHomeShortcut(context, game, variant)
                if (!submitted) {
                    Toast.makeText(context, R.string.game_shortcut_pin_failed, Toast.LENGTH_LONG).show()
                } else if (needsDesktopShortcutHint(Build.VERSION.SDK_INT, Build.MANUFACTURER, Build.BRAND)) {
                    Toast.makeText(context, R.string.game_shortcut_desktop_hint, Toast.LENGTH_LONG).show()
                }
            } finally {
                requesting = false
            }
        }
    }

    if (choosingStore) {
        AlertDialog(
            onDismissRequest = { choosingStore = false },
            title = { Text(stringResource(R.string.store_selector_choose_launcher)) },
            text = {
                Column(Modifier.fillMaxWidth().heightIn(max = 280.dp).verticalScroll(rememberScrollState())) {
                    variants.forEach { variant ->
                        TextButton(onClick = { pin(variant) }, modifier = Modifier.align(Alignment.Start)) {
                            Text(gameStoreDisplayName(variant.store))
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = {
                TextButton(onClick = { choosingStore = false }) { Text(stringResource(R.string.action_cancel)) }
            },
        )
    }

    return GameHomeShortcutAction(enabled = !requesting) {
        val variant = variants.firstOrNull { it.id == defaultVariantId } ?: variants.singleOrNull()
        if (variant != null) pin(variant) else choosingStore = true
    }
}
