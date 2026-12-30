package com.takitanilabs.battlecruiser.net

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable

@Immutable
@Serializable
data class HostConfig(
    val id: String,
    val baseUrl: String,
    val label: String,
    val cookieName: String,
    val token: String,
    val secret: String,
    val pairedAt: Long,
) {
    /** Exact `Origin` header required by `bc-daemon`'s `Door::route`. */
    val origin: String
        get() = baseUrl.trimEnd('/')

    /** WebSocket endpoint matching `baseUrl` (`https://` -> `wss://`, `http://` -> `ws://`). */
    val wsUrl: String
        get() = when {
            origin.startsWith("https://", ignoreCase = true) -> "wss://${origin.substring(8)}/talk"
            origin.startsWith("http://", ignoreCase = true) -> "ws://${origin.substring(7)}/talk"
            else -> "wss://$origin/talk"
        }

    val cookieHeader: String
        get() = "$cookieName=$token"
}
