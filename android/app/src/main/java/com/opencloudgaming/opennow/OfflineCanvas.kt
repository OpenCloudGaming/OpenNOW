package com.opencloudgaming.opennow

import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.HideImage
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.CachePolicy

@Composable
internal fun CanvasCancel(onDismiss: () -> Unit) {
    IconButton(onClick = onDismiss) {
        Icon(Icons.Rounded.Close, stringResource(R.string.touch_editor_cancel))
    }
}

/** A local, temporary reference layer. The image never becomes part of a saved or shared layout. */
@Composable
internal fun OfflineCanvas(
    onDismiss: () -> Unit,
    content: @Composable BoxScope.(@Composable () -> Unit) -> Unit,
) {
    val context = LocalContext.current
    var image by rememberSaveable { mutableStateOf<Uri?>(null) }
    val picker = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        if (uri?.scheme == "content") image = uri
    }
    Dialog(onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        // Only this dialog is immersive. Closing it returns to the activity's existing bar policy.
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        LaunchedEffect(window) { window?.let { applyOpenNowSystemBars(it, immersive = true) } }
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
            image?.let { source ->
                val request = remember(source, context) {
                    ImageRequest.Builder(context).data(source)
                        .memoryCachePolicy(CachePolicy.DISABLED).diskCachePolicy(CachePolicy.DISABLED)
                        .networkCachePolicy(CachePolicy.DISABLED).build()
                }
                AsyncImage(model = request, contentDescription = null, modifier = Modifier.fillMaxSize(),
                    contentScale = ContentScale.Fit,
                    onError = {
                        if (image == source) {
                            image = null
                            Toast.makeText(context, R.string.overlay_file_error, Toast.LENGTH_SHORT).show()
                        }
                    })
            }
            content {
                IconButton(onClick = {
                    if (image == null) picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly))
                    else image = null
                }) {
                    if (image == null) Icon(Icons.Rounded.Image, stringResource(R.string.overlay_screenshot))
                    else Icon(Icons.Rounded.HideImage, stringResource(R.string.overlay_clear))
                }
            }
        }
    }
}
