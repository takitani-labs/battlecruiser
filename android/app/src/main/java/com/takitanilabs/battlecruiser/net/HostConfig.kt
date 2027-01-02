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

/** The computers after a pairing, and the one that it was with. */
data class Paired(val hosts: List<HostConfig>, val host: HostConfig)

/**
 * A computer that this phone knew already keeps its id. All that the phone has of it goes by that id: what waits to be
 * sent, drafts, lists, places and notifications. Only the way in is new.
 */
fun List<HostConfig>.pairedWith(new: HostConfig): Paired {
    val known = firstOrNull { it.baseUrl.equals(new.baseUrl, ignoreCase = true) } ?: return Paired(this + new, new)
    val host = new.copy(id = known.id)
    return Paired(map { if (it.id == known.id) host else it }, host)
}
