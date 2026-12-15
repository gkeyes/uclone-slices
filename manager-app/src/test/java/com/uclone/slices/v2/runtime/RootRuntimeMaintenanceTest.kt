package com.uclone.slices.v2.runtime

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.OutputStream
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class RootRuntimeMaintenanceTest {
    @Test
    fun onlyTheLatestExplicitStartupFailureIsActionable() {
        val start = "ucloned start 2026-12-15 09:11:00 build=old\n"
        val anchor = "runtime namespace anchor could not be started; a reboot is required"
        val mismatch = "Error: \"module configuration does not match the executable build\""
        assertEquals(RuntimeStartupIssue.Anchor, RuntimeLogTail(start + anchor).issue)
        assertEquals(RuntimeStartupIssue.ModuleMismatch, RuntimeLogTail(start + mismatch).issue)
        assertNull(RuntimeLogTail(anchor).issue)
        assertNull(RuntimeLogTail(start + anchor + "\n" + start).issue)
        assertNull(RuntimeLogTail(start + "unrelated: $anchor").issue)
        assertNull(RuntimeLogTail(start + anchor + "\nother error").issue)
        for (current in listOf("", "tail with no header", start)) {
            val logs = RuntimeLogTail.fromOutput(start + anchor + "\u0000" + current)
            assertNull(logs.issue)
            assertTrue(anchor in logs.text)
        }
    }

    @Test
    fun restartRunsTheModuleServiceInRestartMode() = runBlocking {
        var command = ""
        val maintenance = RootRuntimeMaintenance { started ->
            command = started
            EmptyProcess()
        }

        assertTrue(maintenance.restartRuntime())
        assertTrue("service.sh restart" in command, command)
        assertTrue("/data/adb/uclone-slices-v2/runtime.sock" in command, command)
    }
}

private class EmptyProcess : Process() {
    private val output = ByteArrayOutputStream()

    override fun getOutputStream(): OutputStream = output

    override fun getInputStream(): InputStream = ByteArrayInputStream(ByteArray(0))

    override fun getErrorStream(): InputStream = ByteArrayInputStream(ByteArray(0))

    override fun waitFor(): Int = 0

    override fun exitValue(): Int = 0

    override fun destroy() = Unit
}
