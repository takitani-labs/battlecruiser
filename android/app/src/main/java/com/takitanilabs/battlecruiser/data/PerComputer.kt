package com.takitanilabs.battlecruiser.data

/**
 * One store for each computer, however often another one is chosen. Two over the same file would each write what they
 * know, and the last one would drop what the other had.
 */
class PerComputer<T : Any>(private val make: (host: String?) -> T) {
    private val made = HashMap<String?, T>()

    fun of(host: String?): T = synchronized(made) { made.getOrPut(host) { make(host) } }
}
