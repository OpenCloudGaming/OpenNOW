package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import java.util.Locale

sealed interface CloudPlaytime {
    data object Unlimited : CloudPlaytime
    data object AdSupported : CloudPlaytime
    data class Metered(val remainingHours: Double, val totalHours: Double) : CloudPlaytime {
        fun label(): String = "${hours(remainingHours)}/${hours(totalHours)}"

        private fun hours(value: Double): String = when {
            value == 0.0 -> "0h"
            value < 0.01 -> "<0.01h"
            value % 1.0 == 0.0 -> "${value.toLong()}h"
            else -> (if (value < 1) "%.2f" else "%.1f").format(Locale.US, value).trimEnd('0').trimEnd('.') + "h"
        }
    }
}

internal fun OpenNowUiState.cloudPlaytime(): CloudPlaytime? {
    if (partner.active) {
        if (!xboxActive) return null
        return when (val time = partner.cloudPlaytime) {
            CloudPlaytime.AdSupported -> null
            CloudPlaytime.Unlimited -> time.takeUnless { partner.account?.membershipTier.equals("FREE", ignoreCase = true) }
            else -> time
        }
    }
    val fallback = authSession?.user?.membershipTier ?: return null
    val sub = subscriptionInfo
    val tier = sub?.membershipTier?.ifBlank { fallback } ?: fallback
    if (tier.equals("FREE", ignoreCase = true)) return null
    if (sub?.isUnlimited == true) return CloudPlaytime.Unlimited
    // A plan name alone cannot tell us how much time is left.
    if (sub == null || !sub.hasRemainingTime || sub.totalHours <= 0.0) return null
    return CloudPlaytime.Metered(sub.remainingHours.coerceAtLeast(0.0), sub.totalHours)
}

@Composable
internal fun CloudPlaytimeLabel(state: OpenNowUiState) {
    val label = when (val time = state.cloudPlaytime() ?: return) {
        CloudPlaytime.Unlimited -> stringResource(R.string.cloud_playtime_unlimited)
        CloudPlaytime.AdSupported -> return
        is CloudPlaytime.Metered -> time.label()
    }
    val description = stringResource(R.string.cloud_playtime_description, label)
    Row(
        Modifier.height(TopBarCompactControlHeight)
            .background(PanelAlt.copy(alpha = 0.9f), CircleShape)
            .padding(horizontal = 8.dp)
            .clearAndSetSemantics { contentDescription = description },
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Outlined.Schedule, null, Modifier.size(15.dp), tint = TextMuted)
        Text(label, color = TextPrimary, style = MaterialTheme.typography.labelMedium, maxLines = 1)
    }
}
