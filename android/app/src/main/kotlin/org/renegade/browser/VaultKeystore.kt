package org.renegade.browser

import android.app.Activity
import android.app.KeyguardManager
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.renegade_ffi.Keystore
import uniffi.renegade_ffi.RenegadeException

/** The keystore key that wraps the vault's secret. */
private const val ALIAS = "renegade-vault"

/** How long one unlock lets the key be used: long enough to open the vault, not to keep it. */
private const val VALID_SECONDS = 30

/** Request code of the device-credential screen before Android 11. */
const val CONFIRM_CREDENTIAL = 7

/**
 * The vault's keystore (D60) on Android: the secret that opens the vault is encrypted with an
 * AES-GCM key in the Android Keystore that works only for [VALID_SECONDS] after the user
 * unlocked with a biometric or the device's PIN, pattern or password ([authenticate]). The
 * encrypted secret lives in `dir`, app-private; the key never leaves the keystore.
 *
 * Removing the screen lock invalidates the key, and with it the vault: the file is kept, never
 * replaced, but it no longer opens.
 */
class VaultKeystore(private val dir: File) : Keystore {
    private val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    override fun read(name: String): ByteArray? {
        val file = file(name)
        if (!file.exists()) return null
        val key = store.getKey(ALIAS, null) as? SecretKey
            ?: throw RenegadeException.Keystore("the keystore has no vault key")
        val bytes = file.readBytes()
        return keystore {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, 12))
            cipher.doFinal(bytes, 12, bytes.size - 12)
        }
    }

    override fun write(name: String, secret: ByteArray) {
        val sealed = keystore {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key())
            cipher.iv + cipher.doFinal(secret)
        }
        dir.mkdirs()
        val part = File(dir, "secret.part")
        part.writeBytes(sealed)
        if (!part.renameTo(file(name))) throw RenegadeException.Keystore("could not keep the secret")
    }

    /** The secret's file: the name is the vault's, `Renegade vault <hex id>`. */
    private fun file(name: String): File {
        val hex = name.removePrefix("Renegade vault ")
        if (hex == name || !hex.all { it in '0'..'9' || it in 'a'..'f' }) {
            throw RenegadeException.Keystore("not a vault's name")
        }
        return File(dir, "$hex.key")
    }

    /** The keystore's failures as the vault's; the message names the cause, never a secret. */
    private fun <T> keystore(work: () -> T): T = try {
        work()
    } catch (e: java.security.GeneralSecurityException) {
        throw RenegadeException.Keystore(e.javaClass.simpleName)
    }

    private fun key(): SecretKey = store.getKey(ALIAS, null) as? SecretKey ?: run {
        val spec = KeyGenParameterSpec.Builder(
            ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
        if (Build.VERSION.SDK_INT >= 30) {
            spec.setUserAuthenticationParameters(
                VALID_SECONDS,
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
            )
        } else {
            @Suppress("DEPRECATION")
            spec.setUserAuthenticationValidityDurationSeconds(VALID_SECONDS)
        }
        KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec.build()) }
            .generateKey()
    }

    /**
     * Asks the user to unlock (a biometric, or the device's credential), then calls `done` with
     * whether they did. Before Android 11 the device-credential screen answers in the activity's
     * `onActivityResult` ([CONFIRM_CREDENTIAL]). Without a screen lock it fails at once.
     */
    fun authenticate(activity: Activity, done: (Boolean) -> Unit) {
        val locked = activity.getSystemService(KeyguardManager::class.java).isDeviceSecure
        if (!locked || runCatching { key() }.isFailure) return done(false)
        if (Build.VERSION.SDK_INT >= 30) {
            BiometricPrompt.Builder(activity)
                .setTitle("Unlock the vault")
                .setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL)
                .build()
                .authenticate(
                    CancellationSignal(),
                    activity.mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(r: BiometricPrompt.AuthenticationResult) =
                            done(true)

                        override fun onAuthenticationError(code: Int, message: CharSequence) =
                            done(false)
                    },
                )
        } else {
            @Suppress("DEPRECATION")
            val intent = activity.getSystemService(KeyguardManager::class.java)
                .createConfirmDeviceCredentialIntent("Unlock the vault", null)
            pending = done
            @Suppress("DEPRECATION")
            activity.startActivityForResult(intent, CONFIRM_CREDENTIAL)
        }
    }

    /** Before Android 11: who waits for the device-credential screen. */
    var pending: ((Boolean) -> Unit)? = null
}
