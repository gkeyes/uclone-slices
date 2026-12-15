package com.uclone.slices.v2.runtime

import com.uclone.slices.v2.BuildConfig
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

class RootRuntimeClient internal constructor(
    private val processStarter: (String) -> Process = ::startRootShell,
) : RuntimeClient {
    override suspend fun execute(command: RuntimeCommand): RuntimeReply {
        val output = exchange(RPC_COMMAND, command) ?: return RuntimeReply.TransportFailure
        return decode(output.trim())
    }

    override suspend fun probeAndList(): RuntimeRefresh {
        val failure = RuntimeRefresh(RuntimeReply.TransportFailure)
        val output = exchange(REFRESH_COMMAND, RuntimeCommand.Probe) ?: return failure
        // A truncated second response is not a successful refresh. Never reissue the request.
        if (!output.endsWith('\n')) return failure
        val frames = output.dropLast(1).split('\n', limit = 3)
        val probe = decode(frames.first())
        if (probe !is RuntimeReply.Capabilities || !probe.matchesManager) {
            return if (frames.size == 1) RuntimeRefresh(probe) else failure
        }
        if (frames.size != 2) return failure
        return RuntimeRefresh(probe, decode(frames[1]))
    }

    private fun decode(frame: String): RuntimeReply =
        runCatching { RuntimeProtocol.decode(frame) }.getOrElse { RuntimeReply.TransportFailure }

    private suspend fun exchange(shell: String, command: RuntimeCommand): String? = withContext(Dispatchers.IO) {
        suspendCancellableCoroutine { result ->
            val process = try {
                processStarter(shell)
            } catch (_: Exception) {
                result.resume(null)
                return@suspendCancellableCoroutine
            }
            // Process pipe reads need not respond to a thread interrupt. Closing the process
            // on cancellation also prevents a stale helper waiting on an abandoned refresh.
            result.invokeOnCancellation { process.destroy() }
            val reply = try {
                process.outputStream.use {
                    it.write((RuntimeProtocol.encode(command) + "\n").toByteArray())
                }
                val output = process.inputStream.bufferedReader().use { it.readText() }
                output.takeIf { process.waitFor() == 0 }
            } catch (_: Exception) {
                null
            } finally {
                if (process.isAlive) process.destroy()
            }
            result.resume(reply)
        }
    }

    private companion object {
        const val RPC_COMMAND = "/data/adb/modules/uclone-slices-v2/bin/slotctl rpc"
        const val REFRESH_COMMAND = "UCLONE_REFRESH_BUILD_ID=${BuildConfig.RUNTIME_PROTOCOL_BUILD_ID} $RPC_COMMAND"
    }
}
