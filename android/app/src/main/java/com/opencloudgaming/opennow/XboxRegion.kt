package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.res.stringResource

enum class XboxRegion(val code: String, val label: Int, internal val directLogin: Boolean = false) {
    Auto("", R.string.option_auto),
    AustraliaEast("australiaeast", R.string.xbox_region_australiaeast),
    AustraliaSoutheast("australiasoutheast", R.string.xbox_region_australiasoutheast),
    BrazilSouth("brazilsouth", R.string.xbox_region_brazilsouth),
    CentralIndia("centralindia", R.string.xbox_region_centralindia),
    ChileCentral("chilecentral", R.string.xbox_region_chilecentral),
    EastUS("eus", R.string.xbox_region_eus, directLogin = true),
    EastUS2("eastus2", R.string.xbox_region_eastus2),
    JapanEast("japaneast", R.string.xbox_region_japaneast),
    KoreaCentral("koreacentral", R.string.xbox_region_koreacentral),
    MexicoCentral("mexicocentral", R.string.xbox_region_mexicocentral),
    NorthCentralUS("northcentralus", R.string.xbox_region_northcentralus),
    NorthEurope("neu", R.string.xbox_region_neu, directLogin = true),
    SouthIndia("southindia", R.string.xbox_region_southindia),
    SouthCentralUS("southcentralus", R.string.xbox_region_southcentralus),
    SwedenCentral("swedencentral", R.string.xbox_region_swedencentral),
    UKSouth("uks", R.string.xbox_region_uks, directLogin = true),
    WestEurope("weu", R.string.xbox_region_weu, directLogin = true),
    WestUS("wus", R.string.xbox_region_wus, directLogin = true);

    companion object {
        fun from(code: String?) = entries.firstOrNull { it.code == code } ?: Auto
    }
}

enum class XboxSignInCountry(val code: String, internal val address: String?) {
    Off("", null),
    Brazil("BR", "169.150.198.66"),
    Japan("JP", "138.199.21.239"),
    SouthKorea("KR", "121.125.60.151"),
    Poland("PL", "45.134.212.66"),
    UnitedStates("US", "143.244.47.65");

    companion object {
        fun from(code: String?) = entries.firstOrNull { it.code == code } ?: Off
    }
}

data class XboxRouting(
    val region: XboxRegion = XboxRegion.Auto,
    val country: XboxSignInCountry = XboxSignInCountry.Off,
)

@Composable
internal fun XboxRegionRows(selected: XboxRouting, enabled: Boolean, onSelect: (XboxRouting) -> Unit) {
    val locale = LocalConfiguration.current.locales[0]
    val off = stringResource(R.string.xbox_bypass_off)
    fun label(country: XboxSignInCountry) = if (country == XboxSignInCountry.Off) off
        else java.util.Locale.Builder().setRegion(country.code).build().getDisplayCountry(locale)
    ChoiceMenuRow(
        label = stringResource(R.string.xbox_bypass),
        options = XboxSignInCountry.entries.map { ChoiceMenuOption(value = it.code, label = label(it)) },
        selectedValue = selected.country.code,
        selectedLabel = label(selected.country),
        enabled = enabled,
        onSelect = { onSelect(selected.copy(country = XboxSignInCountry.from(it))) },
    )
    Text(
        stringResource(R.string.xbox_bypass_hint),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    ChoiceMenuRow(
        label = stringResource(R.string.xbox_region),
        description = stringResource(R.string.xbox_region_hint),
        options = XboxRegion.entries.map { ChoiceMenuOption(value = it.code, label = stringResource(it.label)) },
        selectedValue = selected.region.code,
        selectedLabel = stringResource(selected.region.label),
        enabled = enabled,
        onSelect = { onSelect(selected.copy(region = XboxRegion.from(it))) },
    )
}

@Composable
internal fun XboxRegionDialog(message: Int, current: XboxRouting, retry: (XboxRouting) -> Unit, dismiss: () -> Unit) {
    var routing by remember(current) { mutableStateOf(current) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(stringResource(R.string.xbox_name)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(stringResource(message))
                XboxRegionRows(routing, true) { routing = it }
            }
        },
        confirmButton = {
            TextButton(onClick = { retry(routing) }) { Text(stringResource(R.string.action_retry)) }
        },
        dismissButton = {
            TextButton(onClick = dismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}
