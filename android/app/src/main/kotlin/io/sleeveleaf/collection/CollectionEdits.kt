package io.sleeveleaf.collection

import java.text.Normalizer
import java.util.UUID

internal const val MAX_QUANTITY = 1_000_000

internal val Change.quantity: Int
    get() = when (this) {
        is Change.Add -> card.quantity
        is Change.SetQuantity -> quantity
        is Change.Remove -> 0
    }

internal val PendingEdit.desired: Int get() = laterQuantity ?: edit.change.quantity

internal val PendingEdit.review: Boolean get() = outcome != null && outcome !is Outcome.Applied

internal fun Position.changeTo(count: Int): Change =
    if (count == 0) Change.Remove(key, revision) else Change.SetQuantity(key, revision, count)

// Match catalog::language_key, including context-independent lowercasing of Greek sigma.
private fun String.languageKey(): String {
    val normalized = Normalizer.normalize(trim(), Normalizer.Form.NFKC)
    return buildString {
        var index = 0
        while (index < normalized.length) {
            val next = index + Character.charCount(normalized.codePointAt(index))
            append(normalized.substring(index, next).lowercase())
            index = next
        }
    }
}

internal fun PendingEdit.display(): Position {
    original?.let { return it.copy(quantity = desired) }
    val card = (edit.change as Change.Add).card
    val temporary = "pending:${edit.operationId}"
    val code = card.set?.lowercase()
    val number = card.collectorNumber
    // Keep an independent edit key even when multiple additions share a tile.
    val group = if (code != null && number != null) "set:${code.length}:$code$number" else temporary
    return Position(
        key = PositionKey(temporary, card.language.languageKey(), card.finish),
        revision = temporary,
        groupId = group,
        quantity = desired,
        name = card.name,
        printedName = null,
        searchNames = listOf(card.name),
        set = code,
        setName = card.setName,
        collectorNumber = number,
        setSize = null,
        releaseYear = null,
        lastAddedAt = null,
        location = null,
        referenceArt = false,
        inDeck = false
    )
}

internal fun ManualCard.valid(): Boolean {
    fun String.validText(limit: Int) = isNotBlank() && codePointCount(0, length) <= limit && none(Char::isISOControl)
    return name.validText(160) && language.validText(64) && quantity in 1..MAX_QUANTITY &&
        (set == null || set.matches(Regex("[a-zA-Z0-9]{2,8}"))) &&
        (setName == null || set != null && setName.validText(160)) &&
        (collectorNumber == null || collectorNumber.validText(64) && !collectorNumber.startsWith("manual:"))
}

internal fun PendingEdit.withQuantity(count: Int): PendingEdit? {
    require(!review && count in 0..MAX_QUANTITY)
    if (sent) return copy(laterQuantity = count.takeUnless { it == edit.change.quantity })
    if (count == (original?.quantity ?: 0)) return null
    val change = original?.changeTo(count) ?: Change.Add((edit.change as Change.Add).card.copy(quantity = count))
    return copy(edit = edit.copy(change = change))
}

internal fun PendingEdit.validateReply(result: Outcome) {
    val change = edit.change
    when (result) {
        is Outcome.Applied -> {
            require(result.quantity in 0..MAX_QUANTITY)
            require(result.key.printingId.isNotBlank() && result.key.language.isNotBlank())
            if (change is Change.Add) {
                require(result.quantity >= change.card.quantity && result.key.finish == change.card.finish)
            } else {
                require(result.key == original?.key && result.quantity == change.quantity)
            }
            if (result.quantity == 0) require(result.revision == null) else require(!result.revision.isNullOrBlank())
        }
        is Outcome.Conflict -> require(
            original != null && (result.current == null || result.current.key == original.key)
        )
        is Outcome.Restored -> require(
            result.source.collectionId == edit.source.collectionId && result.source != edit.source
        )
        is Outcome.Rejected -> Unit
    }
}

// Rebase a later edit only onto the exact version our request created. Manual
// additions can merge into an existing desktop position, so preserve its copies.
internal fun PendingEdit.afterReceipt(result: Outcome.Applied, confirmed: Position?): PendingEdit? {
    val later = laterQuantity ?: return null
    val total = result.quantity - edit.change.quantity + later
    val base = (confirmed ?: display()).copy(
        key = result.key,
        revision = requireNotNull(result.revision),
        quantity = result.quantity
    )
    val next = PendingEdit(
        Edit(edit.source, UUID.randomUUID(), base.changeTo(total)),
        base,
        localAddition = localAddition
    )
    return when {
        total > MAX_QUANTITY -> next.copy(outcome = Outcome.Rejected(Rejection.INVALID_EDIT), current = confirmed)
        confirmed?.revision != result.revision -> next.copy(outcome = Outcome.Conflict(confirmed), current = confirmed)
        else -> next
    }
}
