package io.sleeveleaf.collection

import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.security.MessageDigest
import java.util.zip.GZIPOutputStream
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class CollectionProtocolTest {
    private fun bytes(file: String) = checkNotNull(javaClass.getResourceAsStream("/$file.json")).use { it.readBytes() }

    private fun fixture(file: String) = Json.parseToJsonElement(bytes(file).decodeToString()).jsonObject

    private inline fun <reified T> message(data: JsonElement): T {
        val decoded = Json.decodeFromJsonElement<Message<T>>(data)
        assertEquals(data, Json.encodeToJsonElement(decoded))
        return decoded.body
    }

    private val manifest = message<Manifest>(fixture("manifest"))

    @Test fun pairingUsesTheApprovedCollectionAndSeparateCredentials() {
        val data = fixture("pairing")
        val qr = message<PairingCode>(data.getValue("qr"))
        val request = message<PairRequest>(data.getValue("request"))
        val approved = message<Paired>(data.getValue("approved"))
        assertEquals(qr.secret, request.secret)
        assertNotEquals(qr.secret, approved.credential)
        assertEquals(manifest.source, approved.source)
    }

    @Test fun anUnknownVersionCannotReplaceTheCollection() {
        val future = JsonObject(fixture("manifest") + ("protocol" to JsonPrimitive("sleeveleaf.collection/2")))
        assertThrows(IllegalArgumentException::class.java) { message<Manifest>(future) }
    }

    @Test fun protocolUuidsRequireLowercaseHyphenatedText() {
        val cases = Json.decodeFromJsonElement<Map<String, List<String>>>(fixture("uuids"))
        val source = Json.encodeToJsonElement(manifest.source).jsonObject
        fun decode(id: String) = Json.decodeFromJsonElement<Source>(
            JsonObject(source + ("collection_id" to JsonPrimitive(id)))
        )
        for (id in cases.getValue("valid")) assertEquals(id, decode(id).collectionId.toString())
        for (id in cases.getValue("invalid")) {
            assertThrows(id, IllegalArgumentException::class.java) { decode(id) }
        }
    }

    @Test fun snapshotIdsMustFitOnePathSegmentEvenForEmptySnapshots() {
        val cases = Json.decodeFromJsonElement<Map<String, List<String>>>(fixture("snapshot-ids"))
        val empty = manifest.copy(positionCount = 0, chunks = emptyList())
        for (id in cases.getValue("valid")) empty.copy(snapshotId = id).validate()
        for (id in cases.getValue("invalid")) {
            assertThrows(id, IllegalArgumentException::class.java) {
                runBlocking { empty.copy(snapshotId = id).stage(flowOf()) {} }
            }
        }
    }

    @Test fun repeatedKeysAcrossChunksInvalidateTheSnapshot() {
        val first = bytes("chunk-0")
        val chunk = manifest.chunks.first()
        val repeated = manifest.copy(positionCount = 2 * chunk.positions, chunks = listOf(chunk, chunk))
        var written = 0
        assertThrows(IllegalArgumentException::class.java) {
            runBlocking { repeated.stage(flowOf(first, first)) { written += it.size } }
        }
        assertEquals(chunk.positions, written)
    }

    @Test fun repeatedKeysWithinAChunkAreRejectedEvenIfQuantitiesDiffer() {
        val row = manifest.chunks.first().decode(bytes("chunk-0")).first()
        val raw = Json.encodeToString(listOf(row, row.copy(quantity = row.quantity + 1))).encodeToByteArray()
        val chunk = Chunk(raw.size, 2, MessageDigest.getInstance("SHA-256").digest(raw).toHexString())
        val repeated = manifest.copy(positionCount = 2, chunks = listOf(chunk))
        assertThrows(IllegalArgumentException::class.java) {
            runBlocking { repeated.stage(flowOf(raw)) { error("Invalid chunk reached storage") } }
        }
    }

    @Test fun exactPositionsRemainDistinctWithinGalleryGroups() = runBlocking {
        val positions = mutableListOf<Position>()
        manifest.stage(flowOf(bytes("chunk-0"), bytes("chunk-1"))) { rows -> positions.addAll(rows) }
        val garden = positions.filter { it.set == "grd" }
        assertTrue(garden.all { it.collectorNumber == "7a" && it.setSize == 10 })
        assertTrue(garden.all { it.setOwned == 1 })
        assertEquals(1, garden.map { it.groupId }.distinct().size)
        val variants = garden.associateBy { it.key.language to it.key.finish }
        val english = variants.getValue("en" to Finish.NONFOIL)
        assertEquals(2, english.quantity)
        assertEquals("Box A", english.location)
        assertEquals("Binder B", variants.getValue("de" to Finish.FOIL).location)
        assertEquals("Binder C", variants.getValue("de" to Finish.ETCHED).location)
        assertEquals(2, garden.filter { it.key.finish != Finish.NONFOIL }.sumOf { it.quantity })

        val river = positions.filter { it.set == "rvr" }
        assertEquals(river[0].groupId, river[1].groupId)
        assertNotEquals(english.groupId, river[0].groupId)
        assertNotEquals(river[0].key, river[1].key)
        assertTrue(river.all { it.key.language == "ancient greek" && it.referenceArt })
        assertTrue(river.all { it.setOwned == 1 && it.setSize == null })
        val manual = positions.filter { it.collectorNumber == null && it.set == null }
        assertNotEquals(manual[0].key, manual[1].key)
        assertNotEquals(manual[0].groupId, manual[1].groupId)
    }

    @Test fun gzipIsBoundedByTheDeclaredUncompressedLength() {
        val chunk = manifest.chunks.first()
        val output = ByteArrayOutputStream()
        GZIPOutputStream(output).use { it.write(bytes("chunk-0")) }
        val compressed = output.toByteArray()
        assertEquals(chunk.positions, chunk.decode(chunk.readGzip(compressed.inputStream())).size)
        assertThrows(IllegalArgumentException::class.java) {
            chunk.copy(bytes = chunk.bytes - 1).readGzip(compressed.inputStream())
        }
        assertThrows(EOFException::class.java) {
            chunk.copy(bytes = chunk.bytes + 1).readGzip(compressed.inputStream())
        }
    }

    @Test fun interruptedAndCorruptTransfersCannotBeMistakenForEmptyCollections() {
        val first = bytes("chunk-0")
        assertThrows(IllegalArgumentException::class.java) {
            runBlocking { manifest.stage(flowOf(first)) {} }
        }
        val chunk = manifest.chunks.first()
        assertThrows(IllegalArgumentException::class.java) { chunk.decode(first.copyOf(first.size - 1)) }
        first[0] = ' '.code.toByte()
        assertThrows(IllegalArgumentException::class.java) { chunk.decode(first) }
        assertThrows(IllegalArgumentException::class.java) {
            manifest.copy(chunks = listOf(chunk.copy(bytes = MAX_CHUNK_BYTES + 1)), positionCount = chunk.positions)
                .validate()
        }
        manifest.copy(positionCount = 0, chunks = emptyList()).validate()
    }

    @Test fun snapshotLimitsAreCheckedBeforeReadingAnyChunks() {
        assertThrows(IllegalArgumentException::class.java) {
            decodeCollectionManifest(ByteArray(MAX_MANIFEST_BYTES + 1), manifest.source)
        }
        val fullChunk = manifest.chunks.first().copy(bytes = MAX_CHUNK_BYTES, positions = 1)
        val excessiveChunks = List((MAX_SNAPSHOT_BYTES / MAX_CHUNK_BYTES).toInt() + 1) { fullChunk }
        assertThrows(IllegalArgumentException::class.java) {
            manifest.copy(chunks = excessiveChunks, positionCount = excessiveChunks.size).validate()
        }
        assertThrows(IllegalArgumentException::class.java) {
            manifest.copy(positionCount = MAX_SNAPSHOT_POSITIONS + 1).validate()
        }
    }

    @Test fun aValidChecksumCannotMakeBlankPositionIdsOrInvalidCountsAcceptable() {
        val row = manifest.chunks.first().decode(bytes("chunk-0")).first()
        val invalid = listOf(
            row.copy(key = row.key.copy(printingId = "")),
            row.copy(key = row.key.copy(language = " ")),
            row.copy(groupId = ""),
            row.copy(revision = ""),
            row.copy(quantity = 0),
            row.copy(setOwned = -1)
        )
        for (position in invalid) {
            val raw = Json.encodeToString(listOf(position)).encodeToByteArray()
            val chunk = Chunk(raw.size, 1, MessageDigest.getInstance("SHA-256").digest(raw).toHexString())
            assertThrows(IllegalArgumentException::class.java) { chunk.decode(raw) }
        }
    }

    @Test fun retriesKeepTheReceiptAndConflictsPreserveTheCurrentValue() {
        val edits = fixture("edits").mapValues { (_, exchange) ->
            val edit = message<Edit>(exchange.jsonObject.getValue("request"))
            val reply = message<EditReply>(exchange.jsonObject.getValue("reply"))
            assertEquals(edit.operationId, reply.operationId)
            assertEquals(manifest.source, edit.source)
            edit to reply.outcome
        }
        val (original, receipt) = edits.getValue("increase")
        assertEquals(edits.getValue("increase"), edits.getValue("retry"))
        val (reused, rejection) = edits.getValue("reused_id")
        assertEquals(original.operationId, reused.operationId)
        assertNotEquals(original.change, reused.change)
        assertEquals(Outcome.Rejected(Rejection.OPERATION_ID_REUSED), rejection)
        val (stale, conflict) = edits.getValue("stale_delete")
        val removal = stale.change as Change.Remove
        val current = checkNotNull((conflict as Outcome.Conflict).current)
        assertEquals(removal.key, current.key)
        assertNotEquals(removal.revision, current.revision)
        assertEquals(3, current.quantity)
        assertEquals(Outcome.Applied(current.key, 3, current.revision), receipt)
        assertEquals(Outcome.Conflict(null), edits.getValue("missing").second)
        val restored = edits.getValue("restored").second as Outcome.Restored
        assertEquals(original.source.collectionId, restored.source.collectionId)
        assertNotEquals(original.source.generation, restored.source.generation)
        val removed = edits.getValue("removed").second as Outcome.Applied
        assertEquals(0, removed.quantity)
        assertNull(removed.revision)
        val manual = edits.getValue("manual").first.change as Change.Add
        assertNull(manual.card.set)
        assertNull(manual.card.collectorNumber)
    }
}
