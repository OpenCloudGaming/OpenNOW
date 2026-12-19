package com.opencloudgaming.opennow.ui.controls

import android.app.AlertDialog
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.widget.TextView
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.view.ViewCompat
import com.opencloudgaming.opennow.R

@Composable
internal fun rememberShowControlDescription(label: String, description: String?): (() -> Unit)? {
    if (description.isNullOrBlank()) return null

    val context = LocalContext.current
    val accent = MaterialTheme.colorScheme.primary.toArgb()
    var showing by rememberSaveable(label) { mutableStateOf(false) }
    if (showing) {
        DisposableEffect(context, label, description, accent) {
            val density = context.resources.displayMetrics.density
            val padding = (24 * density).toInt()
            val title = TextView(context).apply {
                text = label
                textSize = 22f
                setTextColor(Color.WHITE)
                setTypeface(Typeface.DEFAULT, Typeface.BOLD)
                setPaddingRelative(padding, padding, padding, (8 * density).toInt())
                ViewCompat.setAccessibilityHeading(this, true)
            }
            // Keep the platform scroll container, focus handling and pinned OK action.
            val dialog = AlertDialog.Builder(context)
                .setCustomTitle(title)
                .setMessage(description)
                .setPositiveButton(android.R.string.ok, null)
                .setOnDismissListener { showing = false }
                .show()
            val panel = GradientDrawable().apply {
                cornerRadius = 22 * density
                setColor(Color.rgb(33, 33, 33))
            }
            dialog.window?.setBackgroundDrawable(InsetDrawable(panel, (8 * density).toInt()))
            dialog.findViewById<TextView>(android.R.id.message)?.apply {
                textSize = 16f
                setTextColor(Color.WHITE)
                typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            }
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).apply {
                setTextColor(accent)
                setTypeface(Typeface.DEFAULT, Typeface.BOLD)
            }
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
