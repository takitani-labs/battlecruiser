package com.takitanilabs.battlecruiser.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import com.takitanilabs.battlecruiser.net.HostConfig
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Hardware-backed AndroidKeyStore AES-256-GCM vault for paired Battlecruiser hosts.
 * Tokens and secrets are never written in plaintext and never logged.
 */
class CredentialVault(context: Context) {
    companion object {
        private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        private const val KEY_ALIAS = "battlecruiser_hosts_aes_v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_TAG_BITS = 128
        private const val IV_BYTES = 12
    }

    private val file = File(context.filesDir, "vault.enc")
    private val json = Json { ignoreUnknownKeys = true }
    private val lock = Any()

    fun loadHosts(): List<HostConfig> = synchronized(lock) {
        if (!file.exists()) return emptyList()
        val raw = runCatching { file.readBytes() }.getOrNull() ?: return emptyList()
        if (raw.size <= IV_BYTES) return emptyList()
        val iv = raw.copyOfRange(0, IV_BYTES)
        val ciphertext = raw.copyOfRange(IV_BYTES, raw.size)
        val plaintext = runCatching {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            cipher.doFinal(ciphertext).toString(Charsets.UTF_8)
        }.getOrNull() ?: return emptyList()
        runCatching { json.decodeFromString<List<HostConfig>>(plaintext) }.getOrDefault(emptyList())
    }

    fun saveHosts(hosts: List<HostConfig>) {
        synchronized(lock) {
            if (hosts.isEmpty()) {
                file.delete()
                return
            }
            val plaintext = json.encodeToString(hosts).toByteArray(Charsets.UTF_8)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
            val iv = cipher.iv
            val ciphertext = cipher.doFinal(plaintext)
            val combined = ByteArray(iv.size + ciphertext.size)
            System.arraycopy(iv, 0, combined, 0, iv.size)
            System.arraycopy(ciphertext, 0, combined, iv.size, ciphertext.size)
            val tmp = File(file.parentFile, "${file.name}.tmp")
            tmp.writeBytes(combined)
            if (!tmp.renameTo(file)) {
                file.writeBytes(combined)
                tmp.delete()
            }
        }
    }

    fun upsertHost(host: HostConfig): List<HostConfig> = synchronized(lock) {
        val current = loadHosts().filterNot { it.baseUrl.equals(host.baseUrl, ignoreCase = true) }
        val updated = current + host
        saveHosts(updated)
        updated
    }

    fun removeHost(hostId: String): List<HostConfig> = synchronized(lock) {
        val updated = loadHosts().filterNot { it.id == hostId }
        saveHosts(updated)
        updated
    }

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }
}
