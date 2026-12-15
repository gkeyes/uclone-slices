package com.uclone.slices.v2.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.uclone.slices.v2.R
import com.uclone.slices.v2.apps.InstalledApp
import com.uclone.slices.v2.runtime.BindingState
import com.uclone.slices.v2.runtime.PackageSnapshot

@Composable
internal fun AppListScreen(
    state: SlotsUiState,
    availableVersion: String?,
    contentPadding: PaddingValues,
    onIntent: (UiIntent) -> Unit,
) {
    var query by rememberSaveable { mutableStateOf("") }
    var searchOpen by rememberSaveable { mutableStateOf(false) }
    val packageByName = remember(state.packages) {
        state.packages.associateBy(PackageSnapshot::packageName)
    }
    // Manual home order: kept and saved by the view model, which also holds the draft while
    // the list is being reordered.
    val managedApps = remember(
        state.installedApps,
        state.packages,
        state.homeAppOrder,
        state.hiddenAppPackages,
        state.hiddenAppsRevealed,
        query,
    ) {
        state.orderedManagedApps(query)
    }
    val reordering = state.reordering
    val draftKeys = remember(
        state.reorderDraft,
        state.installedApps,
        state.packages,
        state.homeAppOrder,
        state.hiddenAppPackages,
        state.hiddenAppsRevealed,
    ) {
        state.reorderKeys()
    }
    val appByName = remember(managedApps) { managedApps.associateBy(InstalledApp::packageName) }
    val canReorder = state.initialLoadComplete && !searchOpen && query.isEmpty() && managedApps.size > 1
    BackHandler(enabled = reordering) { onIntent(UiIntent.Reorder(ReorderIntent.Cancel)) }

    val runtimeHealthy = state.runtimeReady && state.runtimeCompatible
    val activating = state.operation as? OperationUiState.ActivatingSpace
    val refreshing = state.operation is OperationUiState.Refreshing
    val play = rememberStaggerPlay("home")
    val enabled = !state.busy && state.runtimeReady
    val operationsEnabled = !state.busy && state.operationsAllowed
    val reduced = rememberReducedMotion()
    val listState = rememberLazyListState()
    val reorderState = rememberHomeReorderState(listState) { from, to ->
        onIntent(UiIntent.Reorder(ReorderIntent.MoveTo(from, to)))
    }

    ManagerScreen(
        title = stringResource(R.string.spaces_title),
        contentPadding = contentPadding,
        listState = listState,
        titleAccessory = {
            RuntimeHealthDot(
                healthy = runtimeHealthy,
                enabled = !state.busy,
                onClick = { onIntent(UiIntent.OpenRuntimeStatus) },
            )
        },
        actions = {
            if (reordering) {
                AppButton(
                    text = stringResource(R.string.cancel),
                    onClick = { onIntent(UiIntent.Reorder(ReorderIntent.Cancel)) },
                    kind = ButtonKind.Text,
                    compact = true,
                )
                AppButton(
                    text = stringResource(R.string.done),
                    onClick = { onIntent(UiIntent.Reorder(ReorderIntent.Save)) },
                    compact = true,
                    modifier = Modifier.padding(end = Space.xs),
                )
            } else {
                HomeActions(
                    state = state,
                    searchOpen = searchOpen,
                    canReorder = canReorder,
                    refreshing = refreshing,
                    onToggleSearch = {
                        searchOpen = !searchOpen
                        if (!searchOpen) query = ""
                    },
                    onReorder = { onIntent(UiIntent.Reorder(ReorderIntent.Start)) },
                    onIntent = onIntent,
                )
            }
        },
    ) {
        if (reordering) {
            item(key = "reorder_hint") {
                Footnote(
                    text = stringResource(R.string.reorder_hint),
                    modifier = Modifier
                        .animateItem()
                        .padding(vertical = Space.xs),
                )
            }
            draftKeys.forEachIndexed { index, packageName ->
                val app = appByName[packageName] ?: return@forEachIndexed
                val snapshot = packageByName[packageName]
                item(key = reorderItemKey(packageName)) {
                    ReorderRow(
                        app = app,
                        accountCount = snapshot?.let(::independentSpaceCount) ?: 0,
                        index = index,
                        lastIndex = draftKeys.lastIndex,
                        state = reorderState,
                        onMoveUp = { onIntent(UiIntent.Reorder(ReorderIntent.MoveUp(packageName))) },
                        onMoveDown = { onIntent(UiIntent.Reorder(ReorderIntent.MoveDown(packageName))) },
                        modifier = Modifier.animateItem(
                            placementSpec = if (reduced || reorderState.draggingKey == packageName) {
                                null
                            } else {
                                Motion.offset
                            },
                        ),
                    )
                }
            }
            return@ManagerScreen
        }
        if (availableVersion != null && !searchOpen) {
            item(key = "available_update") {
                GroupCard(modifier = Modifier.animateItem()) {
                    ListRow(
                        title = stringResource(R.string.update_available, availableVersion),
                        icon = painterResource(R.drawable.ic_refresh),
                        enabled = !state.busy,
                        onClick = { onIntent(UiIntent.OpenUpdates) },
                    )
                }
            }
        }
        // A healthy Runtime is a dot next to the title; only a problem takes a whole card.
        if (!runtimeHealthy && state.initialLoadComplete) {
            item(key = "runtime_status") {
                RuntimeStatusCard(
                    runtimeReady = state.runtimeReady,
                    runtimeCompatible = state.runtimeCompatible,
                    busy = state.busy,
                    enabled = !state.busy,
                    onClick = { onIntent(UiIntent.OpenRuntimeStatus) },
                    modifier = Modifier.animateItem(),
                )
            }
        }
        if (searchOpen || query.isNotEmpty()) {
            item(key = "search") {
                SlicesSearchField(
                    value = query,
                    onValueChange = { query = it },
                    label = stringResource(R.string.search_configured_apps),
                    clearDescription = stringResource(R.string.cancel),
                    modifier = Modifier
                        .animateItem()
                        .fillMaxWidth()
                        .padding(horizontal = Space.gutter),
                )
            }
        }

        if (!state.initialLoadComplete) {
            item(key = "loading") {
                LoadingState(
                    title = stringResource(R.string.loading_apps),
                    modifier = Modifier.animateItem(),
                )
            }
        } else {
            item(key = "configured_header") {
                SectionHeader(
                    text = stringResource(R.string.configured_apps),
                    modifier = Modifier
                        .animateItem()
                        .staggerIn(0, play),
                    trailing = if (managedApps.isNotEmpty()) {
                        {
                            ExpandToggle(
                                expanded = state.configuredAccountsExpanded,
                                onToggle = {
                                    onIntent(
                                        UiIntent.SetConfiguredAccountsExpanded(
                                            !state.configuredAccountsExpanded,
                                        ),
                                    )
                                },
                            )
                        }
                    } else {
                        null
                    },
                )
            }

            if (managedApps.isEmpty()) {
                item(key = "empty") {
                    GroupCard(modifier = Modifier.animateItem()) {
                        EmptyState(
                            title = if (query.isNotBlank()) {
                                stringResource(R.string.no_search_results)
                            } else {
                                stringResource(R.string.no_configured_apps)
                            },
                            message = if (query.isNotBlank()) {
                                stringResource(R.string.try_another_search)
                            } else {
                                stringResource(R.string.no_configured_apps_description)
                            },
                            icon = painterResource(
                                if (query.isNotBlank()) R.drawable.ic_search else R.drawable.ic_space_cube,
                            ),
                        )
                    }
                }
            } else {
                managedApps.forEachIndexed { index, app ->
                    val snapshot = packageByName.getValue(app.packageName)
                    item(key = "app:${app.packageName}") {
                        ManagedAppCard(
                            app = app,
                            snapshot = snapshot,
                            hidden = app.packageName in state.hiddenAppPackages,
                            enabled = enabled,
                            operationsEnabled = operationsEnabled,
                            recoveryEnabled = !state.busy && state.recoveryAllowed,
                            accountsExpanded = state.configuredAccountsExpanded,
                            activatingSlot = activating
                                ?.takeIf { it.packageName == app.packageName }
                                ?.slotId,
                            onOpen = { onIntent(UiIntent.OpenPackage(app.packageName)) },
                            onActivate = { slotId ->
                                onIntent(UiIntent.QuickActivateSlot(app.packageName, slotId))
                            },
                            onSetLaunchAfterReboot = { value ->
                                onIntent(UiIntent.SetLaunchAfterReboot(app.packageName, value))
                            },
                            onBackup = {
                                onIntent(UiIntent.OpenBackupRestore(app.packageName, null))
                            },
                            onUnenroll = { onIntent(UiIntent.RequestUnenrollApp(app.packageName)) },
                            modifier = Modifier
                                .animateItem()
                                .staggerIn(index + 1, play),
                        )
                    }
                }
            }
        }
    }
}

