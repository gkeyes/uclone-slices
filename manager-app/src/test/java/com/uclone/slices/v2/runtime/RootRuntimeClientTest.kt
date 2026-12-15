package com.uclone.slices.v2.runtime

import com.uclone.slices.v2.BuildConfig
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.CountDownLatch
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class RootRuntimeClientTest {
    private val version = BuildConfig.RUNTIME_PROTOCOL_BUILD_ID
    private val identity = """{"ok":{"build_id":"$version","binary_build_id":"$version"}}""" + "\n"
    private val list = """{"ok":{"packages":[]}}""" + "\n"

    @Test
    fun compatibleRefreshStartsOneHelperAndWritesOnlyTheLegacyProbe() = runBlocking {
        val commands = mutableListOf<String>()
        val process = CompletedProcess(identity + list)
        val client = RootRuntimeClient { commands += it; process }
        val refresh = client.probeAndList()

        assertEquals(RuntimeReply.Capabilities(version, version), refresh.probe)
        assertEquals(RuntimeReply.Packages(emptyList()), refresh.packages)
        assertTrue(commands.single().startsWith("UCLONE_REFRESH_BUILD_ID=$version "))
        assertEquals("""{"op":"probe"}""" + "\n", process.writtenText())
    }

    @Test
    fun oldHelperAndListErrorRemainDistinctFromTransportFailure() = runBlocking {
        val old = RootRuntimeClient { CompletedProcess("""{"ok":{"build_id":"old"}}""" + "\n") }
        assertEquals(RuntimeRefresh(RuntimeReply.Capabilities("old")), old.probeAndList())
        val wireError = """{"error":{"code":"state_conflict"}}""" + "\n"
        val client = RootRuntimeClient { CompletedProcess(identity + wireError) }
        assertEquals(RuntimeReply.Error(ErrorCode.StateConflict), client.probeAndList().packages)
    }

    @Test
    fun brokenBatchAndUnknownWriteOutcomeAreNeverReplayed() = runBlocking {
        for (response in listOf("", identity, identity + list.trimEnd(), identity + list + list)) {
            var starts = 0
            val client = RootRuntimeClient { starts++; CompletedProcess(response) }
            assertEquals(RuntimeRefresh(RuntimeReply.TransportFailure), client.probeAndList())
            assertEquals(1, starts)
        }
        val commands = mutableListOf<String>()
        val client = RootRuntimeClient { commands += it; CompletedProcess("", 1) }
        assertEquals(RuntimeReply.TransportFailure, client.execute(RuntimeCommand.Unenroll("com.example.app")))
        assertTrue(commands.single().endsWith("/slotctl rpc"))
        assertTrue("UCLONE_REFRESH_BUILD_ID" !in commands.single())
    }

    @Test
    fun cancellingARefreshClosesItsProcessWhileWaitingForOutput() = runBlocking {
        val reading = CompletableDeferred<Unit>()
        val closed = CountDownLatch(1)
        val process = object : CompletedProcess("") {
            override fun getInputStream(): InputStream = object : InputStream() {
                override fun read(): Int {
                    reading.complete(Unit)
                    closed.await()
                    return -1
                }
            }
            override fun destroy() = closed.countDown()
        }
        val job = launch { RootRuntimeClient { process }.probeAndList() }
        reading.await()
        job.cancelAndJoin()
        assertEquals(0L, closed.count)
    }

    @Test
    fun oneProcessCarriesOneProtocolFrame() = runBlocking {
        val process = CompletedProcess(
            """{"ok":{"build_id":"test"}}""" + "\n",
        )
        val client = RootRuntimeClient { process }

        val reply = client.execute(RuntimeCommand.Probe)

        assertEquals(RuntimeReply.Capabilities("test"), reply)
        assertEquals(
            """{"op":"probe"}""" + "\n",
            process.writtenText(),
        )
    }

    @Test
    fun processStartFailureIsTransportFailure() = runBlocking {
        val client = RootRuntimeClient { error("su unavailable") }

        assertEquals(
            RuntimeReply.TransportFailure,
            client.execute(RuntimeCommand.Probe),
        )
    }

    @Test
    fun nonZeroExitIsTransportFailure() = runBlocking {
        val client = RootRuntimeClient {
            CompletedProcess(response = "", exitCode = 1)
        }

        assertEquals(
            RuntimeReply.TransportFailure,
            client.execute(RuntimeCommand.Probe),
        )
    }

    @Test
    fun malformedFrameIsTransportFailure() = runBlocking {
        val client = RootRuntimeClient {
            CompletedProcess(response = "not-json")
        }

        assertEquals(
            RuntimeReply.TransportFailure,
            client.execute(RuntimeCommand.Probe),
        )
    }

    @Test
    fun validWireOperationFailureRemainsAConnectedRuntimeReply() = runBlocking {
        val client = RootRuntimeClient {
            CompletedProcess("""{"error":{"code":"operation_failed"}}""")
        }

        assertEquals(
            RuntimeReply.Error(ErrorCode.OperationFailed),
            client.execute(RuntimeCommand.Probe),
        )
    }
}

private open class CompletedProcess(
    response: String,
    private val exitCode: Int = 0,
) : Process() {
    private val input = ByteArrayInputStream(response.toByteArray())
    private val output = ByteArrayOutputStream()

    override fun getOutputStream(): OutputStream = output

    override fun getInputStream(): InputStream = input

    override fun getErrorStream(): InputStream = ByteArrayInputStream(ByteArray(0))

    override fun waitFor(): Int = exitCode

    override fun exitValue(): Int = exitCode

    override fun destroy() = Unit

    fun writtenText(): String = output.toByteArray().toString(Charsets.UTF_8)
}
