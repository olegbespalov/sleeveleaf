package io.sleeveleaf.scanner

import android.app.Application
import android.graphics.Bitmap
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.sleeveleaf.collection.CollectionPairingFailure
import io.sleeveleaf.collection.PairingProblem
import io.sleeveleaf.collection.ScannerSession
import io.sleeveleaf.collection.label
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal data class ScannerScreen(
    val draft: SavedDraft = SavedDraft(),
    val busy: Boolean = true,
    val operational: Boolean = false,
    val notice: Int? = null,
    val review: Review? = null
)

internal data class Review(val candidates: List<Card>, val photo: Bitmap? = null, val edited: Int? = null)

internal class ScannerModel(app: Application) : AndroidViewModel(app) {
    private val file = DraftFile(File(app.noBackupFilesDir, "scanner-draft.json"))
    private var ocr: Ocr? = null
    private var scanJob: Job? = null

    // ScannerScreen.busy serializes reads. Never recycle native state under a running scan.
    fun endSession() {
        val previous = ocr ?: return
        ocr = null
        val job = scanJob
        scanJob = null
        if (job == null) previous.close() else job.invokeOnCompletion { previous.close() }
    }

    override fun onCleared() = endSession()

    private val mutable = MutableStateFlow(ScannerScreen())
    val screen = mutable.asStateFlow()

    init {
        viewModelScope.launch {
            val value = withContext(Dispatchers.IO) { runCatching { file.read() } }
            mutable.value = value.fold(
                { ScannerScreen(draft = it, busy = false, operational = true) },
                { ScannerScreen(busy = false, notice = R.string.local_error) }
            )
        }
    }

