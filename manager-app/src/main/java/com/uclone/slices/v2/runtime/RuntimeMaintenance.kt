package com.uclone.slices.v2.runtime

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible

/**
 * User-triggered recovery for the Runtime process itself. Restarting reuses the module's own
 * `service.sh` in restart mode, which restarts the Runtime even when it looks healthy. A module
 * install also lets the service replace the namespace anchor left by the previous install.
 */
interface RuntimeMaintenance {
    suspend fun restartRuntime(): Boolean

    suspend fun readLogTail(): RuntimeLogTail?
}

internal class NoRuntimeMaintenance : RuntimeMaintenance {
    override suspend fun restartRuntime(): Boolean = false

    override suspend fun readLogTail(): RuntimeLogTail? = null
}

class RootRuntimeMaintenance internal constructor(
    private val processStarter: (String) -> Process = { command ->
        startRootShell(command)
    },
) : RuntimeMaintenance {
    override suspend fun restartRuntime(): Boolean =
        run(RESTART_COMMAND)?.let { it.exitCode == 0 } ?: false

    override suspend fun readLogTail(): RuntimeLogTail? =
        run(LOG_COMMAND)?.takeIf { it.exitCode == 0 }?.let { RuntimeLogTail.fromOutput(it.stdout) }

    private suspend fun run(command: String): CommandResult? = runInterruptible(Dispatchers.IO) {
        val process = try {
            processStarter(command)
        } catch (interrupted: InterruptedException) {
            throw interrupted
        } catch (_: Exception) {
            return@runInterruptible null
        }
        try {
            process.outputStream.close()
            val stdout = process.inputStream.bufferedReader().use { it.readText() }
            val exitCode = process.waitFor()
            CommandResult(exitCode, stdout)
        } catch (interrupted: InterruptedException) {
            throw interrupted
        } catch (_: Exception) {
            null
        } finally {
            if (process.isAlive) process.destroy()
        }
    }

    private data class CommandResult(val exitCode: Int, val stdout: String)

    private companion object {
        const val MODULE = "/data/adb/modules/uclone-slices-v2"
        const val RUNTIME_ROOT = "/data/adb/uclone-slices-v2"

        // service.sh returns right after starting ucloned in the background; "restart" stops a
        // healthy Runtime as well. Wait until its socket appears or that process is gone,
        // whichever happens first.
        const val RESTART_COMMAND =
            "[ -f $MODULE/service.sh ] && [ ! -f $MODULE/disable ] && " +
                "/system/bin/sh $MODULE/service.sh restart && " +
                "PID=\$(cat $RUNTIME_ROOT/ucloned.pid 2>/dev/null); " +
                "while [ ! -S $RUNTIME_ROOT/runtime.sock ] && [ -n \"\$PID\" ] && " +
                "kill -0 \"\$PID\" 2>/dev/null; do sleep 0.2; done; " +
                "[ -S $RUNTIME_ROOT/runtime.sock ]"

        // Mark the boundary even when the current file is empty, missing or truncated.
        const val LOG_COMMAND =
            "tail -n 40 $RUNTIME_ROOT/ucloned.log.1 2>/dev/null; printf '\\000'; " +
                "tail -n 40 $RUNTIME_ROOT/ucloned.log 2>/dev/null; true"
    }
}