/** Keep search, add and refresh in the bar; group the less frequent actions under More. */
@Composable
private fun RowScope.HomeActions(
    state: SlotsUiState,
    searchOpen: Boolean,
    canReorder: Boolean,
    refreshing: Boolean,
    onToggleSearch: () -> Unit,
    onReorder: () -> Unit,
    onIntent: (UiIntent) -> Unit,
) {
    val haptic = LocalHapticFeedback.current
    TopBarIconButton(
        painter = painterResource(R.drawable.ic_search),
        contentDescription = stringResource(R.string.search),
        onClick = onToggleSearch,
        tint = if (searchOpen) Accent else TextSecondary,
    )
    TopBarIconButton(
        painter = painterResource(R.drawable.ic_add),
        contentDescription = stringResource(R.string.add_app),
        onClick = { onIntent(UiIntent.OpenAddApps) },
        enabled = !state.busy,
    )
    HomeMoreActions(
        enabled = !state.busy,
        canReorder = canReorder && !state.busy,
        canBackUp = !state.busy && state.recoveryAllowed,
        onReorder = onReorder,
        onBackUp = { onIntent(UiIntent.OpenBackupRestore()) },
        onUpdates = { onIntent(UiIntent.OpenUpdates) },
    )
    val refreshDescription = stringResource(R.string.refresh)
    val refreshTint = if (state.hiddenAppsRevealed && state.hasHiddenConfiguredApps()) Accent else TextSecondary
    if (refreshing) {
        Box(Modifier.size(Space.glassButton), contentAlignment = Alignment.Center) {
            SlicesSpinner(
                size = 22.dp,
                modifier = Modifier.semantics { contentDescription = refreshDescription },
                color = refreshTint,
            )
        }
    } else {
        TopBarIconButton(
            painter = painterResource(R.drawable.ic_refresh),
            contentDescription = refreshDescription,
            onClick = { onIntent(UiIntent.Refresh) },
            enabled = !state.busy,
            tint = refreshTint,
            onLongClick = {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onIntent(UiIntent.ToggleHiddenAppsReveal)
            },
            onLongClickLabel = stringResource(R.string.home_display_scope),
        )
    }
}

