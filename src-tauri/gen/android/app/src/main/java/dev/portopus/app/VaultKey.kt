package dev.portopus.app

import android.app.Activity
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The key of the vault, encrypted by one of the Android Keystore that asks for a fingerprint or a face at
 * every use. Changing the enrolled ones discards it.
 */
class VaultKey(private val activity: Activity) {
  private val saved = activity.getSharedPreferences("vault-key", Context.MODE_PRIVATE)
  private val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

  class Failure(val code: String, message: String) : Exception(message)

  fun available() =
    BiometricManager.from(activity).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS

  private fun alias(id: String) = "vault-$id"

  private fun create(id: String): SecretKey {
    val spec = KeyGenParameterSpec.Builder(alias(id), KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setKeySize(256)
      .setUserAuthenticationRequired(true)
      .setInvalidatedByBiometricEnrollment(true)
      .build()
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
      init(spec)
      generateKey()
    }
  }

  private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

  fun save(id: String, key: ByteArray, done: (Result<Unit>) -> Unit) {
    val cipher = cipher().apply { init(Cipher.ENCRYPT_MODE, create(id)) }
    confirm(cipher) { result ->
      done(result.mapCatching {
        val sealed = Base64.encodeToString(it.doFinal(key), Base64.NO_WRAP)
        val iv = Base64.encodeToString(it.iv, Base64.NO_WRAP)
        if (!saved.edit().putString(id, "$iv:$sealed").commit()) throw Failure("io", "the key was not saved")
      })
      key.fill(0)
    }
  }

  fun load(id: String, done: (Result<ByteArray>) -> Unit) {
    val gone = Failure("notFound", "there is no saved key")
    val (iv, sealed) = saved.getString(id, null)?.split(":")?.map { Base64.decode(it, Base64.NO_WRAP) } ?: throw gone
    val cipher = try {
      val key = store.getKey(alias(id), null) as? SecretKey ?: throw gone
      cipher().apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
    } catch (e: KeyPermanentlyInvalidatedException) {
      delete(id)
      throw gone
    } catch (e: UnrecoverableKeyException) {
      delete(id)
      throw gone
    }
    confirm(cipher) { result -> done(result.mapCatching { it.doFinal(sealed) }) }
  }

  fun delete(id: String) {
    saved.edit().remove(id).commit()
    if (store.containsAlias(alias(id))) store.deleteEntry(alias(id))
  }

  private fun confirm(cipher: Cipher, done: (Result<Cipher>) -> Unit) {
    val callback = object : BiometricPrompt.AuthenticationCallback() {
      override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
        val opened = result.cryptoObject?.cipher
        done(if (opened != null) Result.success(opened) else Result.failure(Failure("denied", "not confirmed")))
      }

      override fun onAuthenticationError(code: Int, message: CharSequence) {
        val left = code == BiometricPrompt.ERROR_USER_CANCELED || code == BiometricPrompt.ERROR_NEGATIVE_BUTTON || code == BiometricPrompt.ERROR_CANCELED
        done(Result.failure(Failure(if (left) "cancelled" else "denied", message.toString())))
      }
    }
    val info = BiometricPrompt.PromptInfo.Builder()
      .setTitle(activity.getString(R.string.unlock_title))
      .setNegativeButtonText(activity.getString(R.string.unlock_password))
      .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
      .build()
    BiometricPrompt(activity as FragmentActivity, ContextCompat.getMainExecutor(activity), callback)
      .authenticate(info, BiometricPrompt.CryptoObject(cipher))
  }
}
