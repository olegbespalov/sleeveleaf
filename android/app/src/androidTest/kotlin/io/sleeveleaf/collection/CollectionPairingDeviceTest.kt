package io.sleeveleaf.collection

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionPairingDeviceTest {
    @Test fun encryptedPairingSurvivesReopeningAndClearsIndependently() {
        val root = InstrumentationRegistry.getInstrumentation().targetContext.noBackupFilesDir
        val directory = File(root, "pairing-test-" + UUID.randomUUID())
        check(directory.mkdir())
        try {
            val file = File(directory, "collection-pairing")
            val scanner = File(directory, "scanner-draft.json").apply { writeText("test draft") }
            val source = Source(UUID.randomUUID(), UUID.randomUUID())
            val credential = "0123456789abcdef".repeat(4)
            val device = UUID.randomUUID()
            val pairing = SavedCollectionPairing(
                "https://192.168.1.10:8766",
                "a".repeat(64),
                Paired(device, credential, source)
            )
            CollectionPairingStore(file).write(pairing)

            val bytes = file.readBytes()
            assertFalse(bytes.decodeToString().contains(credential))
            assertFalse(bytes.decodeToString().contains(source.collectionId.toString()))
            val saved = checkNotNull(CollectionPairingStore(file).read())
            assertEquals(source, saved.grant.source)
            assertEquals(device, saved.grant.deviceId)
            assertEquals(credential, saved.grant.credential)
            assertEquals(pairing.publicKeySha256, saved.publicKeySha256)
            assertEquals(pairing.endpoint, saved.endpoint)

            bytes[bytes.lastIndex] = (bytes.last().toInt() xor 1).toByte()
            file.writeBytes(bytes)
            assertThrows(Exception::class.java) { CollectionPairingStore(file).read() }
            CollectionPairingStore(file).clear()
            assertNull(CollectionPairingStore(file).read())
            assertEquals("test draft", scanner.readText())
        } finally {
            directory.deleteRecursively()
        }
    }
}
