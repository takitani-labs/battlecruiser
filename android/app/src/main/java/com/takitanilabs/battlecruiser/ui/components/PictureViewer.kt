package com.takitanilabs.battlecruiser.ui.components

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

@Composable
fun PictureThumb(
    picture: Picture,
    peekCached: (String, Boolean) -> Bitmap?,
    loadBitmap: suspend (String, Boolean) -> Bitmap?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = BattlecruiserTheme.palette
    var bitmap by remember(picture.id) { mutableStateOf(peekCached(picture.id, true)) }

    LaunchedEffect(picture.id) {
        if (bitmap == null) {
            bitmap = loadBitmap(picture.id, true)
        }
    }

    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = modifier
            .height(140.dp)
            .widthIn(min = 96.dp, max = 240.dp)
            .clip(shape)
            .background(palette.well)
            .border(1.dp, palette.line, shape)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        val bmp = bitmap
        if (bmp != null) {
            Image(
                bitmap = bmp.asImageBitmap(),
                contentDescription = "Attached picture",
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            Text(
                text = Formatter.bytes(picture.bytes),
                color = palette.text3,
                fontSize = 12.sp,
                modifier = Modifier.padding(12.dp),
            )
        }
    }
}

@Composable
fun FullScreenPictureDialog(
    picture: Picture,
    peekCached: (String, Boolean) -> Bitmap?,
    loadBitmap: suspend (String, Boolean) -> Bitmap?,
    onDismiss: () -> Unit,
) {
    var bitmap by remember(picture.id) {
        mutableStateOf(peekCached(picture.id, false) ?: peekCached(picture.id, true))
    }
    var loadingFull by remember(picture.id) { mutableStateOf(peekCached(picture.id, false) == null) }
    var failed by remember(picture.id) { mutableStateOf(false) }

    LaunchedEffect(picture.id) {
        if (loadingFull) {
            val loaded = loadBitmap(picture.id, false)
            if (loaded != null) {
                bitmap = loaded
                failed = false
            } else if (bitmap == null) {
                failed = true
            }
            loadingFull = false
        }
    }

    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    val transformState = rememberTransformableState { _, zoomChange, panChange, _ ->
        val nextScale = (scale * zoomChange).coerceIn(1f, 5f)
        scale = nextScale
        offset = if (nextScale > 1.01f) offset + panChange else Offset.Zero
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Color(0xF208090D))
                .pointerInput(Unit) {
                    detectTapGestures(
                        onDoubleTap = {
                            if (scale > 1.2f) {
                                scale = 1f
                                offset = Offset.Zero
                            } else {
                                scale = 2.5f
                            }
                        },
                    )
                },
        ) {
            val bmp = bitmap
            if (bmp != null) {
                Image(
                    bitmap = bmp.asImageBitmap(),
                    contentDescription = "Full size picture",
                    contentScale = ContentScale.Fit,
                    modifier = Modifier
                        .fillMaxSize()
                        .transformable(state = transformState)
                        .graphicsLayer(
                            scaleX = scale,
                            scaleY = scale,
                            translationX = offset.x,
                            translationY = offset.y,
                        ),
                )
            } else if (failed) {
                Text(
                    text = "The picture did not arrive. Try again.",
                    color = Color(0xFFDDE2F1),
                    modifier = Modifier.align(Alignment.Center),
                )
            } else {
                Text(
                    text = "Loading ${Formatter.bytes(picture.bytes)}",
                    color = Color(0xFFAEB5CA),
                    modifier = Modifier.align(Alignment.Center),
                )
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                val meta = buildList {
                    if (picture.width > 0 && picture.height > 0) add("${picture.width} × ${picture.height}")
                    add(Formatter.bytes(picture.bytes))
                    if (loadingFull) add("Loading full")
                }.joinToString(" · ")
                Text(text = meta, color = Color(0xFFDDE2F1), fontSize = 13.sp)
                IconButton(onClick = onDismiss) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "Close picture",
                        tint = Color(0xFFDDE2F1),
                        modifier = Modifier.size(24.dp),
                    )
                }
            }
        }
    }
}
