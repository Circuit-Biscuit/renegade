package org.renegade.browser

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.text.SpannableString
import android.text.style.ForegroundColorSpan
import android.util.Log
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.ArrayAdapter
import android.widget.AutoCompleteTextView
import android.widget.Button
import android.widget.Filter
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import java.io.File
import java.net.URLEncoder
import kotlin.concurrent.thread
import org.json.JSONObject
import org.mozilla.geckoview.ContentBlocking
import org.mozilla.geckoview.GeckoRuntime
import org.mozilla.geckoview.GeckoRuntimeSettings
import org.mozilla.geckoview.GeckoSession
import org.mozilla.geckoview.GeckoSessionSettings
import org.mozilla.geckoview.GeckoView
import org.mozilla.geckoview.WebExtension
import uniffi.renegade_ffi.AddressBar
import uniffi.renegade_ffi.Packs
import uniffi.renegade_ffi.PersonaRecord
import uniffi.renegade_ffi.Suggestion
import uniffi.renegade_ffi.VisitKind
import uniffi.renegade_ffi.personaStorageName

internal const val TAG = "Renegade"

/**
 * The browser (docs/specs/android.md): GeckoView tabs under an address bar, each in a persona's
 * jar; Shield answering every request through the built-in extension ([ShieldBridge]); the vault
 * filling logins through it ([Logins]); and the packs' seed copies.
 */
class MainActivity : Activity() {
    private lateinit var bar: AutoCompleteTextView
    private lateinit var chip: Button
    private lateinit var view: GeckoView
    private lateinit var addressBar: AddressBar
    private lateinit var packs: Packs
    private lateinit var personas: Personas
    private lateinit var logins: Logins
    private lateinit var runtime: GeckoRuntime
    private var extension: WebExtension? = null

    private val tabs = mutableListOf<Tab>()
    lateinit var current: Tab
        private set
    private var nextTab = 1UL

    /** How the next location change began: picked in the address bar, or a link. */
    private var nextVisit = VisitKind.LINK
    private var backCallback: Any? = null

    /**
     * What to load once the extension is ready: allowing it in private sessions reloads it, and a
     * load started meanwhile is lost.
     */
    private var queued: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val appVersion = packageManager.getPackageInfo(packageName, 0).versionName ?: "0.0.0"
        packs = Packs.open(File(filesDir, "packs").path, appVersion)
        addressBar = AddressBar.open(
            File(filesDir, "renegade.db").path,
            pack("destinations", "destinations.json"),
        )
        personas = Personas(File(filesDir, "personas.json"), pack("identity", "characters.json"))
        val shield = ShieldBridge(filesDir, ::pack).apply { start() }

        runtime = runtime()
        val extensions = runtime.webExtensionController
        extensions.ensureBuiltIn("resource://android/assets/extension/", "shield@renegade")
            // Burners are private sessions: Shield and the vault must run there too.
            .then { extensions.setAllowedInPrivateBrowsing(it!!, true) }
            .accept(
                { ext ->
                    ext!!.setMessageDelegate(shield, "renegade")
                    extension = ext
                    tabs.forEach { listen(it.session) }
                    queued?.let(::go)
                },
                { Log.e(TAG, "the built-in extension did not load", it) },
            )

