package io.sleeveleaf.scanner

import java.util.UUID
import kotlinx.coroutines.CancellationException

internal enum class DeliveryStatus { ACKNOWLEDGED, REJECTED, TOO_LARGE, UNCONFIRMED, STORAGE_ERROR }

internal data class DraftDelivery(val draft: SavedDraft, val status: DeliveryStatus)

internal suspend fun deliverDraft(
    draft: SavedDraft,
    persist: suspend (SavedDraft) -> Unit,
    send: suspend (SavedDraft) -> Unit
): DraftDelivery {
    val pending = draft.copy(pending = true)
    if (!persistDraft(pending, persist)) return DraftDelivery(draft, DeliveryStatus.STORAGE_ERROR)

    val status = try {
        send(pending)
        DeliveryStatus.ACKNOWLEDGED
    } catch (e: CancellationException) {
        throw e
    } catch (_: BatchTooLarge) {
        DeliveryStatus.TOO_LARGE
    } catch (_: BadBatch) {
        DeliveryStatus.REJECTED
    } catch (_: Exception) {
        // The desktop may already have committed this ID. Keep the same batch for retry.
        return DraftDelivery(pending, DeliveryStatus.UNCONFIRMED)
    }
    val settled = if (status == DeliveryStatus.ACKNOWLEDGED) {
        pending.copy(lines = emptyList(), retired = emptyMap(), pending = false, id = UUID.randomUUID().toString())
    } else {
        pending.copy(pending = false)
    }
    return if (persistDraft(settled, persist)) {
        DraftDelivery(settled, status)
    } else {
        DraftDelivery(pending, DeliveryStatus.STORAGE_ERROR)
    }
}

private suspend fun persistDraft(draft: SavedDraft, persist: suspend (SavedDraft) -> Unit): Boolean = try {
    persist(draft)
    true
} catch (e: CancellationException) {
    throw e
} catch (_: Exception) {
    false
}
