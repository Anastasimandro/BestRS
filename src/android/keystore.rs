//! Task 23b: on Android the vault's files are wrapped with a key the Android Keystore
//! generates and never exports. The app sandbox, `0600` and `noBackupFilesDir` still
//! apply; this is the layer that survives a copy of the file (root, an image, a backup
//! the system made despite `allowBackup="false"`): without the Keystore key the bytes
//! are ciphertext.
//!
//! Only framework classes are called over JNI — `java.security.KeyStore`,
//! `javax.crypto.KeyGenerator`, `javax.crypto.Cipher` and the platform's
//! `KeyGenParameterSpec` — never an app class. The vault is read while the backend loads
//! the saved session, on a worker thread, where `FindClass` cannot see the app's own
//! classes (02 §13); framework classes resolve from every thread.
//!
//! AES-256-GCM, a fresh random IV per write, the IV prefixed to the ciphertext. The key
//! alias belongs to this app and dies with its data. A key that stops matching (a
//! restore, a cleared Keystore) leaves the old ciphertext unreadable: the app treats it
//! as signed out and asks the user to sign in again rather than guessing. Called when a
//! secret is saved or loaded, never per frame (02 §4).

use std::sync::Mutex;

use jni::JValue;
use jni::objects::{JByteArray, JObject, JObjectArray, JString};

/// The Keystore entry. One key wraps every secret in the vault: rotating it would only
/// make the old files unreadable, and there is nothing per-secret to separate.
const ALIAS: &str = "bestrs.session";
const TRANSFORMATION: &str = "AES/GCM/NoPadding";
/// GCM's standard IV size; the ciphertext, including the tag, follows it.
const IV_BYTES: usize = 12;
const TAG_BITS: i32 = 128;
/// `KeyProperties.PURPOSE_ENCRYPT | PURPOSE_DECRYPT`.
const PURPOSE_ENCRYPT: i32 = 1;
const PURPOSE_DECRYPT: i32 = 2;
/// `Cipher.ENCRYPT_MODE` / `Cipher.DECRYPT_MODE`.
const ENCRYPT_MODE: i32 = 1;
const DECRYPT_MODE: i32 = 2;

/// One Keystore operation at a time: two first saves racing would both see no key and
/// both try to create the same alias. The vault is written a handful of times per
/// session, so a plain mutex costs nothing.
static LOCK: Mutex<()> = Mutex::new(());

/// Wraps `plain` with the Keystore key, returning `IV || ciphertext`.
pub fn seal(plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (iv, ciphertext) = with_env(|env| -> jni::errors::Result<(Vec<u8>, Vec<u8>)> {
        let key = key(env)?;
        let cipher = cipher(env)?;
        env.call_method(
            &cipher,
            jni::jni_str!("init"),
            jni::jni_sig!("(ILjava/security/Key;)V"),
            &[JValue::Int(ENCRYPT_MODE), JValue::from(&key)],
        )?;
        let iv = env
            .call_method(&cipher, jni::jni_str!("getIV"), jni::jni_sig!("()[B"), &[])?
            .l()?;
        let iv = env.as_cast::<JByteArray>(&iv)?;
        let iv = env.convert_byte_array(&iv)?;
        let input = env.byte_array_from_slice(plain)?;
        let out = env
            .call_method(&cipher, jni::jni_str!("doFinal"), jni::jni_sig!("([B)[B"), &[JValue::from(&input)])?
            .l()?;
        let out = env.as_cast::<JByteArray>(&out)?;
        Ok((iv, env.convert_byte_array(&out)?))
    })?;
    anyhow::ensure!(iv.len() == IV_BYTES, "the Keystore returned a {}-byte IV", iv.len());
    let mut sealed = iv;
    sealed.extend_from_slice(&ciphertext);
    Ok(sealed)
}

/// Unwraps `IV || ciphertext` with the Keystore key.
pub fn open(sealed: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(sealed.len() > IV_BYTES, "the sealed secret is truncated");
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (iv, ciphertext) = sealed.split_at(IV_BYTES);
    with_env(|env| -> jni::errors::Result<Vec<u8>> {
        let key = key(env)?;
        let cipher = cipher(env)?;
        let iv = env.byte_array_from_slice(iv)?;
        let spec = env.new_object(
            jni::jni_str!("javax/crypto/spec/GCMParameterSpec"),
            jni::jni_sig!("(I[B)V"),
            &[JValue::Int(TAG_BITS), JValue::from(&iv)],
        )?;
        env.call_method(
            &cipher,
            jni::jni_str!("init"),
            jni::jni_sig!("(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V"),
            &[JValue::Int(DECRYPT_MODE), JValue::from(&key), JValue::from(&spec)],
        )?;
        let input = env.byte_array_from_slice(ciphertext)?;
        let out = env
            .call_method(&cipher, jni::jni_str!("doFinal"), jni::jni_sig!("([B)[B"), &[JValue::from(&input)])?
            .l()?;
        let out = env.as_cast::<JByteArray>(&out)?;
        env.convert_byte_array(&out)
    })
}

