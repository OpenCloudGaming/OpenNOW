package com.opencloudgaming.opennow.ui.controls

import android.app.AlertDialog
import androidx.compose.foundation.layout.size
import androidx.compose.ui.unit.dp
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import com.opencloudgaming.opennow.R

@Composable
internal fun rememberShowControlDescription(label: String, description: String?): (() -> Unit)? {
    if (description.isNullOrBlank()) return null

    val context = LocalContext.current
    var showing by rememberSaveable(label) { mutableStateOf(false) }
    if (showing) {
        DisposableEffect(context, label, description) {
            val dialog = AlertDialog.Builder(context)
                .setTitle(label)
                .setMessage(description)
                .setPositiveButton(android.R.string.ok, null)
                .setOnDismissListener { showing = false }
                .show()
            onDispose {
                dialog.setOnDismissListener(null)
                dialog.dismiss()
            }
        }
    }
    return { showing = true }
}

@Composable
internal fun ControlDescriptionButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val grouped = controlRowStyle().grouped
    IconButton(onClick = onClick, modifier = modifier, enabled = enabled) {
        Icon(
            painter = painterResource(R.drawable.ic_help),
            contentDescription = stringResource(R.string.control_show_description),
            modifier = if (grouped) Modifier.size(19.dp) else Modifier,
            tint = if (grouped) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
        )
    }
}
