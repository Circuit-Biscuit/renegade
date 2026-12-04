package org.renegade.browser

import android.util.Base64
import java.io.File
import org.json.JSONArray
import org.json.JSONObject
import org.mozilla.geckoview.GeckoSession
import uniffi.renegade_ffi.PersonaRecord
import uniffi.renegade_ffi.newPersona

/**
 * The personas (docs/specs/personas.md): each tab's GeckoSession runs in its persona's
 * `contextId`, one cookie and storage jar per persona. They are kept in `<files>/personas.json`,
 * app-private; a burner is kept only in memory and forgotten with its last tab.
 *
 * ponytail: a JSON file, not the desktop's `persona` table: the app has no other use for the
 * store yet. Moves into the database through the FFI when the identity scripts need more.
 */
class Personas(private val file: File, private val identityPack: String) {
    /** In the order they were made; burners last, while they have tabs. */
    val all = mutableListOf<PersonaRecord>()

    init {
        if (file.exists()) {
            val list = JSONArray(file.readText())
            for (i in 0 until list.length()) all += record(list.getJSONObject(i))
        }
        if (all.isEmpty()) add(null, burner = false) // the first is `tabs`
    }

    val first: PersonaRecord get() = all.first()

    /** A new persona, called `label` or by its character's name, with its own jar. */
    fun add(label: String?, burner: Boolean): PersonaRecord {
        val persona = newPersona(identityPack, label, burner, all)
        all += persona
        if (!burner) save()
        return persona
    }

    /** A burner whose last tab closed: its jar went with its sessions, and now its record. */
    fun forget(persona: PersonaRecord) {
        if (persona.burner) all.remove(persona)
    }

    private fun save() {
        val list = JSONArray()
        all.filterNot { it.burner }.forEach { p ->
            list.put(
                JSONObject()
                    .put("id", p.id)
                    .put("label", p.label)
                    .put("colour", p.colour)
                    .put("glyph", p.glyph)
                    .put("character", p.characterJson)
                    .put("seed", Base64.encodeToString(p.seed, Base64.NO_WRAP)),
            )
        }
        val part = File(file.path + ".part")
        part.writeText(list.toString())
        part.renameTo(file)
    }

    private fun record(o: JSONObject) = PersonaRecord(
        id = o.getString("id"),
        label = o.getString("label"),
        colour = o.getString("colour"),
        glyph = o.getString("glyph"),
        characterJson = o.getString("character"),
        seed = Base64.decode(o.getString("seed"), Base64.NO_WRAP),
        burner = false,
    )
}

/** A tab: its id in the address bar's history, its persona, and the session that shows it. */
class Tab(val id: ULong, val persona: PersonaRecord, val session: GeckoSession) {
    var url = ""
    var title = ""
    var canGoBack = false

    /** The persona's name as menus show it: a burner's starts with ⚡. */
    val label get() = name(persona)

    companion object {
        fun name(p: PersonaRecord) = if (p.burner) "⚡ Burner" else p.label
    }
}
