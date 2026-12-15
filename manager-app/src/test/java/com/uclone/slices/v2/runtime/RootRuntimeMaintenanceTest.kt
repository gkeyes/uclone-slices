package com.uclone.slices.v2.runtime

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.OutputStream
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertTrue

class RootRuntimeMaintenanceTest {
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
