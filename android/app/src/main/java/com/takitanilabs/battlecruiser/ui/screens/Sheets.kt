package com.takitanilabs.battlecruiser.ui.screens

import android.Manifest
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Remove
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.BuildConfig
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.AppPreferences
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.service.NotificationHelper
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.TabularNumbers
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.ThemeScheme
import com.takitanilabs.battlecruiser.ui.theme.paletteFor

@Composable
fun SettingsSheet(
    state: UiState,
    onUpdatePrefs: ((AppPreferences) -> AppPreferences) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val prefs = state.preferences

    AppSheet(title = "Settings", onDismiss = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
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
                                    .clip(RoundedCornerShape(12.dp))
                                    .background(preview.display)
                                    .border(
                                        width = if (selected) 2.dp else 1.dp,
                                        color = if (selected) palette.focus else palette.edge,
                                        shape = RoundedCornerShape(12.dp),
                                    )
                                    .selectable(selected = selected, role = Role.RadioButton) {
                                        onUpdatePrefs { it.copy(theme = scheme) }
                                    }
                                    .heightIn(min = 56.dp)
                                    .padding(12.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.primary))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.done))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.ask))
                                    Box(Modifier.size(10.dp).clip(CircleShape).background(preview.title))
                                }
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = scheme.label,
                                        color = preview.text,
                                        fontSize = 13.sp,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    if (selected) {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = null,
                                            tint = preview.text,
                                            modifier = Modifier.size(14.dp),
                                        )
                                    }
                                }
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
                    Text("Conversation, composer and code", fontSize = 13.sp, color = palette.text2)
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    BarButton(
                        icon = Icons.Rounded.Remove,
                        label = "Smaller text",
                        onClick = { onUpdatePrefs { it.copy(proseSp = (it.proseSp - 1).coerceAtLeast(12)) } },
                        enabled = prefs.proseSp > 12,
                        tint = palette.text,
                    )
                    Text(
                        text = "${prefs.proseSp} sp",
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium,
                        color = palette.text,
                        style = TabularNumbers,
                    )
                    BarButton(
                        icon = Icons.Rounded.Add,
                        label = "Larger text",
                        onClick = { onUpdatePrefs { it.copy(proseSp = (it.proseSp + 1).coerceAtMost(20)) } },
                        enabled = prefs.proseSp < 20,
                        tint = palette.text,
                    )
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
                title = "Show conversation tabs",
                subtitle = "The open threads of a project in a row above the conversation",
                checked = prefs.conversationTabs,
                onCheckedChange = { v -> onUpdatePrefs { it.copy(conversationTabs = v) } },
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
        }
    }
}

@Composable
fun NotificationsSheet(
    state: UiState,
    onUpdatePrefs: ((AppPreferences) -> AppPreferences) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current
    val prefs = state.preferences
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

    AppSheet(title = "Notifications", onDismiss = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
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
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            ) {
                Text("Android notification channels", color = palette.text)
            }
        }
    }
}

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

    AppSheet(title = "Computers", onDismiss = onDismiss) { sheet ->
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            for (host in state.hosts) {
                val active = host.id == state.activeHost?.id
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(if (active) palette.selected else palette.raised)
                        .border(1.dp, if (active) palette.focus else palette.line, RoundedCornerShape(12.dp))
                        .selectable(selected = active, role = Role.RadioButton) {
                            onSelectHost(host.id)
                            sheet.close()
                        }
                        .heightIn(min = 60.dp)
                        .padding(start = 12.dp, end = 4.dp),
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
                        Text(
                            text = host.baseUrl,
                            color = palette.text3,
                            fontSize = 12.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    BarButton(
                        icon = Icons.AutoMirrored.Rounded.OpenInNew,
                        label = "Open ${host.label} in the browser",
                        onClick = { runCatching { uriHandler.openUri(host.baseUrl) } },
                    )
                    BarButton(
                        icon = Icons.Rounded.DeleteOutline,
                        label = "Remove ${host.label}",
                        onClick = { onRemoveHost(host.id) },
                        tint = palette.fault,
                    )
                }
            }

            Button(
                onClick = onPairNew,
                shape = RoundedCornerShape(12.dp),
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
            .toggleable(value = checked, role = Role.Switch, onValueChange = onCheckedChange)
            .heightIn(min = 56.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, color = palette.text, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = palette.text2, fontSize = 13.sp, lineHeight = 18.sp)
        }
        Switch(checked = checked, onCheckedChange = null)
    }
}
