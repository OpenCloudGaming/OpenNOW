package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AlertDialogDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.MenuDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties

@Composable
internal fun OpenNowDropdownMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    containerColor: Color = if (glassEnabled) Panel.copy(alpha = .96f) else MenuDefaults.containerColor,
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = if (glassEnabled) RoundedCornerShape(20.dp) else MenuDefaults.shape
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier.glassEdge(shape),
        shape = shape,
        containerColor = containerColor,
        content = content,
    )
}

@Composable
internal fun OpenNowAlertDialog(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    dismissButton: (@Composable () -> Unit)? = null,
    title: (@Composable () -> Unit)? = null,
    text: (@Composable () -> Unit)? = null,
    properties: DialogProperties = DialogProperties(),
) {
    val shape = AlertDialogDefaults.shape
    AlertDialog(
        onDismissRequest = onDismissRequest,
        confirmButton = confirmButton,
        modifier = modifier.glassSurface(shape),
        shape = shape,
        containerColor = if (glassEnabled) Color(0x9920272e) else AlertDialogDefaults.containerColor,
        dismissButton = dismissButton,
        title = title,
        text = text,
        properties = properties,
    )
}
