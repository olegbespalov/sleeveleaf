package io.sleeveleaf.collection

import android.annotation.SuppressLint
import io.sleeveleaf.scanner.Pairing
import java.io.IOException
import java.io.InputStream
import java.net.Proxy
import java.net.URI
import java.nio.charset.CharacterCodingException
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLException
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

private const val MAX_CONTROL_BYTES = 4096
private val hexToken = Regex("[0-9a-f]{64}")

internal enum class PairingProblem {
    INVALID_CODE,
    CODE_EXPIRED,
    DENIED,
    REVOKED,
    KEY_CHANGED,
    COLLECTION_CHANGED,
    SNAPSHOT_EXPIRED,
    INCOMPATIBLE,
    UNREACHABLE,
    NETWORK_DENIED,
    SECURE_CONNECTION_FAILED
}

internal class CollectionPairingFailure(val problem: PairingProblem) : Exception()

@Serializable
internal class SavedCollectionPairing(val endpoint: String, val publicKeySha256: String, val grant: Paired) {
    init {
        privateEndpoint(endpoint)
        require(hexToken.matches(publicKeySha256) && hexToken.matches(grant.credential))
    }

    fun renew(previous: SavedCollectionPairing?): SavedCollectionPairing {
        if (previous == null) return this
        grant.source.requireSameCollection(previous.grant.source)
        // A new credential does not rebase local data or pending edits after a desktop restore.
        return SavedCollectionPairing(
            endpoint,
            publicKeySha256,
            Paired(grant.deviceId, grant.credential, previous.grant.source)
        )
    }
}

internal fun Source.requireSameCollection(saved: Source) {
    if (collectionId != saved.collectionId) throw CollectionPairingFailure(PairingProblem.COLLECTION_CHANGED)
}

internal fun parseCollectionCode(raw: String): PairingCode = try {
    require(raw.length <= MAX_CONTROL_BYTES)
    Json.decodeFromString<Message<PairingCode>>(raw).body.also {
        privateEndpoint(it.endpoint)
        require(hexToken.matches(it.publicKeySha256) && hexToken.matches(it.secret))
    }
} catch (_: IllegalArgumentException) {
    throw CollectionPairingFailure(PairingProblem.INVALID_CODE)
}

internal fun privateEndpoint(value: String): URI {
    val uri = URI.create(value)
    require(
        uri.scheme == "https" && uri.port in 1..65535 && uri.rawPath.isNullOrEmpty() &&
            uri.rawAuthority == uri.host + ":" + uri.port && uri.rawQuery == null && uri.rawFragment == null
    )
    val parts = uri.host.orEmpty().split('.').map { it.toIntOrNull() ?: -1 }
    require(parts.size == 4 && parts.all { it in 0..255 } && parts.joinToString(".") == uri.host)
    require(parts[0] == 10 || (parts[0] == 172 && parts[1] in 16..31) || (parts[0] == 192 && parts[1] == 168))
    return uri
}

internal data class VerifiedSource(
    val source: Source,
    val supportsEdits: Boolean,
    val previewChanges: Boolean,
    val zoom: Boolean
)

internal data class SyncResult(
    val changed: Boolean,
    val supportsEdits: Boolean,
    val deferred: Boolean = false,
    val previewChanges: Boolean = false,
    val zoom: Boolean = false
)

@Serializable
internal class ScannerSession(val source: Source, val set: String, val session: Pairing)

