package com.opencloudgaming.opennow

import android.os.Build
import android.widget.Toast
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedButton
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
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.launch

internal fun needsDesktopShortcutHint(sdk: Int, manufacturer: String, brand: String): Boolean =
    sdk in Build.VERSION_CODES.O..Build.VERSION_CODES.O_MR1 &&
        (manufacturer.equals("vivo", ignoreCase = true) || brand.equals("vivo", ignoreCase = true))

@Composable
internal fun GameHomeShortcutButton(game: GameInfo, defaultVariantId: String?) {
    val context = LocalContext.current
    var supported by remember(context) { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        supported = supportsGameHomeShortcutPinning(context)
    }
    val variants = remember(game.variants) { launchableGameVariants(game.variants).filter { it.id.isNotBlank() } }
    if (!supported || variants.isEmpty()) return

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

    val addShortcut = {
        val variant = variants.firstOrNull { it.id == defaultVariantId } ?: variants.singleOrNull()
        if (variant != null) pin(variant) else choosingStore = true
    }
    val label = stringResource(R.string.game_shortcut_add_to_home_screen)
    if (LocalSpaceUiPresentation.current) {
        SpaceControl(label, enabled = !requesting, onClick = addShortcut)
    } else {
        OutlinedButton(enabled = !requesting, onClick = addShortcut) { Text(label) }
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
}
