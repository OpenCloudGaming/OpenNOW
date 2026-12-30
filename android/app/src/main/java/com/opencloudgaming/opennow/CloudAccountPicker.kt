package com.opencloudgaming.opennow

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.GenericShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog

internal val OpenNowUiState.accountActionsEnabled: Boolean
    get() = !isAndroidUpdateCheckBlockedByStream() && !partner.signingIn &&
        deviceLoginPrompt == null && launchPhase.isBlank()

internal fun SavedAccount.matchesAccount(other: SavedAccount?): Boolean =
    userId == other?.userId && providerCode == other.providerCode

internal val OpenNowUiState.cloudAccounts: List<SavedAccount>
    get() = savedAccounts.ifEmpty { listOfNotNull(activeCloudAccount) }

private val AccountHexagon = GenericShape { size, _ ->
    moveTo(size.width / 2, 0f)
    lineTo(size.width, size.height * .25f)
    lineTo(size.width, size.height * .75f)
    lineTo(size.width / 2, size.height)
    lineTo(0f, size.height * .75f)
    lineTo(0f, size.height * .25f)
    close()
}

@Composable
internal fun CloudAccountPicker(state: OpenNowUiState, onDismiss: () -> Unit, onSwitch: (SavedAccount) -> Unit) {
    val current = state.activeCloudAccount
    Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(28.dp)
        Surface(modifier = Modifier.glassEdge(shape), shape = shape, color = ProfileMenuContainerColor) {
            Column(Modifier.widthIn(max = 342.dp).verticalScroll(rememberScrollState()).padding(16.dp),
                horizontalAlignment = Alignment.CenterHorizontally) {
                Text(stringResource(R.string.account_switch_title), style = MaterialTheme.typography.titleMedium, color = TextPrimary)
                Spacer(Modifier.height(12.dp))
                val accounts = state.cloudAccounts
                // Stagger one and two cells, keeping all saved profiles reachable on short screens.
                val rows = if (accounts.size > 1 && accounts.size % 3 == 1)
                    listOf(accounts.take(1)) + accounts.drop(1).chunked(3).flatMap { it.chunked(2) }
                    else accounts.chunked(3).flatMap { it.chunked(2) }
                Column(verticalArrangement = Arrangement.spacedBy((-20).dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    rows.forEach { row ->
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            row.forEach { account ->
                                val active = account.matchesAccount(current)
                                val brand = account.brand
                                var focused by remember(account.userId, account.providerCode) { mutableStateOf(false) }
                                Surface(
                                    selected = active,
                                    onClick = {
                                        onDismiss()
                                        if (!active) onSwitch(account)
                                    },
                                    modifier = Modifier.weight(1f, fill = false).width(144.dp).height(160.dp)
                                        .onFocusChanged { focused = it.isFocused },
                                    shape = AccountHexagon,
                                    color = brand.color.copy(alpha = if (active) .23f else .09f),
                                    border = if (focused) BorderStroke(3.dp, TextPrimary) else BorderStroke(
                                        if (active) 2.dp else 1.dp, brand.color.copy(alpha = if (active) 1f else .43f)),
                                ) {
                                    Column(Modifier.fillMaxSize().padding(horizontal = 9.dp),
                                        verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                                        CloudAccountIcon(account, 36.dp, animate = false)
                                        Text(brand.title, color = brand.color, style = MaterialTheme.typography.labelSmall,
                                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        Text(account.displayName.ifBlank { account.providerCode }, color = TextPrimary,
                                            style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        if (active) Text(stringResource(R.string.common_active), color = brand.color,
                                            style = MaterialTheme.typography.labelSmall)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
