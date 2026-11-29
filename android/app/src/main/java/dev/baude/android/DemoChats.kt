package dev.baude.android

import android.content.Context
import android.content.pm.ApplicationInfo
import org.json.JSONArray
import java.io.File

/** Stand-in chats for screenshots and recordings on an emulator with no host (a theme's scene, its presents): read
 * from the app's own files/demo-chats.json (a list of Session.json objects), which only `adb shell run-as` can write,
 * and only on a debuggable build. They're listed as a host "demo"'s, shown on Home when it's the host picked. */
object DemoChats {
    const val HOST = "demo"
    var on = false

    fun load(ctx: Context) {
        if (ctx.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0) return
        val f = File(ctx.filesDir, "demo-chats.json").takeIf { it.isFile } ?: return
        val list = runCatching { JSONArray(f.readText()) }.getOrNull() ?: return
        Mesh.sessions["demo"] = (0 until list.length()).mapNotNull { list.optJSONObject(it)?.let(Msg.Session::from) }
        HomePrefs.host.value = HOST
        on = true
    }
}
