package io.sleeveleaf.collection

import android.annotation.SuppressLint
import java.io.IOException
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
    INCOMPATIBLE,
    UNREACHABLE,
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

private fun privateEndpoint(value: String): URI {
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

internal class CollectionPairingClient {
    fun pair(raw: String, deviceName: String): SavedCollectionPairing {
        val code = parseCollectionCode(raw)
        val data = Json.encodeToString(Message(Protocol.V1, PairRequest(code.secret, deviceName)))
        val connection = PinnedCollectionConnection(privateEndpoint(code.endpoint), code.publicKeySha256)
        val reply = connection.request("/collection/v1/pair", data = data, readTimeoutMillis = 125_000)
        val grant = reply.decode<Paired>(unauthorized = PairingProblem.CODE_EXPIRED)
        if (!hexToken.matches(grant.credential)) throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        return SavedCollectionPairing(code.endpoint, code.publicKeySha256, grant)
    }

    fun source(saved: SavedCollectionPairing): Source =
        PinnedCollectionConnection(privateEndpoint(saved.endpoint), saved.publicKeySha256)
            .request("/collection/v1/source", credential = saved.grant.credential)
            .decode<Source>(unauthorized = PairingProblem.REVOKED)
            .also { it.requireSameCollection(saved.grant.source) }
}

internal class CollectionReply(val status: Int, val body: String?) {
    inline fun <reified T> decode(unauthorized: PairingProblem): T {
        if (status != 200) {
            throw CollectionPairingFailure(
                when (status) {
                    401 -> unauthorized
                    403 -> PairingProblem.DENIED
                    in 500..599 -> PairingProblem.UNREACHABLE
                    else -> PairingProblem.INCOMPATIBLE
                }
            )
        }
        return try {
            Json.decodeFromString<Message<T>>(requireNotNull(body)).body
        } catch (_: IllegalArgumentException) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        }
    }
}

private class UnexpectedCollectionKey : CertificateException()

internal class PinnedCollectionConnection(private val endpoint: URI, keySha256: String) {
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
                    if (!MessageDigest.isEqual(pin, observed)) throw UnexpectedCollectionKey()
                    leaf.checkValidity()
                }
            }),
            null
        )
    }.socketFactory

    fun request(
        path: String,
        credential: String? = null,
        data: String? = null,
        readTimeoutMillis: Int = 12_000
    ): CollectionReply {
        val url = URI(endpoint.scheme, null, endpoint.host, endpoint.port, path, null, null).toURL()
        val connection = url.openConnection(Proxy.NO_PROXY) as HttpsURLConnection
        try {
            connection.sslSocketFactory = sockets
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 7000
            connection.readTimeout = readTimeoutMillis
            connection.setRequestProperty("Accept", "application/json")
            if (credential != null) connection.setRequestProperty("Authorization", "Bearer $credential")
            if (data != null) {
                val bytes = data.encodeToByteArray()
                connection.requestMethod = "POST"
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.setFixedLengthStreamingMode(bytes.size)
                connection.outputStream.use { it.write(bytes) }
            }
            val status = connection.responseCode
            if (status != 200) return CollectionReply(status, null)
            val bytes = ByteArray(MAX_CONTROL_BYTES + 1)
            var size = 0
            connection.inputStream.use { input ->
                while (size < bytes.size) {
                    val count = input.read(bytes, size, bytes.size - size)
                    if (count < 0) break
                    size += count
                }
            }
            if (size > MAX_CONTROL_BYTES) throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
            return CollectionReply(status, bytes.decodeToString(endIndex = size, throwOnInvalidSequence = true))
        } catch (error: SSLException) {
            val keyChanged = generateSequence<Throwable>(error) { it.cause }.any { it is UnexpectedCollectionKey }
            throw CollectionPairingFailure(
                if (keyChanged) PairingProblem.KEY_CHANGED else PairingProblem.SECURE_CONNECTION_FAILED
            )
        } catch (_: CharacterCodingException) {
            throw CollectionPairingFailure(PairingProblem.INCOMPATIBLE)
        } catch (_: IOException) {
            throw CollectionPairingFailure(PairingProblem.UNREACHABLE)
        } finally {
            connection.disconnect()
        }
    }
}
