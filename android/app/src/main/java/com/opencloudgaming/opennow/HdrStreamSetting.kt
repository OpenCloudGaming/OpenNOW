package com.opencloudgaming.opennow

import android.content.Context
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun HdrStreamSetting(
    settings: AppSettings,
    planAllowed: Boolean,
    codecReport: RuntimeCodecReport?,
    deviceSupportsHdr: (StreamSettings, Context) -> Boolean = { stream, context ->
        stream.withHdrDeviceSupport(context).hdrEnabled
    },
    onChange: (Boolean) -> Unit,
) {
    if (!settings.nerdMode) return
    val context = LocalContext.current
    val stream = settings.stream
    // Test the profile that confirmation would select, even if the current codec is H.264.
    val candidate = stream.selectingHdr(true)
    val inRange = candidate.hdrAvailableForAndroid(codecReport?.androidTvProfile == true)
    val supported = if (planAllowed && inRange) {
        key(context, stream.resolution, stream.aspectRatio, stream.fps, codecReport) {
            val available by produceState<Boolean?>(null) {
                value = withContext(Dispatchers.Default) {
                    val adjusted = candidate.adjustedForDevice(codecReport)
                    adjusted.hdrEnabled && deviceSupportsHdr(adjusted, context)
                }
            }
            available
        }
    } else false

    var confirming by remember(supported, stream.hdrEnabled) { mutableStateOf(false) }
    SettingSwitch(
        label = stringResource(R.string.settings_hdr),
        checked = stream.hdrEnabled,
        enabled = stream.hdrEnabled || supported == true,
        description = stringResource(R.string.settings_hdr_desc),
    ) { enabled ->
        if (enabled) confirming = true else onChange(false)
    }
    val hint = when {
        !planAllowed -> R.string.settings_hdr_plan_required
        !inRange -> R.string.settings_hdr_limit
        supported == false && codecReport?.androidTvProfile == true -> R.string.settings_hdr_android_tv_compatibility_hint
        supported == false -> R.string.settings_hdr_android_handheld_hint
        else -> R.string.settings_hdr_profile
    }
    Text(stringResource(hint), color = SettingsTextMuted, style = MaterialTheme.typography.bodySmall)
    if (confirming && supported == true) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text(stringResource(R.string.settings_hdr_confirm)) },
            text = { Text(stringResource(R.string.settings_hdr_warning)) },
            confirmButton = {
                Button(onClick = {
                    confirming = false
                    onChange(true)
                }) { Text(stringResource(R.string.settings_hdr_confirm)) }
            },
            dismissButton = {
                TextButton(onClick = { confirming = false }) { Text(stringResource(R.string.action_cancel)) }
            },
            containerColor = SettingsPanel,
            titleContentColor = SettingsText,
            textContentColor = SettingsTextMuted,
        )
    }
}
