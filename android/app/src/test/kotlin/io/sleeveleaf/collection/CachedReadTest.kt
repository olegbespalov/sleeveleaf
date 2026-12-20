package io.sleeveleaf.collection

import java.io.IOException
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class CachedReadTest {
    @Test fun screensShareOneReadUntilTheNextChange() = runBlocking {
        val changes = MutableStateFlow(0L)
        var calls = 0
        val data = changes.cachedRead { ++calls }
        val screens = List(3) { async { data.first() } }
        assertEquals(listOf(1, 1, 1), screens.map { it.await() })
        assertEquals(1, data.first())
        changes.value++
        assertEquals(2, data.first())
    }

    @Test fun failedAndSupersededReadsAreNotReplayed() {
        val changes = MutableStateFlow(0L)
        var calls = 0
        val data = changes.cachedRead {
            when (++calls) {
                1 -> throw IOException()
                2 -> changes.value++
            }
            calls
        }
        assertThrows(IOException::class.java) { runBlocking { data.first() } }
        runBlocking { withTimeout(5000) { assertEquals(3, data.first()) } }
    }
}