    private fun save(data: SavedDraft, notice: Int? = null) {
        val current = data.copy(retired = data.retired.filterKeys { id -> data.lines.any { it.printing == id } })
        mutable.value = mutable.value.copy(busy = true)
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) { runCatching { file.write(current) } }
            mutable.value =
                if (result.isSuccess) {
                    mutable.value.copy(draft = current, busy = false, notice = notice, review = null)
                } else {
                    mutable.value.copy(busy = false, notice = R.string.local_error)
                }
        }
    }

    fun notice(message: Int) {
        mutable.value = mutable.value.copy(notice = message)
    }

    fun loadSet(open: suspend () -> ScannerSession?) = withReceiver(open) { draft, session ->
        val index = withContext(Dispatchers.IO) { PairClient(session.session).index() }
        require(index.code == session.set)
        save(draft.refreshed(index).copy(collectionId = session.source.collectionId), R.string.scan_loaded)
    }

    // Resolve the current receiver before freezing a delivery. A stopped receiver
    // or a different album must leave even a previously unconfirmed batch intact.
    private fun withReceiver(
        open: suspend () -> ScannerSession?,
        action: suspend (SavedDraft, ScannerSession) -> Unit
    ) {
        val s = mutable.value
        if (s.busy || !s.operational || s.review != null) return
        mutable.value = s.copy(busy = true, notice = null)
        viewModelScope.launch {
            val message = try {
                val session = open()
                val draft = s.draft
                val error = when {
                    session == null -> R.string.scan_start_receiver
                    draft.lines.isEmpty() -> null
                    else -> draft.receiverError(session)
                }
                if (error == null && session != null) {
                    action(draft, session)
                    return@launch
                }
                error
            } catch (error: CancellationException) {
                throw error
            } catch (error: CollectionPairingFailure) {
                when (error.problem) {
                    PairingProblem.UNREACHABLE -> R.string.scan_start_receiver
                    else -> error.problem.label()
                }
            } catch (_: Exception) {
                R.string.scan_load_error
            }
            mutable.value = mutable.value.copy(busy = false, notice = message)
        }
    }

    fun manual() {
        val s = mutable.value
        if (!s.busy && !s.draft.pending && s.draft.index != null) {
            mutable.value = s.copy(review = Review(emptyList()), notice = null)
        }
    }

    fun scan(photo: Bitmap) {
        val s = mutable.value
        val index = s.draft.index
        if (s.busy || s.draft.pending || index == null) {
            photo.recycle()
            return
        }
        mutable.value = s.copy(busy = true, notice = null)
        val reader = ocr ?: Ocr(getApplication()).also { ocr = it }
        scanJob = viewModelScope.launch {
            val hits = withContext(Dispatchers.Default) {
                runCatching { reader.read(photo, index, s.draft.preferredLanguage) }
            }
                .getOrDefault(emptyList())
            mutable.value = mutable.value.copy(
                busy = false,
                review = Review(hits, photo),
                notice = if (hits.isEmpty()) R.string.no_match else null
            )
        }
    }

    fun edit(row: Int) {
        val s = mutable.value
        if (s.busy || s.draft.pending) return
        val line = s.draft.lines.getOrNull(row) ?: return
        val card = s.draft.index?.byId?.get(line.printing)
        mutable.value = s.copy(review = Review(listOfNotNull(card), edited = row), notice = null)
    }

    fun dismissReview() {
        mutable.value = mutable.value.copy(review = null, notice = null)
    }

    fun confirm(card: Card, language: String, finish: String) {
        val s = mutable.value
        if (s.busy || s.draft.pending) return
        val index = s.draft.index ?: return
        val correctLanguage = Matcher.language(language) ?: run {
            notice(R.string.unknown_language)
            return
        }
        val exact = Matcher.localized(index, card, correctLanguage, finish)
        if (finish !in exact.finishes) {
            notice(R.string.confirmation_copy)
            return
        }
        val lines = s.draft.lines.toMutableList()
        val quantity = s.review?.edited?.let { lines.removeAt(it).quantity } ?: 1
        val match = lines.indexOfFirst {
            it.printing == exact.id && it.language == correctLanguage &&
                it.finish == finish
        }
        if (match >=
            0
        ) {
            val total = lines[match].quantity + quantity
            if (total > 1_000_000) {
                notice(R.string.batch_quantity_limit)
                return
            }
            lines[match] = lines[match].copy(quantity = total)
        } else if (lines.size < 1000) {
            lines.add(DraftLine(exact.id, correctLanguage, finish, quantity))
        } else {
            notice(R.string.batch_limit)
            return
        }
        save(s.draft.copy(lines = lines, preferredLanguage = correctLanguage, id = UUID.randomUUID().toString()))
    }

    fun quantity(index: Int, change: Int?) {
        val s = mutable.value
        if (s.busy || s.draft.pending) return
        val lines = s.draft.lines.toMutableList()
        val line = lines.getOrNull(index) ?: return
        val n = change?.let { (line.quantity + it).coerceAtMost(1_000_000) } ?: 0
        if (n <= 0) lines.removeAt(index) else lines[index] = line.copy(quantity = n)
        save(s.draft.copy(lines = lines, id = UUID.randomUUID().toString()))
    }

    fun send(open: suspend () -> ScannerSession?) {
        if (!mutable.value.draft.canSend) return
        withReceiver(open) { draft, session ->
            suspend fun persist(draft: SavedDraft) = withContext(Dispatchers.IO) { file.write(draft) }
            val bound = draft.copy(collectionId = session.source.collectionId)
            val delivery = deliverDraft(bound, ::persist) { pending ->
                mutable.value = mutable.value.copy(draft = pending, review = null)
                withContext(Dispatchers.IO) { PairClient(session.session).send(pending) }
            }
            val notice = when (delivery.status) {
                DeliveryStatus.ACKNOWLEDGED -> R.string.sent
                DeliveryStatus.TOO_LARGE -> R.string.batch_too_large
                DeliveryStatus.REJECTED -> R.string.send_rejected
                DeliveryStatus.UNCONFIRMED -> R.string.send_error
                DeliveryStatus.STORAGE_ERROR -> R.string.local_error
            }
            mutable.value = mutable.value.copy(
                draft = delivery.draft,
                busy = false,
                notice = notice
            )
        }
    }
}

internal fun SavedDraft.receiverError(session: ScannerSession): Int? = when {
    collectionId != null && collectionId != session.source.collectionId -> R.string.collection_identity_changed
    index?.code != session.set -> R.string.pair_wrong_set
    else -> null
}
