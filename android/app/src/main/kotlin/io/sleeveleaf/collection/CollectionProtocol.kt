@file:UseSerializers(UuidSerializer::class)

package io.sleeveleaf.collection

import java.io.DataInputStream
import java.io.InputStream
import java.security.MessageDigest
import java.util.UUID
import java.util.zip.GZIPInputStream
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.UseSerializers
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.Json

// Wire types for docs/collection-sync.md. Scanner credentials and payloads stay separate.
internal const val MAX_CHUNK_BYTES = 1024 * 1024
internal const val MAX_MANIFEST_BYTES = 4 * 1024 * 1024
internal const val MAX_SNAPSHOT_BYTES = 256L * 1024 * 1024
internal const val MAX_SNAPSHOT_POSITIONS = 250_000
private val snapshotIdPattern = Regex("[A-Za-z0-9_-]{1,128}")
private val chunkDigestPattern = Regex("[0-9a-f]{64}")

private object UuidSerializer : KSerializer<UUID> {
    override val descriptor = PrimitiveSerialDescriptor("UUID", PrimitiveKind.STRING)

    override fun deserialize(decoder: Decoder): UUID {
        val text = decoder.decodeString()
        return UUID.fromString(text).also { require(it.toString() == text) }
    }

    override fun serialize(encoder: Encoder, value: UUID) = encoder.encodeString(value.toString())
}

@Serializable
internal enum class Protocol {
    @SerialName("sleeveleaf.collection/1")
    V1
}

@Serializable
internal data class Message<T>(val protocol: Protocol, val body: T)

@Serializable
internal class PairingCode(
    val endpoint: String,
    @SerialName("public_key_sha256") val publicKeySha256: String,
    val secret: String
)

@Serializable
internal class PairRequest(val secret: String, @SerialName("device_name") val deviceName: String)

@Serializable
internal class Paired(@SerialName("device_id") val deviceId: UUID, val credential: String, val source: Source)

@Serializable
internal data class Source(@SerialName("collection_id") val collectionId: UUID, val generation: UUID)

@Serializable
internal enum class Finish {
    @SerialName("nonfoil")
    NONFOIL,

    @SerialName("foil")
    FOIL,

    @SerialName("etched")
    ETCHED
}

@Serializable
internal data class PositionKey(
    @SerialName("printing_id") val printingId: String,
    val language: String,
    val finish: Finish
)

@Serializable
internal data class Position(
    val key: PositionKey,
    val revision: String,
    @SerialName("group_id") val groupId: String,
    val quantity: Int,
    @SerialName("in_deck") val inDeck: Boolean,
    val name: String,
    @SerialName("printed_name") val printedName: String?,
    @SerialName("search_names") val searchNames: List<String>,
    val set: String?,
    @SerialName("set_name") val setName: String?,
    @SerialName("set_size") val setSize: Int?,
    @SerialName("collector_number") val collectorNumber: String?,
    @SerialName("release_year") val releaseYear: Int?,
    @SerialName("last_added_at") val lastAddedAt: Long?,
    val location: String?,
    @SerialName("reference_art") val referenceArt: Boolean,
    @SerialName("set_owned") val setOwned: Int? = null,
    @SerialName("gallery_v1") val gallery: GalleryFields? = null,
    @SerialName("details_v1") val details: CardDetails? = null
)

@Serializable
internal data class GalleryFields(
    val types: List<String>,
    val colors: List<String>?,
    val rarity: String?,
    val token: Boolean,
    val factions: List<String>,
    val artists: List<String>,
    val universe: String,
    @SerialName("set_year") val setYear: Int?,
    @SerialName("counts_for_progress") val countsForProgress: Boolean
)

