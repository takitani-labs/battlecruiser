package com.takitanilabs.battlecruiser.nav

import android.content.Context

/** What is remembered of each computer after the app is gone: the project on Home and the last thread of each project. */
interface NavMemory {
    fun project(host: String): Long?
    fun keepProject(host: String, project: Long?)
    fun lastThread(host: String, project: Long): Long?
    fun keepLastThread(host: String, project: Long, thread: Long)
    fun forget(host: String)
}

class PreferencesNavMemory(context: Context) : NavMemory {
    private val prefs = context.getSharedPreferences("bc_nav", Context.MODE_PRIVATE)

    override fun project(host: String): Long? = read("project:$host")

    override fun keepProject(host: String, project: Long?) {
        prefs.edit().apply {
            if (project == null) remove("project:$host") else putLong("project:$host", project)
        }.apply()
    }

    override fun lastThread(host: String, project: Long): Long? = read("last:$host:$project")

    override fun keepLastThread(host: String, project: Long, thread: Long) {
        prefs.edit().putLong("last:$host:$project", thread).apply()
    }

    override fun forget(host: String) {
        prefs.edit().apply {
            prefs.all.keys.filter { it == "project:$host" || it.startsWith("last:$host:") }.forEach(::remove)
        }.apply()
    }

    private fun read(key: String): Long? = prefs.getLong(key, 0L).takeIf { it != 0L }
}
