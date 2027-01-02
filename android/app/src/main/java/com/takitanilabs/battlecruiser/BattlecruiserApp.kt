package com.takitanilabs.battlecruiser

import android.app.Application
import com.takitanilabs.battlecruiser.data.CredentialVault
import com.takitanilabs.battlecruiser.data.PictureCache
import com.takitanilabs.battlecruiser.data.PreferencesStore
import com.takitanilabs.battlecruiser.data.SnapshotCache
import com.takitanilabs.battlecruiser.nav.PreferencesNavMemory
import com.takitanilabs.battlecruiser.service.BattlecruiserService

class BattlecruiserApp : Application() {
    lateinit var preferences: PreferencesStore
        private set
    lateinit var controller: BattlecruiserController
        private set

    override fun onCreate() {
        super.onCreate()
        preferences = PreferencesStore(this)
        controller = BattlecruiserController(
            context = this,
            vault = CredentialVault(this),
            snapshotCache = SnapshotCache(this),
            pictureCache = PictureCache(this),
            preferencesStore = preferences,
            navMemory = PreferencesNavMemory(this),
        )
        if (preferences.state.value.backgroundService && controller.uiState.value.activeHost != null) {
            runCatching { BattlecruiserService.start(this) }
        }
    }
}
