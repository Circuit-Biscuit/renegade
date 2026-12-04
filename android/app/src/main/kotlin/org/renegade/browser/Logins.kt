package org.renegade.browser

import android.graphics.Color
import android.os.SystemClock
import android.util.Log
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import java.io.File
import java.net.URI
import org.json.JSONObject
import org.mozilla.geckoview.GeckoResult
import org.mozilla.geckoview.GeckoSession
import org.mozilla.geckoview.WebExtension
import uniffi.renegade_ffi.Vault
import uniffi.renegade_ffi.VaultHeard
import uniffi.renegade_ffi.VaultLogin
import uniffi.renegade_ffi.VaultOffer
import uniffi.renegade_ffi.hearVault
import uniffi.renegade_ffi.siteOf

/** How long after its submit a sign-in may still be offered for saving. */
private const val PENDING_MS = 60_000L

/**
 * The vault in the app (docs/specs/android.md, "Vault"): `<files>/vault.db`, opened only after
 * the user unlocks ([VaultKeystore]), and closed again when the app goes to the background.
 *
 * The page side is the desktop's own agent (`agent.js`) and fill (`fill.js`), run by the built-in
 * extension as a content script, in its own world: the page's scripts cannot talk for it. What
 * it says is still page content (rule 9): `hearVault` checks and bounds it, the site is the one
 * Gecko reports for the frame, never one the page names, and nothing is filled or saved until the
 * user taps. Only top frames: a frame's sign-in is neither offered nor filled.
 *
 * - A login field takes the keyboard → the bar offers the site's logins (the tab's persona's
 *   first), or "Unlock" while the vault is closed; a tap answers the extension's question with
 *   the login, and `fill.js` fills it.
 * - A form with a password is sent, and the next page (or the same one) shows no password field
 *   within a minute → the bar offers to save it, or to update a changed password.
 *
 * ponytail: the vault works on the UI thread: no master password on Android, so opening is a
 * file and one keystore decryption.
 */
