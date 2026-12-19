package io.sleeveleaf.collection

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.json.Json

private const val FORMAT: Byte = 1
private const val IV_BYTES = 12
private const val TAG_BITS = 128
private const val KEY_ALIAS = "collection-pairing-v1"

internal class CollectionPairingStore(private val path: File) {
    private val file = AtomicFile(path)

    fun read(): SavedCollectionPairing? {
        val payload = try {
            file.readFully()
        } catch (error: FileNotFoundException) {
            if (path.exists()) throw error
            return null
        }
        check(payload.size > 1 + IV_BYTES && payload[0] == FORMAT)
        val key = keyStore().getKey(KEY_ALIAS, null) as? SecretKey ?: error("Missing collection key")
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, payload, 1, IV_BYTES))
        val plain = cipher.doFinal(payload, 1 + IV_BYTES, payload.size - 1 - IV_BYTES)
        return Json.decodeFromString(plain.decodeToString(throwOnInvalidSequence = true))
    }

    fun write(pairing: SavedCollectionPairing) {
        val keystore = keyStore()
        val key = keystore.getKey(KEY_ALIAS, null) as? SecretKey ?: KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            "AndroidKeyStore"
        ).apply {
            init(
                KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build()
            )
        }.generateKey()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        check(cipher.iv.size == IV_BYTES)
        val payload = byteArrayOf(FORMAT) + cipher.iv + cipher.doFinal(Json.encodeToString(pairing).encodeToByteArray())
        val stream = file.startWrite()
        try {
            stream.write(payload)
        } catch (error: Exception) {
            file.failWrite(stream)
            throw error
        }
        file.finishWrite(stream)
        check(file.readFully().contentEquals(payload))
    }

    fun clear() {
        file.delete()
        check(!path.exists())
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
}
