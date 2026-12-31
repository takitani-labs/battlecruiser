package com.takitanilabs.battlecruiser.ui.screens

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.FlashOff
import androidx.compose.material.icons.rounded.FlashOn
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.takitanilabs.battlecruiser.net.HostConfig
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.net.PairingClient
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.launch
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

@Composable
fun PairScreen(
    initialAddress: String,
    authExpired: Boolean,
    canDismiss: Boolean,
    existingHosts: List<HostConfig>,
    onDismiss: () -> Unit,
    onSelectExisting: (String) -> Unit,
    onPair: suspend (address: String, code: String) -> PairOutcome,
) {
    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current

    var address by remember(initialAddress) { mutableStateOf(initialAddress) }
    var code by remember(initialAddress) { mutableStateOf("") }
    var scanning by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    fun submit(addr: String = address, pairCode: String = code) {
        if (busy) return
        scope.launch {
            busy = true
            error = null
            when (val res = onPair(addr, pairCode)) {
                is PairOutcome.Success -> {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                }
                is PairOutcome.Failure -> {
                    error = res.message
                }
            }
            busy = false
        }
    }

    // Auto-pair if launched via deep link with embedded code.
    LaunchedEffect(initialAddress) {
        if (initialAddress.contains('#')) {
            val parsed = PairingClient.parseTarget(initialAddress)
            if (parsed?.code != null) {
                address = parsed.baseUrl
                code = parsed.code
                submit(parsed.baseUrl, parsed.code)
            }
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            scanning = true
            error = null
        } else {
            error = "Camera permission is off. Allow it in Android settings or enter the address and code below."
        }
    }

    if (scanning) {
        QrScannerView(
            onScanned = { raw ->
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                scanning = false
                val parsed = PairingClient.parseTarget(raw)
                if (parsed != null) {
                    address = parsed.baseUrl
                    if (parsed.code != null) {
                        code = parsed.code
                        submit(parsed.baseUrl, parsed.code)
                    } else {
                        error = "QR code had no pairing code. Type the code shown on your computer."
                    }
                } else {
                    error = "That QR code is not a Battlecruiser pairing link."
                }
            },
            onClose = { scanning = false },
        )
        return
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (canDismiss) {
                    IconButton(onClick = onDismiss) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                            contentDescription = "Back",
                            tint = palette.text,
                        )
                    }
                }
                Text(
                    text = "Pair with Battlecruiser",
                    fontSize = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                )
            }
        }

        if (authExpired) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(palette.faultGround)
                    .padding(12.dp),
            ) {
                Text(
                    text = "This phone was forgotten or lost its pairing secret. Pair again from Battlecruiser on your computer.",
                    color = palette.fault,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                )
            }
        }

        Text(
            text = "Turn on Tailscale on this phone, open Phone access (Ctrl+Shift+P) on your computer, and scan the QR code.",
            color = palette.text2,
            fontSize = 14.sp,
            lineHeight = 21.sp,
        )

        Button(
            onClick = {
                val hasCam = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                    PackageManager.PERMISSION_GRANTED
                if (hasCam) {
                    scanning = true
                    error = null
                } else {
                    cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                }
            },
            enabled = !busy,
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp),
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = palette.primary,
                contentColor = palette.onPrimary,
            ),
        ) {
            Icon(
                imageVector = Icons.Rounded.QrCodeScanner,
                contentDescription = null,
                modifier = Modifier.size(20.dp),
            )
            Spacer(Modifier.size(8.dp))
            Text("Scan QR code", fontSize = 15.sp, fontWeight = FontWeight.Medium)
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(palette.display)
                .border(1.dp, palette.line, RoundedCornerShape(12.dp))
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Or enter manually",
                color = palette.text2,
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
            )

            OutlinedTextField(
                value = address,
                onValueChange = { raw ->
                    if (raw.contains('#')) {
                        val parsed = PairingClient.parseTarget(raw)
                        if (parsed != null) {
                            address = parsed.baseUrl
                            if (parsed.code != null) code = parsed.code
                            return@OutlinedTextField
                        }
                    }
                    address = raw
                },
                label = { Text("Computer Tailscale address") },
                placeholder = { Text("desk.tail1234.ts.net:7447", color = palette.text3) },
                singleLine = true,
                enabled = !busy,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Uri,
                    imeAction = ImeAction.Next,
                ),
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(8.dp),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = palette.focus,
                    unfocusedBorderColor = palette.line,
                    focusedTextColor = palette.text,
                    unfocusedTextColor = palette.text,
                ),
            )

            OutlinedTextField(
                value = code,
                onValueChange = { input ->
                    val stripped = input.filter { it.isLetterOrDigit() }.uppercase().take(8)
                    code = if (stripped.length > 4) {
                        "${stripped.substring(0, 4)}-${stripped.substring(4)}"
                    } else {
                        stripped
                    }
                },
                label = { Text("Pairing code") },
                placeholder = { Text("7KQ2-MX4P", color = palette.text3) },
                singleLine = true,
                enabled = !busy,
                textStyle = TextStyle(
                    fontFamily = JetBrainsMonoFontFamily,
                    fontSize = 20.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    letterSpacing = 2.sp,
                ),
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.Characters,
                    autoCorrectEnabled = false,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(onDone = { submit() }),
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(8.dp),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = palette.focus,
                    unfocusedBorderColor = palette.line,
                    focusedTextColor = palette.text,
                    unfocusedTextColor = palette.text,
                ),
            )

            OutlinedButton(
                onClick = { submit() },
                enabled = !busy && address.isNotBlank() && code.filter { it.isLetterOrDigit() }.length >= 6,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp),
                shape = RoundedCornerShape(8.dp),
            ) {
                Text(
                    text = if (busy) "Pairing…" else "Pair",
                    color = palette.text,
                    fontWeight = FontWeight.Medium,
                )
            }

            if (!error.isNullOrBlank()) {
                Text(
                    text = error.orEmpty(),
                    color = palette.fault,
                    fontSize = 13.sp,
                    lineHeight = 19.sp,
                )
            }
        }

        if (existingHosts.isNotEmpty() && !canDismiss) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "Other paired computers",
                    color = palette.text2,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                )
                for (host in existingHosts) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(palette.display)
                            .border(1.dp, palette.line, RoundedCornerShape(10.dp))
                            .clickable { onSelectExisting(host.id) }
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Computer,
                            contentDescription = null,
                            tint = palette.text2,
                            modifier = Modifier.size(18.dp),
                        )
                        Column(Modifier.weight(1f)) {
                            Text(host.label, color = palette.text, fontWeight = FontWeight.Medium)
                            Text(host.baseUrl, color = palette.text3, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun QrScannerView(
    onScanned: (String) -> Unit,
    onClose: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val executor = remember { Executors.newSingleThreadExecutor() }
    val handled = remember { AtomicBoolean(false) }
    var camera by remember { mutableStateOf<Camera?>(null) }
    var torchOn by remember { mutableStateOf(false) }

    val reader = remember {
        MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                ),
            )
        }
    }

    DisposableEffect(Unit) {
        onDispose { executor.shutdown() }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black),
    ) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ctx ->
                val previewView = PreviewView(ctx).apply {
                    implementationMode = PreviewView.ImplementationMode.COMPATIBLE
                }
                val providerFuture = ProcessCameraProvider.getInstance(ctx)
                providerFuture.addListener(
                    {
                        val provider = runCatching { providerFuture.get() }.getOrNull() ?: return@addListener
                        val preview = Preview.Builder().build().also {
                            it.surfaceProvider = previewView.surfaceProvider
                        }
                        val analysis = ImageAnalysis.Builder()
                            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                            .build()
                        analysis.setAnalyzer(executor) { proxy ->
                            decodeQrFromProxy(proxy, reader)?.let { text ->
                                if (handled.compareAndSet(false, true)) {
                                    previewView.post { onScanned(text) }
                                }
                            }
                        }
                        runCatching {
                            provider.unbindAll()
                            camera = provider.bindToLifecycle(
                                lifecycleOwner,
                                CameraSelector.DEFAULT_BACK_CAMERA,
                                preview,
                                analysis,
                            )
                        }
                    },
                    ContextCompat.getMainExecutor(ctx),
                )
                previewView
            },
        )

        // Crisp viewfinder reticle.
        Canvas(modifier = Modifier.fillMaxSize()) {
            val side = minOf(size.width, size.height) * 0.66f
            val left = (size.width - side) / 2f
            val top = (size.height - side) / 2f
            val right = left + side
            val bottom = top + side
            val corner = side * 0.14f
            val stroke = 4.dp.toPx()
            val color = Color(0xFF7AA2F7)

            fun cornerLines(x: Float, y: Float, dx: Float, dy: Float) {
                drawLine(color, Offset(x, y), Offset(x + dx, y), stroke, StrokeCap.Round)
                drawLine(color, Offset(x, y), Offset(x, y + dy), stroke, StrokeCap.Round)
            }
            cornerLines(left, top, corner, corner)
            cornerLines(right, top, -corner, corner)
            cornerLines(left, bottom, corner, -corner)
            cornerLines(right, bottom, -corner, -corner)
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(12.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(
                onClick = onClose,
                modifier = Modifier
                    .clip(RoundedCornerShape(24.dp))
                    .background(Color(0x9908090D)),
            ) {
                Icon(Icons.Rounded.Close, contentDescription = "Close scanner", tint = Color.White)
            }
            IconButton(
                onClick = {
                    val next = !torchOn
                    torchOn = next
                    camera?.cameraControl?.enableTorch(next)
                },
                modifier = Modifier
                    .clip(RoundedCornerShape(24.dp))
                    .background(Color(0x9908090D)),
            ) {
                Icon(
                    imageVector = if (torchOn) Icons.Rounded.FlashOff else Icons.Rounded.FlashOn,
                    contentDescription = if (torchOn) "Turn off flashlight" else "Turn on flashlight",
                    tint = Color.White,
                )
            }
        }

        Text(
            text = "Point at the QR code in Battlecruiser (Ctrl+Shift+P)",
            color = Color.White,
            fontSize = 14.sp,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(24.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(Color(0xAA08090D))
                .padding(horizontal = 16.dp, vertical = 10.dp),
        )
    }
}

private fun decodeQrFromProxy(proxy: ImageProxy, reader: MultiFormatReader): String? {
    return try {
        val plane = proxy.planes.firstOrNull() ?: return null
        val buffer = plane.buffer
        val rowStride = plane.rowStride
        val width = proxy.width
        val height = proxy.height
        val yBytes = ByteArray(width * height)
        if (rowStride == width) {
            buffer.get(yBytes)
        } else {
            val rowBuf = ByteArray(rowStride)
            for (y in 0 until height) {
                val toRead = minOf(rowStride, buffer.remaining())
                buffer.get(rowBuf, 0, toRead)
                System.arraycopy(rowBuf, 0, yBytes, y * width, width)
            }
        }
        val source = PlanarYUVLuminanceSource(yBytes, width, height, 0, 0, width, height, false)
        val bitmap = BinaryBitmap(HybridBinarizer(source))
        reader.decodeWithState(bitmap).text
    } catch (_: Throwable) {
        null
    } finally {
        reader.reset()
        proxy.close()
    }
}