class Logins(
    private val activity: MainActivity,
    private val bar: LinearLayout,
) : WebExtension.MessageDelegate {
    private val keystore = VaultKeystore(File(activity.filesDir, "vault"))
    private val path = File(activity.filesDir, "vault.db").path
    private var vault: Vault? = null

    /** The extension's question about the login field that has the keyboard, while it waits. */
    private var asking: Pair<GeckoSession, GeckoResult<Any>>? = null

    /** Sessions where the bar was closed: quiet until their next page. */
    private val quiet = mutableSetOf<GeckoSession>()

    private class Pending(
        val site: String,
        val origin: String,
        val username: String,
        val password: String,
        val at: Long,
    )

    /** A sign-in sent, by session, until it is known to have worked. */
    private val pending = mutableMapOf<GeckoSession, Pending>()

    fun authenticated(ok: Boolean) {
        keystore.pending?.invoke(ok)
        keystore.pending = null
    }

    override fun onMessage(
        nativeApp: String,
        message: Any,
        sender: WebExtension.MessageSender,
    ): GeckoResult<Any>? {
        val heard = (message as? String)?.let(::hearVault) ?: return null
        if (!sender.isTopLevel) return null
        val session = sender.session ?: return null
        val tab = activity.tabOf(session) ?: return null
        val site = siteOf(sender.url) ?: return null
        when (heard) {
            is VaultHeard.Focus -> {
                if (heard.contact || heard.new || session in quiet || session != activity.current.session) return null
                val answer = GeckoResult<Any>()
                asking?.second?.complete(null)
                asking = session to answer
                offerFill(tab, site, origin(sender.url))
                return answer
            }
            is VaultHeard.Submitted -> pending[session] = Pending(
                site, origin(sender.url), heard.username, heard.password, SystemClock.elapsedRealtime(),
            )
            is VaultHeard.Settled -> {
                val p = pending[session] ?: return null
                if (heard.password) return null // the sign-in failed, or has not finished yet
                pending.remove(session)
                if (p.site == site && SystemClock.elapsedRealtime() - p.at < PENDING_MS) offerSave(tab, p)
            }
            VaultHeard.Blur -> Unit // tapping the bar blurs the page: the bar stays
        }
        return null
    }

    /** The tab showing `session` went to another page, or closed. */
    fun navigated(session: GeckoSession) {
        quiet.remove(session)
        if (asking?.first == session) hide()
    }

    fun closed(session: GeckoSession) {
        navigated(session)
        pending.remove(session)
    }

    /** The app went to the background: the vault closes, and a sign-in's password is dropped. */
    fun lock() {
        vault?.close()
        vault = null
        pending.clear()
        hide()
    }

    private fun offerFill(tab: Tab, site: String, origin: String) {
        val vault = vault ?: return show("Fill a login on $site?", "Unlock" to {
            unlock { offerFill(tab, site, origin) }
        })
        val logins = runCatching { vault.loginsFor(site) }.getOrDefault(emptyList())
            .sortedBy { if (it.persona == tab.persona.id) 0 else 1 }
        if (logins.isEmpty()) return hide()
        show("Fill:", *logins.take(3).map { login ->
            login.username.ifEmpty { "(no username)" } to {
                val fill = JSONObject()
                    .put("origin", origin)
                    .put("username", login.username)
                    .put("password", login.password)
                // Filling moves the keyboard between the fields: quiet until the next page.
                quiet += tab.session
                asking?.second?.complete(fill.toString())
                asking = null
                runCatching { vault.markUsed(login.id) }
                hide()
            }
        }.toTypedArray())
    }

    private fun offerSave(tab: Tab, p: Pending) {
        val offer = vault?.let { runCatching { it.offer(p.site, p.username, p.password) }.getOrNull() }
        if (offer is VaultOffer.Known) return
        val verb = if (offer is VaultOffer.Update) "Update" else "Save"
        val who = p.username.ifEmpty { "this login" }
        show("$verb $who for ${p.site}?", verb to {
            unlock {
                val vault = vault ?: return@unlock
                val replace = when (val o = vault.offer(p.site, p.username, p.password)) {
                    is VaultOffer.Known -> return@unlock hide()
                    is VaultOffer.Update -> o.id
                    VaultOffer.Save -> null
                }
                val persona = tab.persona.id.takeUnless { tab.persona.burner }
                vault.save(VaultLogin(0, p.site, p.origin, p.username, p.password, persona), replace)
                hide()
                Toast.makeText(activity, "Saved in the vault", Toast.LENGTH_SHORT).show()
            }
        })
    }

    /** Opens the vault, asking the user to unlock first. */
    private fun unlock(then: () -> Unit) {
        if (vault != null) return then()
        keystore.authenticate(activity) { ok ->
            if (!ok) {
                Toast.makeText(activity, "The vault needs a screen lock, and you to unlock", Toast.LENGTH_LONG).show()
                return@authenticate
            }
            vault = runCatching { Vault.open(path, keystore) }.getOrElse {
                // The error names the cause (a keystore failure, a damaged file), never a secret.
                Log.e(TAG, "the vault did not open: ${it.message}")
                Toast.makeText(activity, "The vault did not open", Toast.LENGTH_LONG).show()
                return@authenticate
            }
            then()
        }
    }

    /** The bar under the page: a line of text, its buttons, and ✕. */
    private fun show(text: String, vararg actions: Pair<String, () -> Unit>) {
        bar.removeAllViews()
        bar.addView(TextView(activity).apply {
            this.text = text
            setTextColor(MUTED)
            gravity = Gravity.CENTER_VERTICAL
        }, LinearLayout.LayoutParams(0, -1, 1f))
        for ((label, act) in actions) bar.addView(flatButton(label, ACCENT) { act() })
        bar.addView(flatButton("✕", MUTED) {
            asking?.first?.let(quiet::add)
            hide()
        })
        bar.visibility = View.VISIBLE
    }

    private fun hide() {
        asking?.second?.complete(null)
        asking = null
        bar.visibility = View.GONE
    }

    private fun flatButton(label: String, colour: Int, click: () -> Unit) =
        Button(activity, null, android.R.attr.borderlessButtonStyle).apply {
            text = label
            isAllCaps = false
            setTextColor(colour)
            setOnClickListener { click() }
        }

    private fun origin(url: String): String = runCatching {
        val u = URI(url)
        if (u.port == -1) "${u.scheme}://${u.host}" else "${u.scheme}://${u.host}:${u.port}"
    }.getOrDefault("")

    companion object {
        val MUTED = Color.parseColor("#a1a1aa")
        val ACCENT = Color.parseColor("#ff7a1a")
    }
}