@Composable
private fun HomeMoreActions(
    enabled: Boolean,
    canReorder: Boolean,
    canBackUp: Boolean,
    onReorder: () -> Unit,
    onBackUp: () -> Unit,
    onUpdates: () -> Unit,
) {
    val show = remember(enabled) { mutableStateOf(false) }
    val sort = stringResource(R.string.sort_apps)
    val backupRestore = stringResource(R.string.backup_restore_action)
    val updates = stringResource(R.string.update_title)
    Box {
        TopBarIconButton(
            painter = painterResource(R.drawable.ic_more_vert),
            contentDescription = stringResource(R.string.home_more_actions),
            onClick = { show.value = true },
            enabled = enabled,
            tint = if (show.value) TextPrimary else TextSecondary,
            iconRotation = 90f,
        )
        // The shared menu has only actionable rows, so omit unavailable operations.
        if (enabled) {
            SlicesPopupMenu(
                show = show,
                items = buildList {
                    if (canReorder) add(SlicesMenuItem(text = sort, onClick = onReorder))
                    if (canBackUp) add(SlicesMenuItem(text = backupRestore, onClick = onBackUp))
                    add(SlicesMenuItem(text = updates, onClick = onUpdates))
                },
            )
        }
    }
}

/** Runtime health next to the large title: a tonal dot with a 48dp touch target. */
@Composable
private fun RuntimeHealthDot(
    healthy: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val description = stringResource(R.string.runtime_status_title)
    Box(
        modifier = Modifier
            .size(Space.touchTarget)
            .pressFeedback(enabled, Motion.PressedScale, CircleShape)
            .clip(CircleShape)
            .clickable(
                enabled = enabled,
                role = Role.Button,
                onClickLabel = description,
                interactionSource = null,
                indication = null,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        StatusDot(if (healthy) Tone.Success else Tone.Warning, size = 12.dp)
    }
}

/** Expand / collapse all account chips; the chevron rotates 180 degrees on the spatial spring. */
@Composable
private fun ExpandToggle(expanded: Boolean, onToggle: () -> Unit) {
    val reduced = rememberReducedMotion()
    val rotation by animateFloatAsState(
        targetValue = if (expanded) 270f else 90f,
        animationSpec = if (reduced) snap() else Motion.spatial(),
        label = "expand-chevron",
    )
    Row(
        modifier = Modifier
            .pressFeedback(true, Motion.PressedScale, RoundedCornerShape(Radius.chip))
            .clip(RoundedCornerShape(Radius.chip))
            .clickable(
                role = Role.Button,
                interactionSource = null,
                indication = null,
                onClick = onToggle,
            )
            .padding(horizontal = Space.sm, vertical = Space.xs),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Space.xxs),
    ) {
        Text(
            text = stringResource(if (expanded) R.string.collapse_accounts else R.string.expand_accounts),
            color = Accent,
            fontSize = TypeScale.sectionHeader,
            fontWeight = FontWeight.Medium,
        )
        Icon(
            painter = painterResource(R.drawable.ic_chevron_right),
            contentDescription = null,
            tint = Accent,
            modifier = Modifier
                .size(16.dp)
                .graphicsLayer { rotationZ = rotation },
        )
    }
}