/// Runs `f` attached to the JVM. The Application object is not used: every class below
/// is on the framework's class path, reachable from the backend thread too.
fn with_env<R>(f: impl FnOnce(&mut jni::Env<'_>) -> jni::errors::Result<R>) -> anyhow::Result<R> {
    crate::android::platform::with_app(|env, _app| f(env))
        .map_err(|e| anyhow::anyhow!("Android Keystore call failed: {e}"))
}

/// The AES key, made on first use: `AndroidKeyStore` holds it outside the app's memory
/// and refuses to export it, so `seal`/`open` only ever name the alias.
fn key<'local>(env: &mut jni::Env<'local>) -> jni::errors::Result<JObject<'local>> {
    let alias = env.new_string(ALIAS)?;
    let provider = env.new_string("AndroidKeyStore")?;
    let null = JObject::null();
    let store = env
        .call_static_method(
            jni::jni_str!("java/security/KeyStore"),
            jni::jni_str!("getInstance"),
            jni::jni_sig!("(Ljava/lang/String;)Ljava/security/KeyStore;"),
            &[JValue::from(&provider)],
        )?
        .l()?;
    env.call_method(
        &store,
        jni::jni_str!("load"),
        jni::jni_sig!("(Ljava/security/KeyStore$LoadStoreParameter;)V"),
        &[JValue::from(&null)],
    )?;

    let existing = env
        .call_method(
            &store,
            jni::jni_str!("getEntry"),
            jni::jni_sig!("(Ljava/lang/String;Ljava/security/KeyStore$ProtectionParameter;)Ljava/security/KeyStore$Entry;"),
            &[JValue::from(&alias), JValue::from(&null)],
        )?
        .l()?;
    if !existing.as_raw().is_null() {
        return env
            .call_method(&existing, jni::jni_str!("getSecretKey"), jni::jni_sig!("()Ljavax/crypto/SecretKey;"), &[])
            .and_then(|v| v.l());
    }

    let aes = env.new_string("AES")?;
    let generator = env
        .call_static_method(
            jni::jni_str!("javax/crypto/KeyGenerator"),
            jni::jni_str!("getInstance"),
            jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;"),
            &[JValue::from(&aes), JValue::from(&provider)],
        )?
        .l()?;
    let builder = env.new_object(
        jni::jni_str!("android/security/keystore/KeyGenParameterSpec$Builder"),
        jni::jni_sig!("(Ljava/lang/String;I)V"),
        &[JValue::from(&alias), JValue::Int(PURPOSE_ENCRYPT | PURPOSE_DECRYPT)],
    )?;
    let gcm = env.new_string("GCM")?;
    let modes = JObjectArray::<JString>::new(env, 1, &gcm)?;
    let builder = env
        .call_method(
            &builder,
            jni::jni_str!("setBlockModes"),
            jni::jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
            &[JValue::from(&modes)],
        )?
        .l()?;
    let padding = env.new_string("NoPadding")?;
    let paddings = JObjectArray::<JString>::new(env, 1, &padding)?;
    let builder = env
        .call_method(
            &builder,
            jni::jni_str!("setEncryptionPaddings"),
            jni::jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
            &[JValue::from(&paddings)],
        )?
        .l()?;
    let builder = env
        .call_method(
            &builder,
            jni::jni_str!("setKeySize"),
            jni::jni_sig!("(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
            &[JValue::Int(256)],
        )?
        .l()?;
    let spec = env
        .call_method(
            &builder,
            jni::jni_str!("build"),
            jni::jni_sig!("()Landroid/security/keystore/KeyGenParameterSpec;"),
            &[],
        )?
        .l()?;
    env.call_method(
        &generator,
        jni::jni_str!("init"),
        jni::jni_sig!("(Ljava/security/spec/AlgorithmParameterSpec;)V"),
        &[JValue::from(&spec)],
    )?;
    env.call_method(&generator, jni::jni_str!("generateKey"), jni::jni_sig!("()Ljavax/crypto/SecretKey;"), &[])?
        .l()
}

fn cipher<'local>(env: &mut jni::Env<'local>) -> jni::errors::Result<JObject<'local>> {
    let transformation = env.new_string(TRANSFORMATION)?;
    env.call_static_method(
        jni::jni_str!("javax/crypto/Cipher"),
        jni::jni_str!("getInstance"),
        jni::jni_sig!("(Ljava/lang/String;)Ljavax/crypto/Cipher;"),
        &[JValue::from(&transformation)],
    )?
    .l()
}
