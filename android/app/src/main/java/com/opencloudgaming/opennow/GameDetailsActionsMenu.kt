package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.automirrored.outlined.AddToHomeScreen
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

@Composable
internal fun GameDetailsActionsMenu(
    game: GameInfo,
    favorite: Boolean,
    onFavorite: () -> Unit,
    defaultVariantId: String?,
    allowHomeShortcut: Boolean,
    removeEnabled: Boolean,
    removeLabel: String?,
    removeConfirmationText: String?,
    onRemove: (() -> Unit)?,
    modifier: Modifier = Modifier,
    onChooseLayout: (() -> Unit)? = null,
    onAddToLibrary: (() -> Unit)? = null,
    hidden: Boolean = false,
    onToggleHidden: (() -> Unit)? = null,
) {
    var expanded by remember(game.id) { mutableStateOf(false) }
    var confirmOpen by remember(game.id, removeLabel) { mutableStateOf(false) }
    val shortcut = if (allowHomeShortcut) gameHomeShortcutAction(game, defaultVariantId) else null
    val label = stringResource(R.string.game_more_actions)
    val accent = MaterialTheme.colorScheme.primary
    Box(modifier) {
        if (LocalSpaceUiPresentation.current) {
            SpaceIconButton(Icons.Filled.MoreHoriz, label, Modifier.spaceDetailsHeroAction(), size = 52.dp) {
                expanded = true
            }
        } else {
            var focused by remember { mutableStateOf(false) }
            IconButton(
                onClick = { expanded = true },
                modifier = Modifier
                    .size(48.dp)
                    .onFocusChanged { focused = it.isFocused }
                    .glassEdge(CircleShape, glassEnabled && !focused && !LocalAbsoluteCinemaEffects.current)
                    .background(Color.Black.copy(alpha = 0.58f), CircleShape)
                    .then(when {
                        focused -> Modifier.border(2.dp, accent, CircleShape)
                        LocalAbsoluteCinemaEffects.current -> Modifier.border(1.dp, accent, CircleShape)
                        else -> Modifier
                    }),
            ) {
                Icon(Icons.Filled.MoreHoriz, contentDescription = label, tint = TextPrimary)
            }
        }
        OpenNowDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            if (onAddToLibrary != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.boosteroid_add_game)) },
                    leadingIcon = { Icon(Icons.Outlined.Add, contentDescription = null) },
                    onClick = {
                        expanded = false
                        onAddToLibrary()
                    },
                )
            }
            if (onChooseLayout != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.game_touch_layouts)) },
                    leadingIcon = { Icon(Icons.Outlined.SportsEsports, contentDescription = null) },
                    onClick = {
                        expanded = false
                        onChooseLayout()
                    },
                )
            }
            if (shortcut != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.game_shortcut_add_to_home_screen)) },
                    leadingIcon = { Icon(Icons.AutoMirrored.Outlined.AddToHomeScreen, contentDescription = null) },
                    enabled = shortcut.enabled,
                    onClick = {
                        expanded = false
                        shortcut.onClick()
                    },
                )
            }
            DropdownMenuItem(
                text = { Text(stringResource(if (favorite) R.string.game_remove_bookmark else R.string.game_bookmark)) },
                leadingIcon = {
                    Icon(
                        painterResource(if (favorite) R.drawable.ic_save_filled else R.drawable.ic_save),
                        contentDescription = null,
                        tint = if (favorite) accent else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
                onClick = {
                    expanded = false
                    onFavorite()
                },
            )
            if (onToggleHidden != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(if (hidden) R.string.game_show_in_library else R.string.game_hide_from_library)) },
                    leadingIcon = {
                        Icon(if (hidden) Icons.Outlined.Visibility else Icons.Outlined.VisibilityOff, contentDescription = null)
                    },
                    onClick = {
                        expanded = false
                        onToggleHidden()
                    },
                )
            }
            if (removeLabel != null && onRemove != null) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.game_delete)) },
                    leadingIcon = {
                        if (removeEnabled) {
                            Icon(Icons.Outlined.DeleteOutline, contentDescription = null, tint = MaterialTheme.colorScheme.error)
                        } else {
                            CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                        }
                    },
                    enabled = removeEnabled,
                    onClick = {
                        expanded = false
                        confirmOpen = true
                    },
                )
            }
        }
    }
    if (confirmOpen && removeLabel != null && onRemove != null) {
        OpenNowAlertDialog(
            onDismissRequest = { confirmOpen = false },
            title = { Text(stringResource(R.string.store_remove_confirm_title)) },
            text = { Text(removeConfirmationText ?: removeLabel) },
            confirmButton = {
                TextButton(enabled = removeEnabled, onClick = {
                    confirmOpen = false
                    onRemove()
                }) {
                    Text(stringResource(R.string.library_remove_local_app_confirm))
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}
