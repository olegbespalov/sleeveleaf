package io.sleeveleaf.collection

import java.util.UUID
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class CollectionEditsTest {
    private val source = Source(UUID.randomUUID(), UUID.randomUUID())
    private val foil = checkNotNull(javaClass.getResourceAsStream("/chunk-0.json")).bufferedReader().use {
        Json.decodeFromString<List<Position>>(it.readText()).single { row -> row.location == "Binder B" }
    }
    private val edit = Edit(source, UUID.randomUUID(), foil.changeTo(2))
    private val applied = Outcome.Applied(foil.key, 2, "committed")

    @Test fun unsentChangesCollapseButAFrozenRequestNeverChanges() {
        val queued = PendingEdit(edit, foil)
        assertNull(queued.withQuantity(foil.quantity))
        assertEquals(foil.changeTo(0), queued.withQuantity(0)?.edit?.change)
        val later = checkNotNull(queued.copy(sent = true).withQuantity(0))
        assertEquals(edit, later.edit)
        assertEquals(0, later.desired)
        val committed = foil.copy(quantity = 2, revision = "committed")
        val deletion = checkNotNull(later.afterReceipt(applied, committed))
        assertNotEquals(edit.operationId, deletion.edit.operationId)
        assertEquals(committed.changeTo(0), deletion.edit.change)
        assertFalse(deletion.sent)
    }

    @Test fun laterRemovalCannotDeleteARecreatedPositionEvenWhenItsCountMatches() {
        val pending = PendingEdit(edit, foil, sent = true, laterQuantity = 0)
        val recreated = foil.copy(quantity = 2, revision = "different")
        for (current in listOf(recreated, null)) {
            val review = checkNotNull(pending.afterReceipt(applied, current))
            assertTrue(review.review)
            assertEquals(current, review.current)
            assertEquals(0, review.desired)
        }
    }

    @Test fun unrelatedAndMalformedAcknowledgementsCannotSettleTheEdit() {
        val item = PendingEdit(edit, foil, sent = true)
        val other = foil.key.copy(finish = Finish.ETCHED)
        for (reply in listOf(
            applied.copy(quantity = 1),
            applied.copy(key = other),
            applied.copy(revision = null),
            Outcome.Conflict(foil.copy(key = other)),
            Outcome.Restored(source)
        )) {
            assertThrows(IllegalArgumentException::class.java) { item.validateReply(reply) }
        }
        item.validateReply(applied)
    }

    @Test fun manualLanguageUsesDesktopNormalizationWithoutChangingTheRequest() {
        val card = ManualCard("Bell", "  ＥＮ  ΟΣ  ", Finish.FOIL, 1)
        val queued = PendingEdit(Edit(source, UUID.randomUUID(), Change.Add(card)), null)
        assertEquals("en  οσ", queued.display().key.language)
        assertEquals(Change.Add(card), queued.edit.change)
    }

    @Test fun numberedAdditionsShareOnlyTheirGalleryGroup() {
        val card = ManualCard("Bell", "en", Finish.NONFOIL, 1, set = "GRD", collectorNumber = "7a")
        fun local(value: ManualCard) = PendingEdit(Edit(source, UUID.randomUUID(), Change.Add(value)), null).display()
        val first = local(card)
        val second = local(card.copy(set = "grd"))
        assertEquals(first.groupId, second.groupId)
        assertNotEquals(first.key, second.key)
        assertNotEquals(first.groupId, local(card.copy(collectorNumber = "7")).groupId)
        assertNotEquals(first.groupId, local(card.copy(set = "abc")).groupId)
        for (incomplete in listOf(card.copy(set = null), card.copy(collectorNumber = null))) {
            assertNotEquals(local(incomplete).groupId, local(incomplete).groupId)
        }
    }

    @Test fun manualEntryAllowsUnknownFieldsAndRejectsInvalidCountsAndInternalNumbers() {
        val card = ManualCard("Bell", "Ancient Greek", Finish.ETCHED, 1)
        assertTrue(card.valid())
        assertTrue(card.copy(set = "grd", collectorNumber = "7a", quantity = MAX_QUANTITY).valid())
        assertFalse(card.copy(language = " ").valid())
        assertFalse(card.copy(collectorNumber = "manual:private").valid())
        assertFalse(card.copy(quantity = 0).valid())
        assertFalse(card.copy(quantity = MAX_QUANTITY + 1).valid())
    }
}