internal class CollectionPairingClient(
    private val connection: (SavedCollectionPairing) -> CollectionTransport = {
        PinnedCollectionConnection(privateEndpoint(it.endpoint), it.publicKeySha256)
    }
) {
    fun transport(saved: SavedCollectionPairing) = connection(saved)

    fun pair(raw: String, deviceName: String): SavedCollectionPairing {
        val code = parseCollectionCode(raw)
        val data = Json.encodeToString(Message(Protocol.V1, PairRequest(code.secret, deviceName)))
        val connection = PinnedCollectionConnection(privateEndpoint(code.endpoint), code.publicKeySha256)
        val reply = connection.request("/collection/v1/pair", data = data, readTimeoutMillis = 125_000)
        val grant = reply.decode<Paired>(unauthorized = PairingProblem.CODE_EXPIRED)
        if (!hexToken.matches(grant.credential)) throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        return SavedCollectionPairing(code.endpoint, code.publicKeySha256, grant)
    }

    suspend fun sync(
        saved: SavedCollectionPairing,
        repository: CollectionRepository,
        manual: String? = null,
        discover: suspend () -> List<String> = { emptyList() },
        verified: (SavedCollectionPairing) -> Unit = {}
    ): SyncResult {
        val (peer, connection, observed) = reconnect(saved, manual, discover)
        if (peer.endpoint != saved.endpoint) verified(peer)
        var source = observed.source
        val credential = saved.grant.credential
        // An older desktop can serve snapshots without accepting edits. Never
        // freeze an unsent operation until this peer advertises write support.
        if (observed.supportsEdits) {
            while (true) {
                val edit = repository.nextForDelivery(source) ?: break
                val reply = connection.request(
                    "/collection/v1/edits",
                    credential,
                    Json.encodeToString(Message(Protocol.V1, edit)),
                    responseLimit = MAX_CHUNK_BYTES + MAX_CONTROL_BYTES
                ).decode<EditReply>(PairingProblem.REVOKED)
                parseSnapshot {
                    require(reply.operationId == edit.operationId)
                    repository.recordReply(source, reply)
                }
                if (reply.outcome is Outcome.Restored) {
                    source = source(connection, saved).source
                    break
                }
            }
        } else if (repository.hasUnconfirmedAddition(source)) {
            // Only a receipt can identify a merged addition. Keep the last consistent
            // snapshot and its overlay together until the desktop can replay the request.
            return SyncResult(changed = false, supportsEdits = false, deferred = true)
        }
        val raw = connection.download("/collection/v1/manifest", credential) { it.readBounded(MAX_MANIFEST_BYTES) }
        val manifest = parseSnapshot { decodeCollectionManifest(raw, source) }
        val previous = repository.confirmed.first()
        if (previous?.source == source && previous.snapshotId == manifest.snapshotId &&
            repository.markSynced(source, manifest.snapshotId)
        ) {
            return SyncResult(
                false,
                observed.supportsEdits,
                previewChanges = observed.previewChanges,
                zoom = observed.zoom
            )
        }
        parseSnapshot {
            repository.install(
                source,
                raw,
                flow {
                    for ((index, chunk) in manifest.transfers.withIndex()) {
                        val path = "/collection/v1/snapshots/${manifest.snapshotId}/$index"
                        emit(connection.download(path, credential, gzip = true, read = chunk::readGzip))
                    }
                }
            )
        }
        return SyncResult(true, observed.supportsEdits, previewChanges = observed.previewChanges, zoom = observed.zoom)
    }

    // Check discovery candidates only before delivery. A failed transfer must
    // resume through the durable queue, never by falling through to a peer.
    internal suspend fun reconnect(
        saved: SavedCollectionPairing,
        manual: String?,
        discover: suspend () -> List<String>
    ): Triple<SavedCollectionPairing, CollectionTransport, VerifiedSource> =
        findDesktop(saved, manual, discover) { peer, transport -> Triple(peer, transport, source(transport, peer)) }

    suspend fun scannerSession(saved: SavedCollectionPairing, discover: suspend () -> List<String>): ScannerSession? =
        findDesktop(saved, null, discover) { peer, transport ->
            val reply = transport.request("/collection/v1/scanner", peer.grant.credential)
            if (reply.status == 204) return@findDesktop null
            val scanner = reply.decode<ScannerSession>(PairingProblem.REVOKED)
            scanner.source.requireSameCollection(saved.grant.source)
            scanner
        }

    private suspend fun <T> findDesktop(
        saved: SavedCollectionPairing,
        manual: String?,
        discover: suspend () -> List<String>,
        check: (SavedCollectionPairing, CollectionTransport) -> T
    ): T {
        fun verify(address: String): T {
            val peer = SavedCollectionPairing(address, saved.publicKeySha256, saved.grant)
            return check(peer, connection(peer))
        }

        if (manual != null) return verify(manual)
        val originalFailure = try {
            return verify(saved.endpoint)
        } catch (failure: CollectionPairingFailure) {
            if (failure.problem !in listOf(
                    PairingProblem.UNREACHABLE,
                    PairingProblem.SECURE_CONNECTION_FAILED,
                    PairingProblem.KEY_CHANGED
                )
            ) {
                throw failure
            }
            failure
        }
        var verifiedFailure: CollectionPairingFailure? = null
        for (endpoint in discover().distinct().take(8)) {
            if (endpoint == saved.endpoint) continue
            try {
                return verify(endpoint)
            } catch (_: IllegalArgumentException) {
                continue
            } catch (failure: CollectionPairingFailure) {
                if (failure.problem == PairingProblem.REVOKED || failure.problem == PairingProblem.NETWORK_DENIED) {
                    throw failure
                }
                if (failure.problem == PairingProblem.INCOMPATIBLE ||
                    failure.problem == PairingProblem.COLLECTION_CHANGED
                ) {
                    verifiedFailure = failure
                }
            }
        }
        throw verifiedFailure ?: originalFailure
    }

    private fun source(connection: CollectionTransport, saved: SavedCollectionPairing): VerifiedSource {
        val reply = connection.request("/collection/v1/source", credential = saved.grant.credential)
        val source = reply.decode<Source>(unauthorized = PairingProblem.REVOKED)
        source.requireSameCollection(saved.grant.source)
        return VerifiedSource(source, reply.supportsEdits, reply.previewChanges, reply.zoom)
    }

    private inline fun <T> parseSnapshot(parse: () -> T): T = try {
        parse()
    } catch (_: IllegalArgumentException) {
        throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
    } catch (_: CharacterCodingException) {
        throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
    }
}

