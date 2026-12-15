package com.uclone.slices.v2.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.core.content.FileProvider
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.uclone.slices.v2.BuildConfig
import com.uclone.slices.v2.R
import com.uclone.slices.v2.backup.BackupJobState
import com.uclone.slices.v2.backup.BackupRestoreJobRegistry
import com.uclone.slices.v2.update.ReleaseUpdatesViewModel
import com.uclone.slices.v2.update.UpdateIntent
import com.uclone.slices.v2.update.UpdateMessage
import com.uclone.slices.v2.update.UpdateOffer
import com.uclone.slices.v2.update.VerifiedPackages
import java.io.File
import kotlinx.coroutines.launch

@Composable
internal fun UpdatesScreen(
    updates: ReleaseUpdatesViewModel,
    slots: SlotsUiState,
    contentPadding: PaddingValues,
    onBack: () -> Unit,
) {
    val state by updates.state.collectAsStateWithLifecycle()
    val backup by BackupRestoreJobRegistry.state.collectAsStateWithLifecycle()
    val ready = !slots.busy && backup !is BackupJobState.Running
    val runtime = slots.buildId.takeIf { slots.runtimeReady && it.isNotBlank() }
    val offer = state.offer(runtime)
    val send = updates::onIntent
    ManagerScreen(
        title = stringResource(R.string.update_title),
        contentPadding = contentPadding,
        onBack = onBack,
    ) {
        item(key = "versions") {
            GroupCard {
                ListRow(title = stringResource(R.string.update_manager), value = BuildConfig.VERSION_NAME)
                ListRow(
                    title = stringResource(R.string.update_module),
                    value = runtime ?: stringResource(R.string.runtime_version_unverified),
                )
                state.release?.let {
                    ListRow(
                        title = stringResource(R.string.update_latest),
                        value = it.version.toString(),
                        valueColor = if (offer?.notifyUser == true) Accent else TextPrimary,
                    )
                }
            }
        }
        if (!ReleaseUpdatesViewModel.enabled) {
            item { Footnote(stringResource(R.string.update_test_build)) }
            return@ManagerScreen
        }
        item(key = "preferences") {
            GroupCard {
                SwitchRow(
                    title = stringResource(R.string.update_auto),
                    summary = stringResource(R.string.update_auto_info),
                    checked = state.automatic,
                    enabled = !state.busy,
                    onCheckedChange = { send(UpdateIntent.Automatic(it)) },
                )
            }
        }
        item(key = "check") {
            AppButton(
                text = stringResource(if (state.checking) R.string.update_checking else R.string.update_check),
                onClick = { send(UpdateIntent.Check) },
                kind = if (offer?.notifyUser == true) ButtonKind.Secondary else ButtonKind.Primary,
                enabled = !state.busy,
                loading = state.checking,
                modifier = Modifier.fillMaxWidth().padding(horizontal = Space.gutter),
            )
        }
        state.message?.let { message ->
            item(key = "notice") {
                Banner(
                    text = stringResource(
                        when (message) {
                            UpdateMessage.CheckFailed -> R.string.update_check_failed
                            UpdateMessage.DownloadFailed -> R.string.update_download_failed
                            UpdateMessage.VerificationFailed -> R.string.update_invalid
                            UpdateMessage.ExportFailed -> R.string.update_save_failed
                            UpdateMessage.Saved -> R.string.update_saved
                        },
                    ),
                    tone = if (message == UpdateMessage.Saved) Tone.Success else Tone.Warning,
                )
            }
        }
        if (offer == null || state.checking) return@ManagerScreen
        item(key = "status") {
            Footnote(
                stringResource(
                    when (offer) {
                        UpdateOffer.Pair -> R.string.update_pair_info
                        UpdateOffer.Module -> R.string.update_module_info
                        UpdateOffer.App -> R.string.update_app_info
                        UpdateOffer.UnverifiedModule -> R.string.update_unverified_module
                        UpdateOffer.Ahead -> R.string.update_ahead
                        UpdateOffer.Current -> R.string.update_current
                    },
                ),
            )
        }
        if (!offer.module && !offer.app) return@ManagerScreen
        item(key = "packages") {
            val progress = state.progress
            val packages = state.packages
            Column(Modifier.padding(horizontal = Space.gutter), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
                if (progress != null) {
                    SlicesLinearProgress(progress / 100f, Modifier.fillMaxWidth())
                    AppButton(
                        text = stringResource(R.string.update_cancel, progress),
                        onClick = { send(UpdateIntent.Cancel) },
                        kind = ButtonKind.Secondary,
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else if (packages == null || (offer.module && packages.module == null) ||
                    (offer.app && packages.apk == null)
                ) {
                    AppButton(
                        text = stringResource(
                            when (offer) {
                                UpdateOffer.Pair -> R.string.update_download_pair
                                UpdateOffer.App -> R.string.update_download_apk
                                else -> R.string.update_download_zip
                            },
                        ),
                        enabled = ready && !state.busy,
                        onClick = { send(UpdateIntent.Download(runtime)) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    VerifiedActions(updates, packages, offer, ready, state.busy)
                }
            }
        }
    }
}

@Composable
private fun VerifiedActions(
    updates: ReleaseUpdatesViewModel,
    packages: VerifiedPackages,
    offer: UpdateOffer,
    ready: Boolean,
    busy: Boolean,
) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val scope = rememberCoroutineScope()
    val canInstall by rememberUpdatedState(ready)
    val enabled = ready && !busy
    var hint by remember(packages) { mutableIntStateOf(0) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
        if (uri != null) updates.onIntent(UpdateIntent.Export(uri))
    }
    // Install the APK first. After replacement, the new Manager can reuse the verified ZIP.
    AppButton(
        text = stringResource(if (offer.app) R.string.update_install_apk else R.string.update_install_zip),
        enabled = enabled,
        modifier = Modifier.fillMaxWidth(),
        onClick = {
            scope.launch {
                val file = updates.recheckForHandoff(offer.app) ?: return@launch
                if (canInstall && lifecycle.currentState == Lifecycle.State.RESUMED &&
                    BackupRestoreJobRegistry.state.value !is BackupJobState.Running
                ) {
                    hint = handOff(context, file, apk = offer.app)
                }
            }
        },
    )
    if (offer.module && packages.module != null) {
        AppButton(
            text = stringResource(R.string.update_save_zip),
            enabled = enabled,
            kind = ButtonKind.Text,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                try {
                    save.launch(packages.module.name)
                } catch (_: android.content.ActivityNotFoundException) {
                    hint = R.string.update_save_failed
                }
            },
        )
    }
    if (hint != 0) Banner(stringResource(hint), Tone.Info, gutter = false)
}

/** Handoff only on the user's tap. Opening an installer does not imply success. */
private fun handOff(context: Context, file: File, apk: Boolean): Int = try {
    if (apk && !context.packageManager.canRequestPackageInstalls()) {
        context.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}")))
        R.string.update_permission_hint
    } else {
        require(file.isFile)
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.updates", file)
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, if (apk) "application/vnd.android.package-archive" else "application/zip")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        if (apk) context.startActivity(intent) else {
            context.startActivity(Intent.createChooser(intent, context.getString(R.string.update_choose_ksu)))
        }
        if (apk) R.string.update_apk_hint else R.string.update_zip_hint
    }
} catch (_: Exception) {
    if (apk) R.string.update_install_failed else R.string.update_zip_hint
}
