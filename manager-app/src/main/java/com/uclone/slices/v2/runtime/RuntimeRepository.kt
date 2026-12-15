package com.uclone.slices.v2.runtime

import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * The one way the Manager talks to the Runtime. Every screen and the backup service share this
 * single instance (owned by [com.uclone.slices.v2.SlicesApplication]), and its [Mutex] serializes
 * the commands: a refresh on the spaces screens can never interleave with a backup or restore
 * step, instead of relying on the Runtime answering `io_busy`.
 *
 * A refresh holds the same lock for both requests; call the transport directly, never this
 * repository's execute() inside the lock. Reconciliation runs after the lock is released.
 */
class RuntimeRepository(
    private val transport: RuntimeClient,
) : RuntimeClient {
    private val mutex = Mutex()

    override suspend fun execute(command: RuntimeCommand): RuntimeReply =
        mutex.withLock { transport.execute(command) }

    override suspend fun probeAndList(): RuntimeRefresh =
        mutex.withLock { transport.probeAndList() }
}
