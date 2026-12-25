package dev.baude.android

import android.content.Context
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import org.apache.commons.csv.CSVFormat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.URI
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The browser process manages this profile’s vault locally. The host protocol carries no passwords. */
internal class BrowserPasswords(private val ctx: Context, profile: String) {
    private val alias = "dev.baude.Emission.$profile"
    private val file = AtomicFile(File(ctx.noBackupFilesDir, "$alias.vault"))

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        check(!file.baseFile.exists())
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256).build())
        return gen.generateKey()
    }

    private fun read(): JSONObject {
        if (!file.baseFile.exists()) return JSONObject()
        val bytes = file.readFully()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12))
        return JSONObject(cipher.doFinal(bytes, 12, bytes.size - 12).toString(Charsets.UTF_8))
    }

    /** Why the vault didn't do what it was asked, in Emission's words. */
    class Refused(why: String) : Exception(why)

    @Synchronized fun importCsv(uri: Uri): String {
        val bytes = try { ctx.contentResolver.openInputStream(uri)!!.use { input ->
            val out = java.io.ByteArrayOutputStream()
            val buffer = ByteArray(16384)
            while (true) {
                val n = input.read(buffer)
                if (n < 0) break
                if (out.size() + n > 16 * 1024 * 1024) throw Refused(Wording.Emission.fileTooBig)
                out.write(buffer, 0, n)
            }
            out.toByteArray()
        } } catch (e: Refused) {
            throw e
        } catch (_: Exception) {
            throw Refused(Wording.Emission.fileUnread)
        }
        val vault = read()
        val (rows, skipped) = parse(bytes.toString(Charsets.UTF_8))
        for ((who, password) in rows)
            (vault.optJSONObject(who.first) ?: JSONObject().also { vault.put(who.first, it) }).put(who.second, password)
        if (rows.isEmpty()) throw Refused(Wording.Emission.fileNoPasswords)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val encrypted = cipher.doFinal(vault.toString().toByteArray())
        var stream: java.io.FileOutputStream? = null
        try {
            stream = file.startWrite()
            stream.write(cipher.iv)
            stream.write(encrypted)
            file.finishWrite(stream)
        } catch (e: Exception) {
            stream?.let(file::failWrite)
            throw Refused(Wording.Emission.vaultUnsaved)
        }
        return Wording.Emission.csvImported(count = rows.size.toString(), skipped = skipped.toString())
    }

    /** The site a page at url signs in to, and what's saved for it: each user name's password. */
    @Synchronized fun choices(url: String?): Pair<String, Map<String, String>> {
        val site = origin(url) ?: throw Refused(Wording.Emission.fillHttpsFirst)
        if (!file.baseFile.exists()) throw Refused(Wording.Emission.noImported)
        val accounts = read().optJSONObject(site) ?: throw Refused(Wording.Emission.fillNone)
        return site to accounts.keys().asSequence().associateWith { accounts.getString(it) }
    }

    fun script(site: String, user: String, password: String): String {
        val values = JSONArray().put(site).put(user).put(password)
        val js = ctx.assets.open("emission/fill-password.js").bufferedReader().use { it.readText() }
        return "(() => {const [site,user,password]=$values;\n$js\n})()"
    }

    companion object {
        /** A browser's exported CSV: each site and user name's password (the last of any said twice), and how many of its
         * rows were skipped. */
        fun parse(csv: String): Pair<Map<Pair<String, String>, String>, Int> {
            val found = linkedMapOf<Pair<String, String>, String>()
            var skipped = 0
            try {
                CSVFormat.DEFAULT.builder().setHeader().setSkipHeaderRecord(true).setIgnoreHeaderCase(true).build()
                    .parse(csv.removePrefix("\uFEFF").reader()).use { rows ->
                        require(listOf("url", "username", "password").all { it in rows.headerMap })
                        for (row in rows) {
                            val site = origin(row["url"])
                            val password = row["password"]
                            if (site == null || password.isEmpty() || found.put(site to row["username"], password) != null) skipped++
                        }
                    }
            } catch (_: Exception) {
                throw Refused(Wording.Emission.csvFormat)
            }
            return found to skipped
        }

        fun origin(url: String?): String? {
            val uri = runCatching { URI(url ?: return null) }.getOrNull() ?: return null
            val host = uri.host?.lowercase() ?: return null
            if (!uri.scheme.equals("https", true) || uri.userInfo != null || uri.port > 65535) return null
            return "https://$host" + if (uri.port in setOf(-1, 443)) "" else ":${uri.port}"
        }
    }
}
