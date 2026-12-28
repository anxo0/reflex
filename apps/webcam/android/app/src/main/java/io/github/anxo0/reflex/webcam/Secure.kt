package io.github.anxo0.reflex.webcam

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.DataInputStream
import java.io.IOException
import java.math.BigInteger
import java.net.Socket
import java.nio.ByteBuffer
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

// La conexión cifrada con el PC. Es la otra mitad de apps/webcam/wifi.rs y el detalle está en
// docs/reflex-cam/protocolo-wifi.md: si se toca aquí, hay que tocarlo allí.

fun ByteArray.hex() = joinToString("") { "%02x".format(it) }

private fun sha(vararg parts: ByteArray): ByteArray =
    MessageDigest.getInstance("SHA-256").apply { parts.forEach(::update) }.digest()

/** Con qué nombre corto se anuncia una clave. Solo sirve para encontrarse: lo que vale es la clave. */
fun idOf(key: ByteArray) = sha(key).copyOf(8).hex()

private fun fixed(n: BigInteger): ByteArray {
    val b = n.toByteArray()
    return if (b.size >= 32) b.copyOfRange(b.size - 32, b.size) else ByteArray(32 - b.size) + b
}

private fun PublicKey.point(): ByteArray = (this as ECPublicKey).w.let { byteArrayOf(4) + fixed(it.affineX) + fixed(it.affineY) }

private fun publicKey(point: ByteArray, params: ECParameterSpec): PublicKey {
    if (point.size != 65 || point[0].toInt() != 4) throw IOException("clave no válida")
    val at = ECPoint(BigInteger(1, point.copyOfRange(1, 33)), BigInteger(1, point.copyOfRange(33, 65)))
    return KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(at, params))
}

/** La clave propia de este móvil. Vive en el almacén de Android y no se puede sacar de él. */
class Identity private constructor(private val private: PrivateKey, val key: ByteArray) {
    val id = idOf(key)

    fun sign(what: ByteArray): ByteArray = Signature.getInstance("SHA256withECDSA").run {
        initSign(private)
        update(what)
        sign()
    }

    companion object {
        private const val ALIAS = "reflex-webcam"

        fun load(): Identity {
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (!store.containsAlias(ALIAS)) {
                KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").run {
                    initialize(
                        KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                            .setDigests(KeyProperties.DIGEST_SHA256)
                            .build(),
                    )
                    generateKeyPair()
                }
            }
            return Identity(store.getKey(ALIAS, null) as PrivateKey, store.getCertificate(ALIAS).publicKey.point())
        }
    }
}

/** Un sentido de la conexión: su clave y cuántos mensajes lleva. */
private class Seal(key: ByteArray, private val mode: Int) {
    private val key = SecretKeySpec(key, "AES")
    private val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    private var count = 0L

    fun next(): Cipher {
        cipher.init(mode, key, GCMParameterSpec(128, ByteBuffer.allocate(12).putLong(4, count++).array()))
        return cipher
    }
}

/** Una conexión abierta y comprobada. `key` es la clave del PC y `number`, el que deben enseñar los dos. */
class Channel private constructor(
    private val socket: Socket,
    private val input: DataInputStream,
    private val out: Seal,
    private val into: Seal,
    val number: Int,
) {
    lateinit var key: ByteArray
        private set

    @Synchronized
    fun send(kind: Int, vararg parts: ByteArray) {
        val c = out.next()
        val size = 1 + parts.sumOf { it.size } + 16
        val all = ByteArray(4 + size)
        ByteBuffer.wrap(all).putInt(size)
        var at = 4 + c.update(byteArrayOf(kind.toByte()), 0, 1, all, 4)
        for (p in parts) at += c.update(p, 0, p.size, all, at)
        c.doFinal(all, at)
        socket.getOutputStream().write(all)
    }

    /** El tipo del mensaje y lo que trae. */
    fun read(): Pair<Int, ByteArray> {
        val size = input.readInt()
        if (size !in 17..(1 shl 20)) throw IOException("mensaje de tamaño imposible")
        val body = ByteArray(size).also(input::readFully)
        val plain = into.next().doFinal(body)
        return plain[0].toInt() to plain.copyOfRange(1, plain.size)
    }

    fun expect(kind: Int): ByteArray {
        val (got, body) = read()
        if (got != kind) throw IOException("se esperaba el mensaje $kind y llegó el $got")
        return body
    }

    companion object {
        private val MAGIC = "RWC1".toByteArray()

        fun greet(socket: Socket, me: Identity): Channel {
            val input = DataInputStream(socket.getInputStream())
            val promise = ByteArray(36).also(input::readFully)
            if (!promise.copyOf(4).contentEquals(MAGIC)) throw IOException("no es Reflex Webcam")
            val pair = KeyPairGenerator.getInstance("EC").run {
                initialize(ECGenParameterSpec("secp256r1"))
                generateKeyPair()
            }
            val mine = pair.public.point() + ByteArray(32).also(SecureRandom()::nextBytes)
            socket.getOutputStream().write(mine)
            val theirs = ByteArray(97).also(input::readFully)
            // El PC se comprometió con su parte antes de ver la nuestra: no puede haberla elegido después.
            if (!sha(theirs).contentEquals(promise.copyOfRange(4, 36))) throw IOException("el PC ha cambiado su parte")
            val all = sha("reflex-webcam-1".toByteArray(), promise, mine, theirs)
            val secret = KeyAgreement.getInstance("ECDH").run {
                init(pair.private)
                doPhase(publicKey(theirs.copyOf(65), (pair.public as ECPublicKey).params), true)
                generateSecret()
            }
            val root = mac(all, secret)
            val number = java.lang.Long.remainderUnsigned(ByteBuffer.wrap(mac(root, "number\u0001".toByteArray())).long, 1_000_000).toInt()
            val c = Channel(
                socket,
                input,
                Seal(mac(root, "phone\u0001".toByteArray()), Cipher.ENCRYPT_MODE),
                Seal(mac(root, "pc\u0001".toByteArray()), Cipher.DECRYPT_MODE),
                number,
            )
            c.send(0, me.key, me.sign("phone".toByteArray() + all))
            val card = c.expect(0)
            if (card.size <= 65) throw IOException("presentación incompleta")
            c.key = card.copyOf(65)
            val good = Signature.getInstance("SHA256withECDSA").run {
                initVerify(publicKey(c.key, (pair.public as ECPublicKey).params))
                update("pc".toByteArray() + all)
                verify(card, 65, card.size - 65)
            }
            if (!good) throw IOException("la firma no es suya")
            return c
        }

        private fun mac(key: ByteArray, what: ByteArray) = Mac.getInstance("HmacSHA256").run {
            init(SecretKeySpec(key, "HmacSHA256"))
            doFinal(what)
        }
    }
}