internal class CollectionReply(
    val status: Int,
    val body: String?,
    val supportsEdits: Boolean = false,
    val previewChanges: Boolean = false,
    val zoom: Boolean = false
) {
    inline fun <reified T> decode(unauthorized: PairingProblem): T {
        requireSuccess(status, unauthorized)
        return try {
            Json.decodeFromString<Message<T>>(requireNotNull(body)).body
        } catch (_: IllegalArgumentException) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        }
    }
}

internal fun requireSuccess(status: Int, unauthorized: PairingProblem) {
    if (status == 200) return
    throw CollectionPairingFailure(
        when (status) {
            401 -> unauthorized
            403 -> PairingProblem.DENIED
            410 -> PairingProblem.SNAPSHOT_EXPIRED
            in 500..599 -> PairingProblem.UNREACHABLE
            else -> PairingProblem.INCOMPATIBLE
        }
    )
}

internal fun InputStream.readBounded(limit: Int): ByteArray {
    val output = java.io.ByteArrayOutputStream()
    val buffer = ByteArray(8192)
    while (true) {
        val count = read(buffer, 0, minOf(buffer.size, limit - output.size() + 1))
        if (count < 0) return output.toByteArray()
        if (output.size() + count > limit) throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        output.write(buffer, 0, count)
    }
}

internal interface CollectionTransport {
    fun request(
        path: String,
        credential: String? = null,
        data: String? = null,
        readTimeoutMillis: Int = 12_000,
        responseLimit: Int = MAX_CONTROL_BYTES
    ): CollectionReply

    fun download(path: String, credential: String, gzip: Boolean = false, read: (InputStream) -> ByteArray): ByteArray
}

private class UnexpectedCollectionKey : CertificateException()

internal class PinnedCollectionConnection(private val endpoint: URI, keySha256: String) : CollectionTransport {
    private val pin = keySha256.hexToByteArray()