        bar = AutoCompleteTextView(this).apply {
            hint = "Search or address"
            isSingleLine = true
            imeOptions = EditorInfo.IME_ACTION_GO
            inputType = EditorInfo.TYPE_TEXT_VARIATION_URI
            threshold = 1
            setAdapter(SuggestionAdapter())
            setOnItemClickListener { parent, _, position, _ ->
                go((parent.getItemAtPosition(position) as Row).suggestion.url)
            }
            setOnEditorActionListener { _, action, event ->
                val enter = event?.keyCode == KeyEvent.KEYCODE_ENTER
                if (action == EditorInfo.IME_ACTION_GO || enter) go(text.toString())
                action == EditorInfo.IME_ACTION_GO || enter
            }
        }
        chip = Button(this, null, android.R.attr.borderlessButtonStyle).apply {
            isAllCaps = false
            setOnClickListener { menu() }
        }
        val fillBar = LinearLayout(this).apply {
            setBackgroundColor(Color.parseColor("#1a1a1d"))
            setPadding((16 * resources.displayMetrics.density).toInt(), 0, 0, 0)
            visibility = View.GONE
        }
        logins = Logins(this, fillBar)
        view = GeckoView(this)
        show(open(personas.first)) // before the view is in the window, or its first paint is lost
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            fitsSystemWindows = true // Android 15 draws apps edge to edge
            setBackgroundColor(Color.parseColor("#131315"))
            addView(LinearLayout(this@MainActivity).apply {
                addView(chip, LinearLayout.LayoutParams(-2, -1))
                addView(bar, LinearLayout.LayoutParams(0, -2, 1f))
            }, LinearLayout.LayoutParams(-1, -2))
            addView(view, LinearLayout.LayoutParams(-1, 0, 1f))
            addView(fillBar, LinearLayout.LayoutParams(-1, -2))
        })

        val start = intent?.dataString
        if (start != null) go(start) else bar.requestFocus()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.dataString?.let { go(it) }
    }

    override fun onResume() {
        super.onResume()
        if (!current.persona.burner) addressBar.shown(current.id, true)
    }

    override fun onPause() {
        super.onPause()
        if (!current.persona.burner) addressBar.shown(current.id, false)
        thread { runCatching { addressBar.save() }.onFailure { Log.e(TAG, "history", it) } }
    }

    override fun onStop() {
        super.onStop()
        logins.lock()
    }

    @Deprecated("Android 11 and later unlock the vault with BiometricPrompt")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == CONFIRM_CREDENTIAL) logins.authenticated(resultCode == RESULT_OK)
    }

    fun tabOf(session: GeckoSession) = tabs.find { it.session == session }

    /** A new tab in `persona`, in its jar (`contextId`); a burner's is a private session. */
    private fun open(persona: PersonaRecord): Tab {
        val settings = GeckoSessionSettings.Builder()
            .contextId(personaStorageName(persona.id))
            .usePrivateMode(persona.burner)
            .build()
        val tab = Tab(nextTab++, persona, GeckoSession(settings))
        tab.session.navigationDelegate = Navigation(tab)
        tab.session.contentDelegate = object : GeckoSession.ContentDelegate {
            override fun onTitleChange(session: GeckoSession, title: String?) {
                tab.title = title ?: ""
                if (!tab.persona.burner) addressBar.titled(tab.id, tab.title)
            }
        }
        tab.session.open(runtime)
        listen(tab.session)
        tabs += tab
        return tab
    }

    private fun listen(session: GeckoSession) {
        extension?.let { session.webExtensionController.setMessageDelegate(it, logins, "vault") }
    }

    /** Shows `tab` in the view, under the address bar. */
    private fun show(tab: Tab) {
        if (!::current.isInitialized || current != tab) {
            if (::current.isInitialized) {
                if (!current.persona.burner) addressBar.shown(current.id, false)
                current.session.setActive(false)
                view.releaseSession()
            }
            current = tab
            view.setSession(tab.session)
            tab.session.setActive(true)
            if (!tab.persona.burner) addressBar.shown(tab.id, true)
            bar.setText(tab.url, false)
            setBack(tab.canGoBack)
        }
        chip.text = dot(tab.persona, if (tabs.size > 1) "${tab.label} · ${tabs.size}" else tab.label)
    }

    private fun close(tab: Tab) {
        val index = tabs.indexOf(tab)
        tabs.remove(tab)
        val next = when {
            tab != current -> current
            tabs.isEmpty() -> open(personas.first)
            else -> tabs.getOrElse(index) { tabs.last() }
        }
        show(next)
        logins.closed(tab.session)
        if (!tab.persona.burner) addressBar.closed(tab.id)
        tab.session.close()
        // A burner's jar goes with its last session: Gecko keeps private data in memory only.
        if (tabs.none { it.persona == tab.persona }) personas.forget(tab.persona)
    }

    /** The same page in `persona`'s jar: a new session takes the tab's place. */
    private fun move(tab: Tab, persona: PersonaRecord) {
        val moved = open(persona)
        tabs.remove(moved)
        tabs.add(tabs.indexOf(tab), moved)
        if (tab.url.isNotEmpty()) moved.session.loadUri(tab.url)
        show(moved)
        close(tab)
    }

    /**
     * The persona switcher, under the chip: the open tabs, "New tab as…", "Move this tab to…" and
     * "Close this tab". Each persona has its colour; a burner leaves nothing when its tab closes.
     */
    private fun menu() {
        val popup = PopupMenu(this, chip)
        val m = popup.menu
        tabs.forEach { tab ->
            val title = tab.title.ifEmpty { tab.url.ifEmpty { "New tab" } }
            m.add(dot(tab.persona, title)).apply {
                isCheckable = true
                isChecked = tab == current
                setOnMenuItemClickListener { show(tab); true }
            }
        }
        val newTab = m.addSubMenu("New tab as…")
        val moveTab = m.addSubMenu("Move this tab to…")
        for (p in personas.all.filterNot { it.burner }) {
            newTab.add(dot(p, p.label)).setOnMenuItemClickListener { show(open(p)); bar.requestFocus(); true }
            if (p != current.persona) moveTab.add(dot(p, p.label)).setOnMenuItemClickListener { move(current, p); true }
        }
        newTab.add("+ New persona").setOnMenuItemClickListener {
            show(open(personas.add(null, burner = false))); bar.requestFocus(); true
        }
        newTab.add("⚡ Burner (leaves nothing)").setOnMenuItemClickListener {
            show(open(personas.add(null, burner = true))); bar.requestFocus(); true
        }
        moveTab.add("⚡ Burner (leaves nothing)").setOnMenuItemClickListener {
            move(current, personas.add(null, burner = true)); true
        }
        m.add("Close this tab").setOnMenuItemClickListener { close(current); true }
        popup.show()
    }

    /** `text` after a dot in the persona's colour. */
    private fun dot(p: PersonaRecord, text: String) = SpannableString("● $text").apply {
        val colour = runCatching { Color.parseColor(p.colour) }.getOrDefault(Color.GRAY)
        setSpan(ForegroundColorSpan(colour), 0, 1, 0)
    }

    /** What the user typed: an address, or a search with the search pack's default engine. */
    private fun go(input: String) {
        val text = input.trim()
        if (text.isEmpty()) return
        if (extension == null) {
            queued = text
            return
        }
        queued = null
        val url = when {
            "://" in text || text.startsWith("about:") -> text
            ' ' !in text && '.' in text -> "https://$text"
            else -> {
                val engines = JSONObject(pack("search", "engines.json"))
                val default = engines.getString("default")
                val list = engines.getJSONArray("engines")
                val engine = (0 until list.length()).map { list.getJSONObject(it) }
                    .first { it.getString("id") == default }
                engine.getString("search").replace("{query}", URLEncoder.encode(text, "UTF-8"))
            }
        }
        nextVisit = VisitKind.CHOSEN
        bar.dismissDropDown()
        bar.clearFocus()
        current.session.loadUri(url)
    }

    /** A file of pack `name`: the installed version's, or the seed copy the app carries. */
    private fun pack(name: String, file: String): String {
        val installed = runCatching { packs.files(name) }.getOrElse {
            Log.w(TAG, "pack $name is damaged; rolling back", it)
            packs.rollBack(name)
            null
        }
        return installed?.get(file)?.decodeToString()
            ?: assets.open("$name/$file").bufferedReader().use { it.readText() }
    }

    private inner class Navigation(private val tab: Tab) : GeckoSession.NavigationDelegate {
        override fun onLocationChange(
            session: GeckoSession,
            url: String?,
            perms: MutableList<GeckoSession.PermissionDelegate.ContentPermission>,
            hasUserGesture: Boolean,
        ) {
            if (url == null || url == "about:blank") return
            tab.url = url
            logins.navigated(session)
            if (tab == current && !bar.hasFocus()) bar.setText(url, false)
            // A burner leaves nothing: no visit in the history.
            if (!tab.persona.burner) addressBar.navigated(tab.id, url, tab.persona.id, nextVisit, tab == current)
            nextVisit = VisitKind.LINK
        }

        override fun onCanGoBack(session: GeckoSession, canGoBack: Boolean) {
            tab.canGoBack = canGoBack
            if (tab == current) setBack(canGoBack)
        }
    }

    /** Back goes back in the tab while it can; then it leaves the app, as the system does. */
    private fun setBack(enabled: Boolean) {
        if (Build.VERSION.SDK_INT < 33) {
            backCallback = if (enabled) true else null
            return
        }
        val dispatcher = onBackInvokedDispatcher
        (backCallback as? OnBackInvokedCallback)?.let { dispatcher.unregisterOnBackInvokedCallback(it) }
        backCallback = if (enabled) {
            OnBackInvokedCallback { current.session.goBack() }.also {
                dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, it)
            }
        } else {
            null
        }
    }

    @Deprecated("Android 13 and later use the OnBackInvokedCallback in setBack")
    override fun onBackPressed() {
        if (backCallback != null) current.session.goBack() else super.onBackPressed()
    }

    private class Row(val suggestion: Suggestion) {
        override fun toString() =
            if (suggestion.title.isEmpty()) suggestion.url else "${suggestion.title}\n${suggestion.url}"
    }

    /** The address bar's list, ranked by Rust's history and habit (renegade-nav). */
    private inner class SuggestionAdapter :
        ArrayAdapter<Row>(this@MainActivity, android.R.layout.simple_list_item_1) {
        private val filter = object : Filter() {
            override fun performFiltering(input: CharSequence?) = FilterResults().apply {
                val rows = addressBar.suggest(input?.toString() ?: "", 8u).rows.map(::Row)
                values = rows
                count = rows.size
            }

            @Suppress("UNCHECKED_CAST")
            override fun publishResults(input: CharSequence?, results: FilterResults) {
                clear()
                addAll(results.values as? List<Row> ?: emptyList())
                notifyDataSetChanged()
            }

            override fun convertResultToString(result: Any?) =
                (result as? Row)?.suggestion?.url ?: ""
        }

        override fun getFilter() = filter
    }

    companion object {
        private var runtime: GeckoRuntime? = null

        /**
         * One Gecko per process. Nothing phones home (rule 10): no crash reporter, no telemetry
         * delegate, Safe Browsing off. ⚠ Gecko's own background requests are proven by an idle
         * capture on a device (tests/hand-check.md).
         */
        fun Activity.runtime(): GeckoRuntime = runtime ?: GeckoRuntime.create(
            applicationContext,
            GeckoRuntimeSettings.Builder()
                .contentBlocking(
                    ContentBlocking.Settings.Builder()
                        .safeBrowsing(ContentBlocking.SafeBrowsing.NONE)
                        .build(),
                )
                .build(),
        ).also { runtime = it }
    }
}
