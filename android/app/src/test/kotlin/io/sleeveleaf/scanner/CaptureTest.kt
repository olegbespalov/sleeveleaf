package io.sleeveleaf.scanner

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class CaptureTest {
    @Test fun decodeRunsOffTheCallerAndClosesBeforeDelivery() = runBlocking {
        val caller = Thread.currentThread()
        var closed = false
        var delivered = false
        processCapture(AutoCloseable { closed = true }, { Thread.currentThread() }, { worker ->
            assertNotSame(caller, worker)
            assertSame(caller, Thread.currentThread())
            assertTrue(closed)
            delivered = true
        }, { error("unexpected failure") }).join()
        assertTrue(delivered)
    }

    @Test fun failedAndLateFramesAreClosedExactlyOnce() = runBlocking {
        var closed = 0
        var failures = 0
        val gone = CoroutineScope(Job()).apply { cancel() }
        for (scope in listOf(this, gone)) {
            scope.processCapture(
                AutoCloseable { closed++ },
                { error("bad image") },
                { error("unexpected delivery") },
                { failures++ }
            ).join()
        }
        assertEquals(2, closed)
        assertEquals(1, failures)
    }
}
