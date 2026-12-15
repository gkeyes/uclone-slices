package com.uclone.slices.v2.ui

import kotlin.test.Test
import kotlin.test.assertEquals

class TitleCollapseTest {
    @Test
    fun tallerTitleAndItemSpacingDelayFullCollapse() {
        // The same scroll distance should collapse a one-line title faster than a wrapped title.
        assertEquals(0.75f, titleCollapseFraction(true, 0, 48, 52, 12))
        assertEquals(0.5f, titleCollapseFraction(true, 0, 48, 84, 12))
        assertEquals(0.875f, titleCollapseFraction(true, 0, 84, 84, 12))
        assertEquals(1f, titleCollapseFraction(true, 0, 96, 84, 12))
    }

    @Test
    fun firstFrameAndUnmeasuredTitleStayExpanded() {
        assertEquals(0f, titleCollapseFraction(false, 2, 0, null, 0))
        assertEquals(0f, titleCollapseFraction(true, 0, 0, 52, 12))
        assertEquals(0f, titleCollapseFraction(true, 0, 28, null, 12))
        assertEquals(0f, titleCollapseFraction(true, 0, 28, 0, 12))
    }

    @Test
    fun titleRemainsCollapsedAfterLeavingTheVisibleItems() {
        assertEquals(1f, titleCollapseFraction(true, 1, 0, null, 12))
    }
}
