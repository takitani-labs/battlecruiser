package com.takitanilabs.battlecruiser.ui.screens

import android.Manifest
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.BuildConfig
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.AppPreferences
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.service.NotificationHelper
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.ThemeScheme
import com.takitanilabs.battlecruiser.ui.theme.paletteFor

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsSheet(
    state: UiState,
    onUpdatePrefs: ((AppPreferences) -> AppPreferences) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val prefs = state.preferences
    val sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.raised,
        contentColor = palette.text,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text("Settings", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = palette.text)

            // Theme picker
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Theme", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = palette.text2)
                for (rowSchemes in ThemeScheme.entries.chunked(3)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (scheme in rowSchemes) {
                            val selected = prefs.theme == scheme
                            val preview = paletteFor(scheme, systemDark = palette.isDark)
                            Column(
                                modifier = Modifier
                                    .weight(1f)
                                    .clip(RoundedCornerShape(10.dp))
                                    .background(preview.display)
                                    .border(
                                        width = if (selected) 2.dp else 1.dp,
                                        color = if (selected) palette.focus else palette.line,
                                        shape = RoundedCornerShape(10.dp),
                                    )
                                    .clickable { onUpdatePrefs { it.copy(theme = scheme) } }
                                    .padding(10.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.primary))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.done))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.ask))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.title))
                                }
                                Text(
                                    text = scheme.label,
                                    color = preview.text,
                                    fontSize = 12.sp,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                )
                            }
                        }
                    }
                }
            }

            // Text size stepper (matches desktop's +/- size step)
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column(Modifier.weight(1f)) {
                    Text("Text size", fontSize = 15.sp, fontWeight = FontWeight.Medium, color = palette.text)
                    Text("Conversation, composer and code", fontSize = 12.sp, color = palette.text2)
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedButton(
                        onClick = { onUpdatePrefs { it.copy(proseSp = (it.proseSp - 1).coerceAtLeast(12)) } },
                        enabled = prefs.proseSp > 12,
                        shape = RoundedCornerShape(8.dp),
                        modifier = Modifier.heightIn(min = 44.dp),
                    ) {
                        Text("−", fontSize = 18.sp, color = palette.text)
                    }
                    Text(
                        text = "${prefs.proseSp} sp",
                        fontSize = 14.sp,
                        fontWeight = FontWeight.Medium,
                        color = palette.text,
                    )
                    OutlinedButton(
                        onClick = { onUpdatePrefs { it.copy(proseSp = (it.proseSp + 1).coerceAtMost(20)) } },
                        enabled = prefs.proseSp < 20,
                        shape = RoundedCornerShape(8.dp),
                        modifier = Modifier.heightIn(min = 44.dp),
                    ) {
                        Text("+", fontSize = 18.sp, color = palette.text)
                    }
                }
            }

            HorizontalDivider(color = palette.line)

            SettingSwitchRow(
                title = "Your messages as bubbles",
                subtitle = "Turn off to show your messages across the full width",
                checked = prefs.bubbleMessages,
                onCheckedChange = { v -> onUpdatePrefs { it.copy(bubbleMessages = v) } },
            )

            SettingSwitchRow(
                title = "Group threads by project",
                subtitle = "Foldable sections in the thread list",
                checked = prefs.groupByProject,
                onCheckedChange = { v -> onUpdatePrefs { it.copy(groupByProject = v) } },
            )

            HorizontalDivider(color = palette.line)

            val connected = state.linkState as? LinkState.Connected
            val daemonBuild = connected?.daemonBuild
            val activeProto = connected?.daemonProto ?: Protocol.PROTO
            Text(
                text = buildString {
                    append("Battlecruiser Android ${BuildConfig.VERSION_NAME} · protocol v$activeProto")
                    if (!daemonBuild.isNullOrBlank()) append(" · daemon $daemonBuild")
                },
                color = palette.text3,
                fontSize = 12.sp,
            )

            Spacer(Modifier.height(12.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NotificationsSheet(
    state: UiState,
    onUpdatePrefs: ((AppPreferences) -> AppPreferences) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current
    val prefs = state.preferences
    val sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden)
    var permissionDenied by remember { mutableStateOf(false) }

    val notifPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            permissionDenied = false
            onUpdatePrefs { it.copy(backgroundService = true) }
        } else {
            permissionDenied = true
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.raised,
        contentColor = palette.text,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("Notifications", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = palette.text)

            SettingSwitchRow(
                title = "Live background connection",
                subtitle = "Keeps a direct Tailscale WebSocket open for instant alerts and inline replies without Google push relays.",
                checked = prefs.backgroundService,
                onCheckedChange = { enable ->
                    if (!enable) {
                        onUpdatePrefs { it.copy(backgroundService = false) }
                    } else if (NotificationHelper.hasPermission(context)) {
                        permissionDenied = false
                        onUpdatePrefs { it.copy(backgroundService = true) }
                    } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    } else {
                        onUpdatePrefs { it.copy(backgroundService = true) }
                    }
                },
            )

            HorizontalDivider(color = palette.line)

            SettingSwitchRow(
                title = "When an agent needs you",
                subtitle = "High-priority alert for approvals and questions",
                checked = prefs.notifyAsks,
                onCheckedChange = { v -> onUpdatePrefs { it.copy(notifyAsks = v) } },
            )

            SettingSwitchRow(
                title = "When an agent is done",
                subtitle = "Completed, failed, or rate-limited turns",
                checked = prefs.notifyEnds,
                onCheckedChange = { v -> onUpdatePrefs { it.copy(notifyEnds = v) } },
            )

            if (permissionDenied) {
                Text(
                    text = "Notifications are blocked. Allow them for Battlecruiser in Android app settings.",
                    color = palette.fault,
                    fontSize = 13.sp,
                )
            }

            OutlinedButton(
                onClick = {
                    val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                        putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                    }
                    runCatching { context.startActivity(intent) }
                },
                shape = RoundedCornerShape(8.dp),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            ) {
                Text("Android notification channels", color = palette.text)
            }

            Spacer(Modifier.height(8.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ComputersSheet(
    state: UiState,
    onSelectHost: (String) -> Unit,
    onPairNew: () -> Unit,
    onRemoveHost: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val uriHandler = LocalUriHandler.current
    val sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.raised,
        contentColor = palette.text,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Computers", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = palette.text)

            for (host in state.hosts) {
                val active = host.id == state.activeHost?.id
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (active) palette.selected else palette.display)
                        .border(1.dp, if (active) palette.focus else palette.line, RoundedCornerShape(10.dp))
                        .clickable { onSelectHost(host.id) }
                        .padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        imageVector = if (active) Icons.Rounded.Check else Icons.Rounded.Computer,
                        contentDescription = null,
                        tint = if (active) palette.primary else palette.text2,
                        modifier = Modifier.size(18.dp),
                    )
                    Column(Modifier.weight(1f)) {
                        Text(host.label, color = palette.text, fontWeight = FontWeight.Medium, fontSize = 15.sp)
                        Text(host.baseUrl, color = palette.text3, fontSize = 12.sp)
                    }
                    IconButton(onClick = { runCatching { uriHandler.openUri(host.baseUrl) } }) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.OpenInNew,
                            contentDescription = "Open web PWA in browser",
                            tint = palette.text2,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    IconButton(onClick = { onRemoveHost(host.id) }) {
                        Icon(
                            imageVector = Icons.Rounded.DeleteOutline,
                            contentDescription = "Remove computer",
                            tint = palette.fault,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }

            Button(
                onClick = onPairNew,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = palette.primary,
                    contentColor = palette.onPrimary,
                ),
            ) {
                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.size(6.dp))
                Text("Pair another computer")
            }

            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun SettingSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, color = palette.text, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = palette.text2, fontSize = 12.sp, lineHeight = 17.sp)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}
