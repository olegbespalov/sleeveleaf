package io.sleeveleaf.collection

import android.app.Application
import android.content.Context
import android.graphics.Bitmap
import android.os.Build
import android.widget.Toast
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.google.zxing.ReaderException
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.UiLocalization
import io.sleeveleaf.scanner.readPairing
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun editFailureMessage(context: Context): String =
    UiLocalization.localizedContext(context).getString(R.string.edit_failed)

internal enum class ManualSave { SAVING, FAILED, SAVED }

internal data class CollectionPairingScreen(
    val busy: Boolean = false,
    val readable: Boolean = false,
    val paired: Boolean = false,
    val notice: Int? = null
)

internal class CollectionPairingModel(app: Application, val repository: CollectionRepository) : AndroidViewModel(app) {
    constructor(app: Application) : this(app, SqliteCollectionRepository(CollectionSnapshotDatabase.forApp(app)))

    private val store = CollectionPairingStore(File(app.noBackupFilesDir, "collection-pairing"))
    val artwork = CollectionArtwork(File(app.cacheDir, "collection-previews"))
    private var downloads: Job? = null
    private val client = CollectionPairingClient()
    private var pairing: SavedCollectionPairing? = null
    private var readable = false
    private val mutable = MutableStateFlow(CollectionPairingScreen())
    val screen = mutable.asStateFlow()

    init {
        run {
            pairing = withContext(Dispatchers.IO) { store.read() }
            readable = true
            null
        }
    }

    fun notice(message: Int) {
        mutable.value = mutable.value.copy(notice = message)
    }

    fun pair(raw: String) = pair { raw }

    fun pair(bitmap: Bitmap) = pair {
        try {
            readPairing(bitmap)
        } catch (_: ReaderException) {
            throw CollectionPairingFailure(PairingProblem.INVALID_CODE)
        } finally {
            bitmap.recycle()
        }
    }

    private fun pair(decode: () -> String) {
        if (!readable) return
        run(R.string.collection_waiting_approval) {
            val previous = pairing
            val (saved, observed) = withContext(Dispatchers.IO) {
                val name = Build.MODEL.trim().ifBlank { getApplication<Application>().getString(R.string.app_name) }
                val approved = client.pair(decode(), name)
                val saved = approved.renew(previous)
                store.write(saved)
                saved to approved.grant.source
            }
            pairing = saved
            connectionNotice(saved, observed)
        }
    }

    private val manual = MutableStateFlow<Pair<UUID, ManualSave>?>(null)
    val manualSave = manual.asStateFlow()

    fun addManual(id: UUID, source: Source, card: ManualCard) {
        if (manual.value?.second == ManualSave.SAVING || manual.value == (id to ManualSave.SAVED)) return
        manual.value = id to ManualSave.SAVING
        viewModelScope.launch {
            val result = try {
                repository.enqueue(Edit(source, id, Change.Add(card)))
                ManualSave.SAVED
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                ManualSave.FAILED
            }
            manual.value = id to result
        }
    }

    fun edit(action: suspend CollectionRepository.() -> Unit) {
        viewModelScope.launch {
            try {
                repository.action()
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                val app = getApplication<Application>()
                Toast.makeText(app, editFailureMessage(app), Toast.LENGTH_LONG).show()
            }
        }
    }

    fun clearLocalCopy() {
        run(storageError = R.string.collection_data_error) {
            downloads?.cancel()
            if (!repository.clearLocalCopy()) return@run R.string.collection_copy_pending
            artwork.clear()
            R.string.collection_copy_removed
        }
    }

    fun clearArtwork() {
        downloads?.cancel()
        run(storageError = R.string.art_clear_failed) {
            artwork.clear()
            R.string.art_cleared
        }
    }

    private fun fetchArtwork(saved: SavedCollectionPairing, result: SyncResult) {
        downloads = viewModelScope.launch(Dispatchers.IO) {
            try {
                val source = repository.confirmed.first()?.source ?: return@launch
                artwork.refresh(
                    saved,
                    client.transport(saved),
                    source,
                    repository.previewIds(),
                    previewChanges = result.previewChanges,
                    zoom = result.zoom
                )
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                // Optional previews resume on the next sync, even for an unchanged snapshot.
            }
        }
    }

    suspend fun scannerSession(): ScannerSession? {
        val saved = pairing ?: return null
        val session = withContext(Dispatchers.IO) {
            client.scannerSession(saved) { discoverDesktops(getApplication()) }
        }
        // Clearing or replacing a connection while discovery runs invalidates this attempt.
        return session.takeIf { pairing === saved }
    }

    fun sync(manual: String? = null) {
        val saved = pairing ?: return
        run(R.string.collection_syncing, R.string.collection_data_error) {
            downloads?.cancel()
            val result = withContext(Dispatchers.IO) {
                client.sync(
                    saved,
                    repository,
                    manual,
                    discover = { discoverDesktops(getApplication()) },
                    verified = { peer ->
                        store.write(peer)
                        pairing = peer
                    }
                )
            }
            if (result.deferred) return@run R.string.edit_download_deferred
            fetchArtwork(pairing ?: saved, result)
            val pending = repository.pending.first()
            when {
                !result.supportsEdits && pending.any { it.outcome == null } -> R.string.edit_read_only
                pending.isNotEmpty() -> R.string.edit_remaining
                result.changed -> R.string.collection_synced
                else -> R.string.collection_unchanged
            }
        }
    }

    fun clear() {
        run {
            downloads?.cancel()
            withContext(Dispatchers.IO) { store.clear() }
            pairing = null
            readable = true
            null
        }
    }

    private fun connectionNotice(saved: SavedCollectionPairing, observed: Source): Int =
        if (observed.generation == saved.grant.source.generation) {
            R.string.collection_verified
        } else {
            R.string.collection_generation_changed
        }

    private fun run(
        waiting: Int? = null,
        storageError: Int = R.string.collection_storage_error,
        block: suspend () -> Int?
    ) {
        if (mutable.value.busy) return
        mutable.value = mutable.value.copy(busy = true, notice = waiting)
        viewModelScope.launch {
            val notice = try {
                block()
            } catch (error: CancellationException) {
                throw error
            } catch (error: CollectionPairingFailure) {
                error.problem.label()
            } catch (_: Exception) {
                storageError
            }
            mutable.value = CollectionPairingScreen(readable = readable, paired = pairing != null, notice = notice)
        }
    }
}

internal fun PairingProblem.label(): Int = when (this) {
    PairingProblem.INVALID_CODE -> R.string.collection_invalid_code
    PairingProblem.CODE_EXPIRED -> R.string.collection_code_expired
    PairingProblem.DENIED -> R.string.collection_denied
    PairingProblem.REVOKED -> R.string.collection_revoked
    PairingProblem.KEY_CHANGED -> R.string.collection_key_changed
    PairingProblem.COLLECTION_CHANGED -> R.string.collection_identity_changed
    PairingProblem.SNAPSHOT_EXPIRED -> R.string.collection_snapshot_expired
    PairingProblem.INCOMPATIBLE -> R.string.collection_incompatible
    PairingProblem.NETWORK_DENIED -> R.string.collection_network_denied
    PairingProblem.UNREACHABLE -> R.string.collection_unreachable
    PairingProblem.SECURE_CONNECTION_FAILED -> R.string.collection_secure_connection_failed
}
