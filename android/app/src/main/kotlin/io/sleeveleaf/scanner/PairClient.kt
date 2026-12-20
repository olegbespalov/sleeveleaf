package io.sleeveleaf.scanner

import android.annotation.SuppressLint
import io.sleeveleaf.collection.privateEndpoint
import java.io.ByteArrayOutputStream
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.json.JSONObject

// A short-lived receiver is authorized by the pinned desktop, never saved on the phone.
@Serializable
internal class Pairing(
    private val version: Int,
    private val endpoint: String,
    private val fingerprint: String,
    val token: String
) {
    init {
        require(version == 1)
        require(fingerprint.matches(Regex("[0-9a-f]{64}")))
        require(token.matches(Regex("[0-9a-f]{64}")))
        privateEndpoint(endpoint)
    }

    val address get() = privateEndpoint(endpoint)
    val pin get() = fingerprint.hexToByteArray()

    companion object {
        fun parse(text: String): Pairing = Json.decodeFromString(text)
    }
}

internal class BadBatch : Exception()
internal class BatchTooLarge : Exception()

// Match the receiver's byte limit, including JSON escaping and multibyte labels.
internal fun SavedDraft.requestBytes(): ByteArray {
    val bytes = payload().toString().encodeToByteArray()
    if (bytes.size > 256 * 1024) throw BatchTooLarge()
    return bytes
}

internal fun checkBatchStatus(status: Int) {
    when (status) {
        413 -> throw BatchTooLarge()
        422 -> throw BadBatch()
        else -> require(status == 200)
    }
}

internal class PairClient(private val info: Pairing) {
    // The ephemeral LAN certificate is authenticated against the fingerprint from the paired desktop.
    @SuppressLint("CustomX509TrustManager")
    private val sockets = SSLContext.getInstance("TLS").apply {
        init(
            null,
            arrayOf<X509TrustManager>(object : X509TrustManager {
                override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()

                override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?): Unit =
                    throw CertificateException("Client certificates are not accepted")

                override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                    val certificate = chain?.firstOrNull() ?: throw CertificateException("Missing certificate")
                    certificate.checkValidity()
                    val observed = MessageDigest.getInstance("SHA-256").digest(certificate.encoded)
                    if (!MessageDigest.isEqual(observed, info.pin)) {
                        throw CertificateException("Certificate pin changed")
                    }
                }
            }),
            null
        )
    }.socketFactory

    fun index(): SetIndex = SetIndex.read(request("/v1/catalog", null))

    fun send(batch: SavedDraft): Boolean {
        val ack = request("/v1/batches", batch.requestBytes())
        require(ack.getString("batch_id") == batch.id)
        return ack.getBoolean("duplicate")
    }

    private fun request(path: String, data: ByteArray?): JSONObject {
        val connection = info.address.resolve(
            path
        ).toURL().openConnection(java.net.Proxy.NO_PROXY) as HttpsURLConnection
        try {
            connection.sslSocketFactory = sockets
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 7000
            connection.readTimeout = 12000
            connection.setRequestProperty("Accept", "application/json")
            connection.setRequestProperty("Authorization", "Bearer " + info.token)
            if (data != null) {
                connection.requestMethod = "POST"
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.setFixedLengthStreamingMode(data.size)
                connection.outputStream.use { it.write(data) }
            }
            if (data != null) checkBatchStatus(connection.responseCode) else require(connection.responseCode == 200)
            val bytes = ByteArrayOutputStream()
            connection.inputStream.use { input ->
                val buffer = ByteArray(16384)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    require(bytes.size() + n <= 6 * 1024 * 1024)
                    bytes.write(buffer, 0, n)
                }
            }
            return JSONObject(bytes.toString("UTF-8"))
        } finally {
            connection.disconnect()
        }
    }
}