@Composable
private fun ManagedAppCard(
    app: InstalledApp,
    snapshot: PackageSnapshot,
    hidden: Boolean,
    enabled: Boolean,
    operationsEnabled: Boolean,
    recoveryEnabled: Boolean,
    accountsExpanded: Boolean,
    activatingSlot: String?,
    onOpen: () -> Unit,
    onActivate: (String) -> Unit,
    onSetLaunchAfterReboot: (Boolean) -> Unit,
    onBackup: () -> Unit,
    onUnenroll: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val reduced = rememberReducedMotion()
    val ready = snapshot.runtimeReady && snapshot.bindingState == BindingState.Ready
    GroupCard(
        modifier = modifier,
        enabled = enabled,
        onClick = onOpen,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = Space.md, top = Space.sm, end = Space.xxs, bottom = Space.sm),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(Space.sm),
        ) {
            // Match the top of the visible title, not the whitespace above the glyphs.
            AppIcon(app.label, app.icon, 52.dp, modifier = Modifier.padding(top = 3.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    Text(
                        text = app.label,
                        modifier = Modifier.weight(1f, fill = false),
                        color = if (enabled) TextPrimary else TextSecondary,
                        fontSize = TypeScale.headline,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (hidden) {
                        StatusChip(
                            text = stringResource(R.string.hidden_app_badge),
                            tone = Tone.Neutral,
                            animateText = false,
                            contentPadding = PaddingValues(horizontal = Space.xs),
                        )
                    }
                }
                Text(
                    text = app.packageName,
                    color = TextTertiary,
                    fontSize = TypeScale.caption,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        painter = painterResource(R.drawable.ic_space_cube),
                        contentDescription = null,
                        tint = Accent,
                        modifier = Modifier.size(15.dp),
                    )
                    AnimatedContent(
                        targetState = if (snapshot.runtimeReady) {
                            stringResource(
                                R.string.configured_app_summary,
                                independentSpaceCount(snapshot),
                                localizedActiveSlotName(snapshot),
                            )
                        } else {
                            stringResource(R.string.configured_app_unavailable_summary, snapshot.slots.size)
                        },
                        transitionSpec = fadeThrough(),
                        label = "app-summary",
                    ) { summary ->
                        Text(
                            text = summary,
                            color = Accent,
                            fontSize = TypeScale.caption,
                            style = Tabular,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (!ready) {
                    StatusChip(
                        text = stringResource(
                            if (!snapshot.runtimeReady) R.string.package_unavailable else when (snapshot.bindingState) {
                                BindingState.LegacyConfirmationRequired ->
                                    R.string.binding_confirmation_required
                                BindingState.LegacyUnbound,
                                BindingState.RebindRequired,
                                -> R.string.binding_recovery_pending
                                BindingState.Unsupported -> R.string.binding_unsupported
                                BindingState.Ready -> R.string.binding_ready
                            },
                        ),
                        tone = Tone.Warning,
                        modifier = Modifier.padding(top = Space.xxs),
                    )
                }
            }
            val defaultAccountText = stringResource(R.string.default_account_set_action)
            val launchAfterRebootText = stringResource(R.string.launch_after_reboot_action)
            val backupAllText = stringResource(R.string.backup_all_accounts_action)
            val unenrollText = stringResource(R.string.unenroll_app_action)
            SlicesOverflowMenu(
                items = buildList {
                    if (ready && operationsEnabled) {
                        add(SlicesMenuItem(text = defaultAccountText, onClick = onOpen))
                        add(
                            SlicesMenuItem(
                                text = launchAfterRebootText,
                                checked = snapshot.launchAfterReboot,
                                onClick = { onSetLaunchAfterReboot(!snapshot.launchAfterReboot) },
                            ),
                        )
                    }
                    if (ready) add(SlicesMenuItem(text = backupAllText, onClick = onBackup))
                    add(SlicesMenuItem(text = unenrollText, danger = true, onClick = onUnenroll))
                },
                contentDescription = stringResource(R.string.configured_app_actions),
                enabled = recoveryEnabled,
            )
        }
        AnimatedVisibility(
            visible = accountsExpanded,
            enter = if (reduced) {
                EnterTransition.None
            } else {
                expandVertically(Motion.size) + fadeIn(Motion.effects())
            },
            exit = if (reduced) {
                ExitTransition.None
            } else {
                shrinkVertically(Motion.size) + fadeOut(Motion.effects())
            },
        ) {
            FlowRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = Space.md, end = Space.md, bottom = Space.md),
                horizontalArrangement = Arrangement.spacedBy(Space.xs),
                verticalArrangement = Arrangement.spacedBy(Space.xs),
            ) {
                quickSwitchSlots(snapshot).forEach { slot ->
                    SlicesSlotButton(
                        text = if (slot.id == BASE_SLOT_ID) {
                            stringResource(R.string.original_space)
                        } else {
                            localizedSpaceName(slot)
                        },
                        icon = painterResource(
                            if (slot.id == BASE_SLOT_ID) R.drawable.ic_layers else R.drawable.ic_phone,
                        ),
                        selected = snapshot.activeSlot == slot.id,
                        onClick = { onActivate(slot.id) },
                        enabled = operationsEnabled && ready,
                        loading = activatingSlot == slot.id,
                    )
                }
            }
        }
    }
}