    // This private LAN service authenticates its self-signed certificate using the QR's SPKI pin.
    @SuppressLint("CustomX509TrustManager")
    private val sockets = SSLContext.getInstance("TLS").apply {
        init(
            null,
            arrayOf<X509TrustManager>(object : X509TrustManager {
                override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()

                override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?): Unit =
                    throw CertificateException("Client certificates are not accepted")

                override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                    val leaf = chain?.firstOrNull() ?: throw CertificateException("Missing certificate")
                    val observed = MessageDigest.getInstance("SHA-256").digest(leaf.publicKey.encoded)
                    if (!MessageDigest.isEqual(pin, observed)) {
                        throw UnexpectedCollectionKey()
                    }
                    leaf.checkValidity()
                }
            }),
            null
        )
    }.socketFactory

    override fun request(
        path: String,
        credential: String?,
        data: String?,
        readTimeoutMillis: Int,
        responseLimit: Int
    ): CollectionReply = exchange(path, credential, data, readTimeoutMillis, gzip = false) { connection ->
        val status = connection.responseCode
        val body = if (status == 200) {
            connection.inputStream.use {
                it.readBounded(responseLimit).decodeToString(throwOnInvalidSequence = true)
            }
        } else {
            null
        }
        CollectionReply(
            status,
            body,
            supportsEdits = connection.getHeaderField("Sleeveleaf-Edits") == "1",
            previewChanges = connection.getHeaderField("Sleeveleaf-Preview-Changes") == "1",
            zoom = connection.getHeaderField("Sleeveleaf-Zoom") == "1"
        )
    }

    override fun download(
        path: String,
        credential: String,
        gzip: Boolean,
        read: (InputStream) -> ByteArray
    ): ByteArray = exchange(path, credential, data = null, readTimeoutMillis = 30_000, gzip) { connection ->
        requireSuccess(connection.responseCode, PairingProblem.REVOKED)
        if (gzip && !connection.contentEncoding.equals("gzip", ignoreCase = true)) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        }
        val bytes = connection.inputStream.use(read)
        if (path.startsWith("/collection/v1/zoom/") &&
            connection.getHeaderField("Sleeveleaf-Zoom-SHA256") != bytes.sha256()
        ) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        }
        bytes
    }

    private fun <T> exchange(
        path: String,
        credential: String?,
        data: String?,
        readTimeoutMillis: Int,
        gzip: Boolean,
        receive: (HttpsURLConnection) -> T
    ): T {
        val url = URI(endpoint.scheme, null, endpoint.host, endpoint.port, path, null, null).toURL()
        val connection = url.openConnection(Proxy.NO_PROXY) as HttpsURLConnection
        try {
            connection.sslSocketFactory = sockets
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 7000
            connection.readTimeout = readTimeoutMillis
            connection.setRequestProperty("Accept", "application/json")
            if (path == "/collection/v1/manifest") {
                connection.setRequestProperty("Sleeveleaf-Gallery", "1")
                connection.setRequestProperty("Sleeveleaf-Library", "1")
            }
            // Explicit negotiation keeps Android from transparently decoding a chunk.
            connection.setRequestProperty("Accept-Encoding", if (gzip) "gzip" else "identity")
            if (credential != null) connection.setRequestProperty("Authorization", "Bearer $credential")
            if (data != null) {
                val bytes = data.encodeToByteArray()
                connection.requestMethod = "POST"
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.setFixedLengthStreamingMode(bytes.size)
                connection.outputStream.use { it.write(bytes) }
            }
            return receive(connection)
        } catch (error: SSLException) {
            val keyChanged = generateSequence<Throwable>(error) { it.cause }.any { it is UnexpectedCollectionKey }
            throw CollectionPairingFailure(
                if (keyChanged) PairingProblem.KEY_CHANGED else PairingProblem.SECURE_CONNECTION_FAILED
            )
        } catch (_: CharacterCodingException) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        } catch (_: SecurityException) {
            throw CollectionPairingFailure(PairingProblem.NETWORK_DENIED)
        } catch (error: IOException) {
            val denied = generateSequence<Throwable>(error) { it.cause }.any {
                it is android.system.ErrnoException &&
                    (it.errno == android.system.OsConstants.EACCES || it.errno == android.system.OsConstants.EPERM)
            }
            throw CollectionPairingFailure(if (denied) PairingProblem.NETWORK_DENIED else PairingProblem.UNREACHABLE)
        } finally {
            connection.disconnect()
        }
    }
}
