package com.opencloudgaming.opennow

import androidx.compose.material3.*
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow

/** One action presentation for settings panels and document-backed backup actions. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SettingsActionButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier,
    enabled: Boolean = true, destructive: Boolean = false) {
    if (LocalSpaceUiPresentation.current) {
        ControlNavigationRow(label, onClick, modifier, enabled = enabled)
    } else {
        val colors = MaterialTheme.colorScheme
        FilledTonalButton(
            onClick = onClick, enabled = enabled, modifier = modifier.heightIn(min = 48.dp),
            shapes = ButtonDefaults.shapes(),
            colors = ButtonDefaults.filledTonalButtonColors(
                containerColor = if (destructive) colors.errorContainer else accentSurface(),
                contentColor = if (destructive) colors.onErrorContainer else colors.primary,
            ),
        ) {
            Text(label)
        }
    }
}
