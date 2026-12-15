package com.uclone.slices.v2.runtime

import com.uclone.slices.v2.BuildConfig

/** A local pair of existing replies, not a new daemon operation. */
data class RuntimeRefresh(val probe: RuntimeReply, val packages: RuntimeReply? = null)

internal val RuntimeReply.Capabilities.matchesManager: Boolean
    get() = buildId == BuildConfig.RUNTIME_PROTOCOL_BUILD_ID &&
        binaryBuildId == BuildConfig.RUNTIME_PROTOCOL_BUILD_ID

interface RuntimeClient {
    suspend fun execute(command: RuntimeCommand): RuntimeReply

    suspend fun probeAndList(): RuntimeRefresh {
        val probe = execute(RuntimeCommand.Probe)
        return if (probe is RuntimeReply.Capabilities && probe.matchesManager) {
            RuntimeRefresh(probe, execute(RuntimeCommand.ListPackages))
        } else {
            RuntimeRefresh(probe)
        }
    }
}
