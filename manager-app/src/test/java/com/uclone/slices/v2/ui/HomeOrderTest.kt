package com.uclone.slices.v2.ui

import com.uclone.slices.v2.apps.InstalledApp
import com.uclone.slices.v2.runtime.BindingState
import com.uclone.slices.v2.runtime.PackageSnapshot
import com.uclone.slices.v2.runtime.SlotSnapshot
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class HomeOrderTest {
    @Test
    fun draftIgnoresLateMovesAndReconcilesAppChangesAtSave() {
        val apps = listOf("aa", "bb", "cc").map { InstalledApp("com.$it", it) }
        val snapshots = apps.map { PackageSnapshot(it.packageName, "base", listOf(SlotSnapshot("base", "Base"))) }
        val initial = SlotsUiState(installedApps = apps, packages = snapshots.take(2))
        val move = ReorderIntent.MoveUp("com.bb")
        assertEquals(initial, initial.reduceReorder(move))
        val draft = initial.reduceReorder(ReorderIntent.Start).reduceReorder(move)
        assertEquals(listOf("com.bb", "com.aa"), draft.reorderDraft)
        assertEquals(initial, draft.reduceReorder(ReorderIntent.Cancel))
        val saved = draft.copy(packages = snapshots.drop(1)).reduceReorder(ReorderIntent.Save)
        assertFalse(saved.reordering)
        assertEquals(listOf("com.bb", "com.cc"), saved.homeAppOrder)
    }

    @Test
    fun mergeKeepsSavedOrderAndAppendsNewKeysInSourceOrder() {
        val merged = HomeOrder.merge(
            saved = listOf("c", "a"),
            current = listOf("a", "b", "c", "d"),
        )
        assertEquals(listOf("c", "a", "b", "d"), merged)
    }

    @Test
    fun mergeDropsRemovedUnknownAndDuplicateKeys() {
        val merged = HomeOrder.merge(
            saved = listOf("gone", "b", "b", "a", "unknown"),
            current = listOf("a", "b"),
        )
        assertEquals(listOf("b", "a"), merged)
    }

    @Test
    fun mergeIsStableWhenNothingChanges() {
        val saved = listOf("b", "a", "c")
        assertEquals(saved, HomeOrder.merge(saved, listOf("a", "b", "c")))
        assertEquals(saved, HomeOrder.merge(HomeOrder.merge(saved, listOf("a", "b", "c")), listOf("c", "b", "a")))
    }

    @Test
    fun sortAppliesSavedOrderAndKeepsUnsavedItemsAtTheEnd() {
        val items = listOf("a" to 1, "b" to 2, "c" to 3, "d" to 4)
        val sorted = HomeOrder.sort(items, listOf("c", "removed", "a")) { it.first }
        assertEquals(listOf("c", "a", "b", "d"), sorted.map { it.first })
    }

    @Test
    fun sortWithoutSavedOrderKeepsSourceOrder() {
        val items = listOf("b", "a", "c")
        assertEquals(items, HomeOrder.sort(items, emptyList()) { it })
    }

    @Test
    fun moveUpAndDownRespectBounds() {
        val keys = listOf("a", "b", "c")
        assertEquals(listOf("b", "a", "c"), HomeOrder.moveUp(keys, "b"))
        assertEquals(keys, HomeOrder.moveUp(keys, "a"))
        assertEquals(listOf("a", "c", "b"), HomeOrder.moveDown(keys, "b"))
        assertEquals(keys, HomeOrder.moveDown(keys, "c"))
        assertEquals(keys, HomeOrder.moveUp(keys, "missing"))
        assertEquals(keys, HomeOrder.moveDown(keys, "missing"))
    }

    @Test
    fun moveAndMoveToHandleBothDirectionsAndInvalidIndices() {
        val keys = listOf("a", "b", "c", "d")
        assertEquals(listOf("b", "c", "a", "d"), HomeOrder.move(keys, 0, 2))
        assertEquals(listOf("d", "a", "b", "c"), HomeOrder.move(keys, 3, 0))
        assertEquals(keys, HomeOrder.move(keys, -1, 2))
        assertEquals(keys, HomeOrder.move(keys, 1, 4))
        assertEquals(listOf("a", "c", "d", "b"), HomeOrder.moveTo(keys, "b", "d"))
        assertEquals(listOf("c", "a", "b", "d"), HomeOrder.moveTo(keys, "c", "a"))
        assertEquals(keys, HomeOrder.moveTo(keys, "x", "a"))
    }

    @Test
    fun encodingRoundTripsAndIgnoresBlankAndDuplicateLines() {
        val keys = listOf("com.alpha", "com.beta", "com.gamma")
        assertEquals(keys, HomeOrder.decode(HomeOrder.encode(keys)))
        assertEquals(emptyList(), HomeOrder.decode(null))
        assertEquals(emptyList(), HomeOrder.decode(""))
        assertEquals(listOf("a", "b"), HomeOrder.decode("a\n\n b \na\n"))
    }

    @Test
    fun preferencesKeepTheOrderAcrossReads() {
        val preferences: ManagerUiPreferences = MemoryManagerUiPreferences()
        assertEquals(emptyList(), preferences.homeAppOrder)
        preferences.homeAppOrder = listOf("com.beta", "com.alpha")
        assertEquals(listOf("com.beta", "com.alpha"), preferences.homeAppOrder)
        assertEquals(true, preferences.configuredAccountsExpanded)
    }

    @Test
    fun hiddenAppsStayOutOfTheHomeListAndSearchUntilRevealed() {
        val alpha = PackageSnapshot(
            packageName = "com.alpha",
            activeSlot = "base",
            slots = listOf(SlotSnapshot("base", "Base")),
            bindingState = BindingState.Ready,
        )
        val beta = alpha.copy(packageName = "com.beta")
        val state = SlotsUiState(
            installedApps = listOf(
                InstalledApp("com.alpha", "Alpha"),
                InstalledApp("com.beta", "Beta"),
            ),
            packages = listOf(alpha, beta),
            hiddenAppPackages = setOf("com.alpha"),
        )

        assertEquals(listOf("com.beta"), state.orderedManagedApps().map(InstalledApp::packageName))
        assertEquals(emptyList(), state.orderedManagedApps(query = "Alpha"))
        assertTrue(state.hasHiddenConfiguredApps())

        val revealed = state.copy(hiddenAppsRevealed = true)
        assertEquals(
            listOf("com.alpha", "com.beta"),
            revealed.orderedManagedApps().map(InstalledApp::packageName),
        )
        assertEquals(
            listOf("com.alpha"),
            revealed.orderedManagedApps(query = "Alpha").map(InstalledApp::packageName),
        )
        assertFalse(revealed.copy(hiddenAppPackages = emptySet()).hasHiddenConfiguredApps())
        assertFalse(state.copy(hiddenAppPackages = setOf("com.missing")).hasHiddenConfiguredApps())
    }
}
