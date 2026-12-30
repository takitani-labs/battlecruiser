package com.takitanilabs.battlecruiser.net

import com.takitanilabs.battlecruiser.BuildConfig
import com.takitanilabs.battlecruiser.proto.Protocol
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.util.UUID
import javax.net.ssl.SSLException

data class ParsedPairTarget(
    val baseUrl: String,
    val label: String,
    val code: String?,
)

sealed interface PairOutcome {
    data class Success(val host: HostConfig) : PairOutcome
    data class Failure(val message: String) : PairOutcome
}

class PairingClient(private val http: OkHttpClient) {
    companion object {
        private val CODE_IN_FRAGMENT = Regex("""([A-Za-z0-9]{4}-?[A-Za-z0-9]{4})\s*$""")
        private val PLAIN_TEXT = "text/plain; charset=utf-8".toMediaType()

        fun userAgent(): String = "Battlecruiser-Android/${BuildConfig.VERSION_NAME} (Android)"

        /**
         * Parses a QR code (`https://desk.tail1234.ts.net:7447/#7KQ2-MX4P`) or a manually typed address
         * (`desk.tail1234.ts.net`, `https://desk.tail1234.ts.net:7447`, `http://127.0.0.1:8080`).
         */
        fun parseTarget(rawAddress: String, rawCode: String = ""): ParsedPairTarget? {
            val trimmed = rawAddress.trim()
            if (trimmed.isEmpty()) return null

            val hashIdx = trimmed.indexOf('#')
            val beforeHash = if (hashIdx >= 0) trimmed.substring(0, hashIdx).trim() else trimmed
            val fragment = if (hashIdx >= 0) trimmed.substring(hashIdx + 1).trim() else ""
            val fragmentCode = CODE_IN_FRAGMENT.find(fragment)?.groupValues?.getOrNull(1)
            val effectiveCode = normalizeCode(rawCode.ifBlank { fragmentCode.orEmpty() })

            val withScheme = when {
                beforeHash.startsWith("https://", ignoreCase = true) -> beforeHash
                beforeHash.startsWith("http://", ignoreCase = true) -> beforeHash
                beforeHash.startsWith("battlecruiser://", ignoreCase = true) ->
                    "https://${beforeHash.substring("battlecruiser://".length)}"
                else -> "https://$beforeHash"
            }

            val parsed = withScheme.toHttpUrlOrNull() ?: return null
            val isLoopback = parsed.host == "127.0.0.1" || parsed.host == "localhost" || parsed.host == "10.0.2.2"
            if (parsed.scheme != "https" && !isLoopback) return null

            val explicitPort = beforeHash.substringAfter("://", beforeHash)
                .substringBefore('/')
                .substringAfter(']', beforeHash.substringAfter("://", beforeHash).substringBefore('/'))
                .contains(':')
            val port = if (explicitPort) parsed.port else Protocol.DEFAULT_PORT
            val baseUrl = "${parsed.scheme}://${parsed.host}:$port"
            val label = parsed.host.substringBefore('.').ifBlank { parsed.host }
            return ParsedPairTarget(
                baseUrl = baseUrl,
                label = label,
                code = effectiveCode.takeIf { it.isNotEmpty() },
            )
        }

        fun normalizeCode(raw: String): String {
            val clean = raw.filter { it.isLetterOrDigit() }.uppercase()
            return if (clean.length == 8) "${clean.substring(0, 4)}-${clean.substring(4)}" else raw.trim().uppercase()
        }

        internal fun parseSetCookie(headers: List<String>): Pair<String, String>? {
            for (header in headers) {
                val firstPart = header.substringBefore(';').trim()
                val eq = firstPart.indexOf('=')
                if (eq > 0 && eq < firstPart.length - 1) {
                    val name = firstPart.substring(0, eq).trim()
                    val value = firstPart.substring(eq + 1).trim()
                    if (name.startsWith("__Host-battlecruiser-") || name == "preview") {
                        return name to value
                    }
                }
            }
            // Fallback to first valid cookie if name format changes in a future daemon.
            for (header in headers) {
                val firstPart = header.substringBefore(';').trim()
                val eq = firstPart.indexOf('=')
                if (eq > 0 && eq < firstPart.length - 1) {
                    return firstPart.substring(0, eq).trim() to firstPart.substring(eq + 1).trim()
                }
            }
            return null
        }
    }

    suspend fun pair(baseUrl: String, label: String, code: String): PairOutcome = withContext(Dispatchers.IO) {
        val origin = baseUrl.trimEnd('/')
        val normalizedCode = normalizeCode(code)
        if (normalizedCode.filter { it.isLetterOrDigit() }.length < 6) {
            return@withContext PairOutcome.Failure("Enter the 8-character pairing code from Battlecruiser.")
        }
        val request = Request.Builder()
            .url("$origin/pair")
            .header("Origin", origin)
            .header("User-Agent", userAgent())
            .post(normalizedCode.toRequestBody(PLAIN_TEXT))
            .build()

        try {
            http.newCall(request).execute().use { response ->
                val body = response.body.string().trim()
                if (!response.isSuccessful) {
                    val msg = body.ifBlank {
                        when (response.code) {
                            403 -> "This is not the code. Type it again."
                            410 -> "This code expired. Ask for a new one on your computer."
                            421 -> "This address does not match the computer's Tailscale name."
                            else -> "Pairing failed (HTTP ${response.code})."
                        }
                    }
                    return@withContext PairOutcome.Failure(msg)
                }
                val (cookieName, token) = parseSetCookie(response.headers("Set-Cookie"))
                    ?: return@withContext PairOutcome.Failure("The computer did not return a pairing token.")
                if (body.isEmpty()) {
                    return@withContext PairOutcome.Failure("The computer did not return a pairing secret.")
                }
                PairOutcome.Success(
                    HostConfig(
                        id = UUID.randomUUID().toString(),
                        baseUrl = origin,
                        label = label,
                        cookieName = cookieName,
                        token = token,
                        secret = body,
                        pairedAt = System.currentTimeMillis(),
                    ),
                )
            }
        } catch (_: UnknownHostException) {
            PairOutcome.Failure("Cannot resolve $label. Turn on Tailscale and check MagicDNS.")
        } catch (_: SocketTimeoutException) {
            PairOutcome.Failure("Timed out reaching $label. Check Tailscale and port ${origin.substringAfterLast(':')} on the computer's firewall.")
        } catch (e: SSLException) {
            PairOutcome.Failure("TLS handshake failed: ${e.localizedMessage ?: "certificate not trusted"}.")
        } catch (e: IOException) {
            PairOutcome.Failure("No connection to $label. Is Tailscale on? (${e.localizedMessage ?: "network error"})")
        }
    }
}
