package com.opencloudgaming.opennow

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.WorkspacePremium
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Shared membership badge for regular catalog cards and Space UI tiles. */
@Composable
internal fun PremiumMembershipMarker(modifier: Modifier = Modifier, compact: Boolean = false, iconOnly: Boolean = false) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(100.dp),
        color = Color.Black.copy(alpha = 0.78f),
        border = BorderStroke(1.dp, Color.White.copy(alpha = 0.7f)),
    ) {
        if (iconOnly) {
            // The parent tile already announces the localized membership requirement.
            Icon(Icons.Filled.WorkspacePremium, null, Modifier.padding(3.dp).size(16.dp), tint = Color.White)
        } else Text(
            text = stringResource(R.string.catalog_premium_marker),
            modifier = Modifier.padding(horizontal = if (compact) 4.dp else 7.dp, vertical = 3.dp),
            maxLines = if (compact) 1 else Int.MAX_VALUE,
            autoSize = if (compact) TextAutoSize.StepBased(7.sp, 11.sp) else null,
            color = Color.White,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.Bold,
        )
    }
}