@Serializable
internal data class Manifest(
    val source: Source,
    @SerialName("snapshot_id") val snapshotId: String,
    @SerialName("position_count") val positionCount: Int,
    val chunks: List<Chunk>,
    @SerialName("library_v1") val library: Library? = null
) {
    val transfers get() = chunks + library?.history.orEmpty()

    fun validate() {
        require(snapshotId.matches(snapshotIdPattern))
        require(positionCount in 0..MAX_SNAPSHOT_POSITIONS && chunks.size <= positionCount)
        library?.let {
            require(it.market == "cardmarket" || it.market == "scryfall")
            require(it.decks.all { (id, name) -> UUID.fromString(id).toString() == id && name.isNotBlank() })
        }
        for (chunk in transfers) {
            require(chunk.bytes in 1..MAX_CHUNK_BYTES && chunk.positions in 1..chunk.bytes)
            require(chunkDigestPattern.matches(chunk.sha256))
        }
        require(chunks.sumOf { it.positions.toLong() } == positionCount.toLong())
        require(transfers.sumOf { it.bytes.toLong() } <= MAX_SNAPSHOT_BYTES)
    }
}

internal fun decodeCollectionManifest(raw: ByteArray, expectedSource: Source): Manifest {
    require(raw.size in 1..MAX_MANIFEST_BYTES)
    val message = Json.decodeFromString<Message<Manifest>>(raw.decodeToString(throwOnInvalidSequence = true))
    require(message.protocol == Protocol.V1)
    return message.body.also {
        require(it.source == expectedSource) { "Manifest source differs from the authenticated source" }
        it.validate()
    }
}

@Serializable
internal data class Chunk(val bytes: Int, val positions: Int, val sha256: String) {
    /** Read a raw gzip response with transparent HTTP decompression disabled. */
    fun readGzip(input: InputStream): ByteArray {
        require(bytes in 1..MAX_CHUNK_BYTES)
        val raw = ByteArray(bytes)
        DataInputStream(GZIPInputStream(input)).use {
            it.readFully(raw)
            require(it.read() == -1)
        }
        return raw
    }

    inline fun <reified T> records(raw: ByteArray): List<T> {
        require(raw.size == bytes && bytes <= MAX_CHUNK_BYTES)
        require(MessageDigest.getInstance("SHA-256").digest(raw).toHexString() == sha256)
        val rows = Json.decodeFromString<List<T>>(raw.decodeToString(throwOnInvalidSequence = true))
        require(positions > 0 && rows.size == positions)
        return rows
    }

    fun decode(raw: ByteArray): List<Position> {
        val rows = records<Position>(raw)
        for (row in rows) {
            require(row.quantity in 1..MAX_QUANTITY)
            require(row.key.printingId.isNotBlank() && row.key.language.isNotBlank())
            require(row.revision.isNotBlank() && row.groupId.isNotBlank())
            require(row.setSize == null || row.setSize >= 0)
            require(row.setOwned == null || row.setOwned >= 0)
        }
        return rows
    }
}

@Serializable
internal data class ManualCard(
    val name: String,
    val language: String,
    val finish: Finish,
    val quantity: Int,
    val set: String? = null,
    @SerialName("set_name") val setName: String? = null,
    @SerialName("collector_number") val collectorNumber: String? = null
)

@Serializable
internal data class Edit(val source: Source, @SerialName("operation_id") val operationId: UUID, val change: Change)

@Serializable
internal sealed interface Change {
    @Serializable
    @SerialName("add")
    data class Add(val card: ManualCard) : Change

    @Serializable
    @SerialName("set_quantity")
    data class SetQuantity(val key: PositionKey, val revision: String, val quantity: Int) : Change

    @Serializable
    @SerialName("remove")
    data class Remove(val key: PositionKey, val revision: String) : Change
}

@Serializable
internal data class EditReply(@SerialName("operation_id") val operationId: UUID, val outcome: Outcome)

@Serializable
internal sealed interface Outcome {
    @Serializable
    @SerialName("applied")
    data class Applied(val key: PositionKey, val quantity: Int, val revision: String?) : Outcome

    @Serializable
    @SerialName("conflict")
    data class Conflict(val current: Position?) : Outcome

    @Serializable
    @SerialName("restored")
    data class Restored(val source: Source) : Outcome

    @Serializable
    @SerialName("rejected")
    data class Rejected(val reason: Rejection) : Outcome
}

@Serializable
internal enum class Rejection {
    @SerialName("operation_id_reused")
    OPERATION_ID_REUSED,

    @SerialName("invalid_edit")
    INVALID_EDIT,

    @SerialName("wrong_collection")
    WRONG_COLLECTION
}
