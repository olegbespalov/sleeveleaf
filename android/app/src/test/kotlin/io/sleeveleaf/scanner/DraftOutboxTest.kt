package io.sleeveleaf.scanner

import java.io.EOFException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DraftOutboxTest {
    @Test fun explicitSizeRejectionUnlocksTheOriginalDraftEvenOnRetry() = runBlocking {
        val draft = SavedDraft(lines = listOf(DraftLine("card", "en", "foil", 1)), pending = true)
        var stored = draft
        val delivery = deliverDraft(draft, { stored = it }) { checkBatchStatus(413) }
        assertEquals(DeliveryStatus.TOO_LARGE, delivery.status)
        assertEquals(draft.copy(pending = false), stored)
        assertEquals(stored, delivery.draft)
    }

    @Test fun lostAcknowledgementKeepsTheSavedBatchForRetry() = runBlocking {
        val card = Card("en-47a", "47a", "Paper Lantern", null, "en", listOf("nonfoil"))
        val draft = SavedDraft(
            index = SetIndex("demo", "Paper Garden", listOf(card)),
            lines = listOf(DraftLine(card.id, "en", "nonfoil", 2))
        )
        var stored = draft
        val persist: suspend (SavedDraft) -> Unit = { stored = it }
        val committed = mutableSetOf<String>()
        val lost = deliverDraft(draft, persist) { sent ->
            assertTrue(stored.pending)
            assertEquals(stored.id, sent.id)
            assertEquals(stored.lines, sent.lines)
            committed.add(sent.id)
            throw EOFException("The desktop committed the batch, but the reply was lost")
        }

        assertEquals(DeliveryStatus.UNCONFIRMED, lost.status)
        assertTrue(stored.pending)
        assertEquals(draft.id, stored.id)
        assertEquals(draft.lines, stored.lines)

        val retry = deliverDraft(stored, persist) { sent ->
            assertTrue(stored.pending)
            assertEquals(draft.lines, sent.lines)
            assertFalse("The retry must use the committed batch ID", committed.add(sent.id))
        }

        assertEquals(DeliveryStatus.ACKNOWLEDGED, retry.status)
        assertTrue(stored.lines.isEmpty())
        assertFalse(stored.pending)
        assertNotEquals(draft.id, stored.id)
    }
}
