package com.takitanilabs.battlecruiser.data

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.Base64
import android.util.LruCache
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.Shell
import com.takitanilabs.battlecruiser.proto.WireCodec
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * Instant-paint disk cache of the last known `Shell` per paired host so cold start shows real threads immediately.
 * Reading and writing take a while with thousands of threads, so never call it on the UI thread.
 */
class SnapshotCache(context: Context) {
    private val dir = File(context.cacheDir, "snapshots").apply { mkdirs() }
    private val lock = Any()

    fun loadShell(hostId: String): Shell? = synchronized(lock) {
        val file = File(dir, "${safe(hostId)}.json")
        if (!file.exists()) return null
        val text = runCatching { file.readText() }.getOrNull() ?: return null
        runCatching {
            WireCodec.decodeShell(WireCodec.json.parseToJsonElement(text))
        }.getOrNull()
    }

    fun saveShell(hostId: String, shell: Shell) = synchronized(lock) {
        val file = File(dir, "${safe(hostId)}.json")
        val tmp = File(dir, "${safe(hostId)}.tmp")
        runCatching {
            tmp.writeText(WireCodec.encodeShell(shell).toString())
            if (!tmp.renameTo(file)) {
                file.writeText(tmp.readText())
                tmp.delete()
            }
        }
    }

    fun clearHost(hostId: String) = synchronized(lock) {
        File(dir, "${safe(hostId)}.json").delete()
    }

    private fun safe(id: String): String = id.filter { it.isLetterOrDigit() || it == '-' || it == '_' }
}

/**
 * Two-tier content-addressed picture cache keyed by SHA-256 `PictureId`.
 * Pictures are immutable, so once fetched over Tailscale they stay instant across sessions.
 */
class PictureCache(context: Context) {
    private val diskDir = File(context.cacheDir, "pictures").apply { mkdirs() }
    private val memory = object : LruCache<String, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.allocationByteCount
    }
    private val inFlight = ConcurrentHashMap<String, CompletableDeferred<Bitmap?>>()

    fun peek(id: String, small: Boolean): Bitmap? = memory.get(cacheKey(id, small))

    suspend fun get(
        id: String,
        small: Boolean,
        fetch: suspend (DaemonCall) -> CallResult<Reply>,
    ): Bitmap? {
        val key = cacheKey(id, small)
        memory.get(key)?.let { return it }

        val existing = inFlight[key]
        if (existing != null) return existing.await()

        val deferred = CompletableDeferred<Bitmap?>()
        val raced = inFlight.putIfAbsent(key, deferred)
        if (raced != null) return raced.await()

        return try {
            val bitmap = withContext(Dispatchers.IO) {
                val diskFile = File(diskDir, key)
                if (diskFile.exists()) {
                    decodeBytes(diskFile.readBytes())
                } else {
                    val res = fetch(DaemonCall.PictureData(id = id, small = small))
                    val b64 = (res as? CallResult.Ok)?.value?.let { (it as? Reply.Data)?.base64 }
                        ?: return@withContext null
                    val bytes = runCatching { Base64.decode(b64, Base64.DEFAULT) }.getOrNull()
                        ?: return@withContext null
                    val bmp = decodeBytes(bytes) ?: return@withContext null
                    runCatching {
                        val tmp = File(diskDir, "$key.tmp")
                        tmp.writeBytes(bytes)
                        if (!tmp.renameTo(diskFile)) tmp.delete()
                        trimDiskCacheIfNeeded()
                    }
                    bmp
                }
            }
            if (bitmap != null) {
                memory.put(key, bitmap)
            }
            deferred.complete(bitmap)
            bitmap
        } finally {
            inFlight.remove(key)
        }
    }

    private fun decodeBytes(bytes: ByteArray): Bitmap? =
        runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size) }.getOrNull()

    private fun cacheKey(id: String, small: Boolean): String {
        val clean = id.filter { it in '0'..'9' || it in 'a'..'f' }
        return "${clean}_${if (small) "s" else "f"}"
    }

    private fun trimDiskCacheIfNeeded() {
        val files = diskDir.listFiles() ?: return
        var total = files.sumOf { it.length() }
        val limit = 96L * 1024 * 1024
        if (total <= limit) return
        for (file in files.sortedBy { it.lastModified() }) {
            if (total <= limit * 3 / 4) break
            total -= file.length()
            file.delete()
        }
    }
}
