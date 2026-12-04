package org.renegade.browser

import android.util.Base64
import android.util.Log
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread
import org.json.JSONObject
import org.mozilla.geckoview.GeckoResult
import org.mozilla.geckoview.WebExtension
import uniffi.renegade_ffi.ResourceKind
import uniffi.renegade_ffi.Shield
import uniffi.renegade_ffi.ShieldRequest
import uniffi.renegade_ffi.ShieldVerdict

/**
 * Shield, layer 1 (docs/specs/android.md): the built-in extension's question about a request,
 * answered with `Shield.check`'s verdict.
 */
class ShieldBridge(private val filesDir: File, private val pack: (String, String) -> String) :
    WebExtension.MessageDelegate {
    /** Set once the filter lists are ready; until then every request is let through. */
    @Volatile private var shield: Shield? = null

    /**
     * Shield over the lists the `lists` pack turns on by default: each fetched from its publisher
     * (or a mirror) the first time, then compiled. ponytail: fetched once and never refreshed;
     * the desktop's update schedule (renegade-shield `Lists`) comes with pack updates.
     */
    fun start() {
        val index = pack("lists", "lists.json")
        val standIns = pack("shield-core", "stand-ins.json")
        val dir = File(filesDir, "lists").apply { mkdirs() }
        thread(name = "shield") {
            val lists = JSONObject(index).getJSONArray("lists")
            for (i in 0 until lists.length()) {
                val list = lists.getJSONObject(i)
                if (!list.optBoolean("default")) continue
                val file = File(dir, list.getString("id") + ".txt")
                if (file.exists()) continue
                val mirrors = list.optJSONArray("mirrors")
                val urls = listOf(list.getString("url")) +
                    (0 until (mirrors?.length() ?: 0)).map { mirrors!!.getString(it) }
                urls.firstNotNullOfOrNull { fetch(it) }?.let { body ->
                    File(dir, file.name + ".part").apply { writeBytes(body); renameTo(file) }
                } ?: Log.w(TAG, "list ${list.getString("id")} could not be fetched")
            }
            val s = Shield.fromLists(dir.path, index)
            s.setStandIns(standIns)
            shield = s
            Log.i(TAG, "Shield is on")
        }
    }

    private fun fetch(url: String): ByteArray? = runCatching {
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = 15_000
        c.readTimeout = 30_000
        try {
            if (c.responseCode == 200) c.inputStream.use { it.readBytes() } else null
        } finally {
            c.disconnect()
        }
    }.getOrNull()

    override fun onMessage(
        nativeApp: String,
        message: Any,
        sender: WebExtension.MessageSender,
    ): GeckoResult<Any>? {
        val m = message as? JSONObject ?: return null
        val verdict = shield?.check(
            ShieldRequest(
                url = m.optString("url"),
                method = m.optString("method"),
                source = m.optString("source"),
                page = m.optString("page"),
                kind = runCatching { ResourceKind.valueOf(m.optString("kind")) }
                    .getOrDefault(ResourceKind.OTHER),
            ),
        ) ?: ShieldVerdict.Allow
        // Addresses only with `adb shell setprop log.tag.Renegade DEBUG`, as the desktop logs
        // them only at debug.
        if (verdict != ShieldVerdict.Allow && Log.isLoggable(TAG, Log.DEBUG)) {
            Log.d(TAG, "${verdict::class.simpleName} ${m.optString("url")}")
        }
        val answer = JSONObject()
        when (verdict) {
            ShieldVerdict.Allow -> answer.put("verdict", "allow")
            ShieldVerdict.Block -> answer.put("verdict", "block")
            is ShieldVerdict.StandIn -> answer.put("verdict", "stand-in")
                .put("mime", verdict.mime)
                .put("body", Base64.encodeToString(verdict.body, Base64.NO_WRAP))
            is ShieldVerdict.Rewrite -> answer.put("verdict", "rewrite")
                .put("url", verdict.url ?: "")
                .put("referrer", verdict.referrer ?: "")
                .put("gpc", verdict.gpc)
                .put("cookies", verdict.cookies)
        }
        // A string: the bridge refuses a JSONObject as a reply ("Invalid event data for callback").
        return GeckoResult.fromValue(answer.toString())
    }
}
