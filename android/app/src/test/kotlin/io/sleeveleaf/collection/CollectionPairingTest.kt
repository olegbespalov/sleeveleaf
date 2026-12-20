package io.sleeveleaf.collection

import io.sleeveleaf.scanner.DraftLine
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.SavedDraft
import io.sleeveleaf.scanner.SetIndex
import io.sleeveleaf.scanner.receiverError
import java.io.InputStream
import java.net.InetSocketAddress
import java.net.SocketException
import java.net.URI
import java.nio.file.Path
import java.security.KeyStore
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLException
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class CollectionPairingTest {
    @get:Rule val temp = TemporaryFolder()

    private val source = Source(UUID.randomUUID(), UUID.randomUUID())
    private val endpoint = "https://192.168.1.10:8766"
    private val credential = "a".repeat(64)
    private val pin = "f".repeat(64)

    @Test fun onlyCollectionCodesForPrivateHttpsAddressesCanOpenPairing() {
        val codes = checkNotNull(javaClass.getResourceAsStream("/pairing.json")).use {
            Json.parseToJsonElement(it.readAllBytes().decodeToString()).jsonObject
        }
        assertEquals("https://192.168.1.10:43210", parseCollectionCode(codes.getValue("qr").toString()).endpoint)

        val scanner = """{"version":1,"endpoint":"$endpoint","fingerprint":"$pin","token":"$credential"}"""
        val addresses = listOf(
            "http://192.168.1.10:8766",
            "https://192.168.1.10",
            "https://192.168.1.10:8766/path",
            "https://192.168.1.10:8766?redirect=1",
            "https://192.168.1.10:8766#fragment",
            "https://192.168.1.10:8766@192.168.1.1:8766",
            "https://127.0.0.1:8766",
            "https://172.32.0.1:8766",
            "https://collection.local:8766"
        )
        for (invalid in listOf(scanner) + addresses.map { code(it) } + code(endpoint, digest = "xyz")) {
            assertFailure(PairingProblem.INVALID_CODE) { parseCollectionCode(invalid) }
        }
    }

    @Test fun scannerUsesTheSavedGrantAcrossAddressChangesAndChecksTheDraftBeforeSending() {
        val saved = saved(source, credential)
        val moved = "https://192.168.1.23:8766"
        val receiver = "https://192.168.1.23:4567"
        val session = """{"version":1,"endpoint":"$receiver","fingerprint":"$pin","token":"${"b".repeat(64)}"}"""
        val message = """{"protocol":"sleeveleaf.collection/1","body":{
            "source":${Json.encodeToString(source)},"set":"abc","session":$session}}"""
        var reply = CollectionReply(200, message)
        val client = CollectionPairingClient { peer ->
            if (peer.endpoint == endpoint) throw CollectionPairingFailure(PairingProblem.UNREACHABLE)
            assertEquals(moved, peer.endpoint)
            assertEquals(pin, peer.publicKeySha256)
            object : CollectionTransport {
                override fun request(
                    path: String,
                    credential: String?,
                    data: String?,
                    readTimeoutMillis: Int,
                    responseLimit: Int
                ): CollectionReply {
                    assertEquals("/collection/v1/scanner", path)
                    assertEquals(saved.grant.credential, credential)
                    assertEquals(null, data)
                    return reply
                }

                override fun download(
                    path: String,
                    credential: String,
                    gzip: Boolean,
                    read: (InputStream) -> ByteArray
                ): ByteArray = error("Opening the scanner must not sync the collection")
            }
        }
        fun open() = runBlocking { client.scannerSession(saved) { listOf(moved) } }
        val active = requireNotNull(open())
        assertEquals(receiver, active.session.address.toString())
        assertNotEquals(credential, active.session.token)
        val draft = SavedDraft(
            SetIndex("abc", "Sky", emptyList()),
            listOf(DraftLine("card", "en", "foil", 1)),
            pending = true,
            collectionId = source.collectionId
        )
        assertEquals(null, draft.receiverError(active))
        val other = draft.copy(index = SetIndex("xyz", "Sea", emptyList()))
        assertEquals(R.string.pair_wrong_set, other.receiverError(active))
        val unrelated = draft.copy(collectionId = UUID.randomUUID())
        assertEquals(R.string.collection_identity_changed, unrelated.receiverError(active))
        reply = CollectionReply(204, null)
        assertEquals(null, open())
        reply = CollectionReply(200, message.replace(receiver, "https://example.org:4567"))
        assertFailure(PairingProblem.INCOMPATIBLE) { open() }
        reply = CollectionReply(200, message.replace(source.collectionId.toString(), UUID.randomUUID().toString()))
        assertFailure(PairingProblem.COLLECTION_CHANGED) { open() }
        reply = CollectionReply(401, null)
        assertFailure(PairingProblem.REVOKED) { open() }
    }

    @Test fun repairingCannotTransferTheCollectionOrRebaseItsEditsAfterARestore() {
        val original = saved(source, credential)

        val differentCollection = saved(Source(UUID.randomUUID(), source.generation), "b".repeat(64))
        assertFailure(PairingProblem.COLLECTION_CHANGED) { differentCollection.renew(original) }

        val restored = saved(source.copy(generation = UUID.randomUUID()), "c".repeat(64))
        val renewed = restored.renew(original)
        assertEquals(restored.grant.credential, renewed.grant.credential)
        assertEquals(source, renewed.grant.source)
    }

    @Test fun pairingAndReconnectDistinguishExpiredCodesRevocationAndIncompatiblePeers() {
        assertFailure(PairingProblem.CODE_EXPIRED) {
            CollectionReply(401, null).decode<Paired>(PairingProblem.CODE_EXPIRED)
        }
        assertFailure(PairingProblem.REVOKED) {
            CollectionReply(401, null).decode<Source>(PairingProblem.REVOKED)
        }
        assertFailure(PairingProblem.INCOMPATIBLE) {
            CollectionReply(200, """{"protocol":"sleeveleaf.collection/2","body":{}}""")
                .decode<Source>(PairingProblem.REVOKED)
        }
    }

    @Test fun aDifferentKeyAtTheSavedAddressGetsNeitherTheCredentialNorPairRequest() {
        val trusted = createKey("trusted")
        val replacement = createKey("replacement")
        val authorization = AtomicReference<String?>()
        val requests = AtomicInteger()

        val address = serve(trusted) { _, bearer ->
            authorization.set(bearer)
            "204 No Content"
        }.use { server ->
            val client = PinnedCollectionConnection(server.endpoint, fingerprint(trusted))
            assertEquals(204, client.request("/source", credential).status)
            assertEquals("Bearer $credential", authorization.get())
            server.endpoint
        }

        serve(replacement, address.port) { _, _ ->
            requests.incrementAndGet()
            "204 No Content"
        }.use {
            val savedPeer = PinnedCollectionConnection(address, fingerprint(trusted))
            assertFailure(PairingProblem.KEY_CHANGED) { savedPeer.request("/source", credential) }
            val request = Json.encodeToString(Message(Protocol.V1, PairRequest(credential, "Sample phone")))
            assertFailure(PairingProblem.KEY_CHANGED) { savedPeer.request("/pair", data = request) }
            val change = Change.Add(ManualCard("Paper Bell", "de", Finish.FOIL, 1))
            val edit = Edit(Source(UUID.randomUUID(), UUID.randomUUID()), UUID.randomUUID(), change)
            val payload = Json.encodeToString(Message(Protocol.V1, edit))
            assertFailure(PairingProblem.KEY_CHANGED) {
                savedPeer.request("/collection/v1/edits", credential, payload)
            }
            assertEquals(0, requests.get())
        }
    }

    @Test fun theSameDesktopKeySurvivesCertificateRenewalAndRedirectsStayLocal() {
        val key = createKey("desktop")
        val savedPin = fingerprint(key)
        val before = keyStore(key).getCertificate("desktop").encoded.toList()
        keytool(key, "-selfcert", "-alias", "desktop", "-validity", "15", "-ext", "SAN=ip:127.0.0.1")
        assertNotEquals(before, keyStore(key).getCertificate("desktop").encoded.toList())

        val redirects = AtomicInteger()
        serve(key) { target, _ ->
            if (target == "/source") {
                "302 Found\r\nLocation: /elsewhere"
            } else {
                redirects.incrementAndGet()
                "204 No Content"
            }
        }.use { server ->
            val client = PinnedCollectionConnection(server.endpoint, savedPin)
            assertEquals(302, client.request("/source", credential).status)
            assertEquals(0, redirects.get())
        }
    }

    private fun saved(source: Source, token: String) =
        SavedCollectionPairing(endpoint, pin, Paired(UUID.randomUUID(), token, source))

    private fun code(address: String, digest: String = pin) =
        Json.encodeToString(Message(Protocol.V1, PairingCode(address, digest, credential)))

    private fun assertFailure(expected: PairingProblem, action: () -> Unit) =
        assertEquals(expected, assertThrows(CollectionPairingFailure::class.java, action).problem)

    private fun createKey(name: String): Path = temp.root.toPath().resolve("$name.p12").also {
        keytool(
            it, "-genkeypair", "-alias", "desktop", "-keyalg", "EC", "-dname", "CN=Sample Desktop",
            "-validity", "10", "-ext", "SAN=ip:127.0.0.1"
        )
    }

    private fun keytool(file: Path, vararg args: String) {
        val tool = Path.of(System.getProperty("java.home"), "bin", "keytool")
        val process = ProcessBuilder(
            tool.toString(),
            "-keystore",
            file.toString(),
            "-storepass",
            "testonly",
            *args
        ).redirectErrorStream(true).start()
        val report = process.inputStream.bufferedReader().use { it.readText() }
        assertEquals(report, 0, process.waitFor())
    }

    private fun keyStore(file: Path): KeyStore = KeyStore.getInstance(file.toFile(), "testonly".toCharArray())

    private fun fingerprint(file: Path) = MessageDigest.getInstance("SHA-256")
        .digest(keyStore(file).getCertificate("desktop").publicKey.encoded)
        .toHexString()

    private fun serve(key: Path, port: Int = 0, reply: (String, String?) -> String): TlsPeer {
        val keys = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
        keys.init(keyStore(key), "testonly".toCharArray())
        val tls = SSLContext.getInstance("TLS").apply { init(keys.keyManagers, null, null) }
        val server = tls.serverSocketFactory.createServerSocket() as SSLServerSocket
        server.reuseAddress = true
        server.bind(InetSocketAddress("127.0.0.1", port))
        return TlsPeer(server, reply)
    }

    private class TlsPeer(private val listener: SSLServerSocket, reply: (String, String?) -> String) : AutoCloseable {
        val endpoint = URI("https://127.0.0.1:" + listener.localPort)
        private val server = thread(isDaemon = true) {
            while (!listener.isClosed) {
                val peer = try {
                    listener.accept() as SSLSocket
                } catch (error: SocketException) {
                    if (listener.isClosed) return@thread
                    throw error
                }
                try {
                    peer.use {
                        it.soTimeout = 5000
                        try {
                            it.startHandshake()
                        } catch (_: SocketException) {
                            // A rejected pin can close the socket while JSSE is still writing the handshake.
                            return@use
                        }
                        val input = it.inputStream.bufferedReader(Charsets.US_ASCII)
                        val target = input.readLine()?.split(' ')?.get(1) ?: return@use
                        val bearer = generateSequence(input::readLine).takeWhile(String::isNotEmpty)
                            .toList()
                            .firstOrNull { header -> header.startsWith("Authorization: ", ignoreCase = true) }
                            ?.substringAfter(": ")
                        val status = reply(target, bearer)
                        val response = "HTTP/1.1 $status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        it.outputStream.write(response.encodeToByteArray())
                    }
                } catch (_: SSLException) {
                    // The client may reject this certificate before sending a request.
                }
            }
        }

        override fun close() {
            listener.close()
            server.join(6000)
        }
    }
}
