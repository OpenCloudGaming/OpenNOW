package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlSection
import com.opencloudgaming.opennow.ui.controls.controlRowStyle

@Composable
internal fun RequestGamePanel() {
    ControlSection("") {
        Column(Modifier.padding(vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(stringResource(R.string.settings_request_game_tip), style = MaterialTheme.typography.titleMedium,
                color = controlRowStyle().labelColor)
            Text(stringResource(R.string.settings_request_game_body), style = MaterialTheme.typography.bodyMedium,
                color = controlRowStyle().supportingColor)
        }
    }
}
