package com.uclone.slices.v2.update

import android.content.Context
import android.net.Uri
import androidx.core.content.edit
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.uclone.slices.v2.BuildConfig
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal enum class UpdateMessage { CheckFailed, DownloadFailed, VerificationFailed, ExportFailed, Saved }

internal data class UpdateState(
    val automatic: Boolean,
    val release: StableRelease? = null,
    val checking: Boolean = false,
    val progress: Int? = null,
    val packages: VerifiedPackages? = null,
    val fileBusy: Boolean = false,
    val message: UpdateMessage? = null,
) {
    val busy get() = checking || progress != null || fileBusy
    fun offer(runtime: String?) = release?.offer(BuildConfig.VERSION_NAME, runtime)
}

internal sealed interface UpdateIntent {
    data object Resume : UpdateIntent
    data object Check : UpdateIntent
    data object Cancel : UpdateIntent
    data class Automatic(val enabled: Boolean) : UpdateIntent
    data class Download(val runtime: String?) : UpdateIntent
    data class Export(val target: Uri) : UpdateIntent
}

/** Activity-scoped: navigation and rotation cannot start a second transfer or launch an installer. */
internal class ReleaseUpdatesViewModel(context: Context) : ViewModel() {
    private val preferences = context.getSharedPreferences("release_updates", Context.MODE_PRIVATE)
    private val downloads = ReleaseDownloads(context)
    private val resolver = context.contentResolver
    private val mutable = MutableStateFlow(UpdateState(automatic = preferences.getBoolean(AUTO, true)))
    val state = mutable.asStateFlow()
    private var job: Job? = null

    fun onIntent(intent: UpdateIntent) {
        if (!enabled) return
        if (intent == UpdateIntent.Cancel) {
            job?.cancel()
            return
        }
        if (mutable.value.busy) return
        when (intent) {
            UpdateIntent.Resume -> {
                if (mutable.value.automatic) check(manual = false)
            }
            UpdateIntent.Check -> check(manual = true)
            is UpdateIntent.Automatic -> {
                preferences.edit { putBoolean(AUTO, intent.enabled) }
                mutable.update { it.copy(automatic = intent.enabled) }
                if (intent.enabled) check(manual = false)
            }
            is UpdateIntent.Download -> download(intent.runtime)
            is UpdateIntent.Export -> export(intent.target)
            UpdateIntent.Cancel -> Unit
        }
    }

    private fun check(manual: Boolean) {
        val now = System.currentTimeMillis()
        val fetch = manual || checkDue(mutable.value.automatic, preferences.getLong(LAST_CHECK, 0), now)
        if (!fetch && (mutable.value.release != null || mutable.value.message != null)) return
        if (!fetch && !preferences.contains(CACHED)) {
            mutable.update { it.copy(message = UpdateMessage.CheckFailed) }
            return
        }
        mutable.update { it.copy(checking = true, message = null) }
        job = viewModelScope.launch {
            try {
                val release = withContext(Dispatchers.IO) {
                    val json = if (fetch) downloads.latestJson() else preferences.getString(CACHED, null)
                    if (json == null) return@withContext null
                    StableRelease.parse(json).also {
                        if (fetch) preferences.edit { putLong(LAST_CHECK, now).putString(CACHED, json) }
                    }
                }
                mutable.update { old ->
                    old.copy(release = release, packages = old.packages.takeIf { release == old.release })
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                // Do not turn an unavailable feed into “up to date” or install from a stale result.
                preferences.edit { remove(CACHED).putLong(LAST_CHECK, now) }
                mutable.update { it.copy(release = null, packages = null, message = UpdateMessage.CheckFailed) }
            } finally {
                mutable.update { it.copy(checking = false) }
            }
        }
    }

    private fun download(runtime: String?) {
        val release = mutable.value.release ?: return
        val offer = release.offer(BuildConfig.VERSION_NAME, runtime)
        if (!offer.module && !offer.app) return
        mutable.update { it.copy(progress = 0, packages = null, message = null) }
        job = viewModelScope.launch {
            try {
                val packages = withContext(Dispatchers.IO) {
                    downloads.prepare(release, offer) { percent ->
                        if (mutable.value.progress != percent) mutable.update { it.copy(progress = percent) }
                    }
                }
                mutable.update { it.copy(packages = packages) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: IllegalArgumentException) {
                mutable.update { it.copy(message = UpdateMessage.VerificationFailed) }
            } catch (_: Exception) {
                mutable.update { it.copy(message = UpdateMessage.DownloadFailed) }
            } finally {
                mutable.update { it.copy(progress = null) }
            }
        }
    }

    /** Runs in the button's composition scope; returning from another page cannot launch an install. */
    suspend fun recheckForHandoff(apk: Boolean): File? {
        val snapshot = mutable.value
        if (!enabled || snapshot.busy) return null
        val release = snapshot.release ?: return null
        val packages = snapshot.packages ?: return null
        val asset = if (apk) release.apk else release.zip
        val file = (if (apk) packages.apk else packages.module) ?: return null
        mutable.update { it.copy(fileBusy = true, message = null) }
        return try {
            withContext(Dispatchers.IO) {
                file.inputStream().use { asset.verifyAndCopy(it, null) }
            }
            file
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            mutable.update { it.copy(packages = null, message = UpdateMessage.VerificationFailed) }
            null
        } finally {
            mutable.update { it.copy(fileBusy = false) }
        }
    }

    private fun export(uri: Uri) {
        val module = mutable.value.packages?.module ?: return
        val asset = mutable.value.release?.zip ?: return
        mutable.update { it.copy(fileBusy = true, message = null) }
        job = viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    require(uri.scheme == "content")
                    module.inputStream().use { input ->
                        checkNotNull(resolver.openOutputStream(uri, "wt")).use { asset.verifyAndCopy(input, it) }
                    }
                }
                mutable.update { it.copy(message = UpdateMessage.Saved) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                mutable.update { it.copy(message = UpdateMessage.ExportFailed) }
            } finally {
                mutable.update { it.copy(fileBusy = false) }
            }
        }
    }

    companion object {
        val enabled = !BuildConfig.DEBUG && BuildConfig.STABLE_UPDATES
        private const val AUTO = "auto"
        private const val CACHED = "latest"
        private const val LAST_CHECK = "checked"
    }
}
