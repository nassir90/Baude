package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** What a page shows in its place when its host lacks a program it needs (depsview.Missing; schema/deps): its icon,
 * "Kubernetes needs kubectl", the command that installs it there with Copy (or, with none for that host's platform,
 * its install page), and Try again. feature: the page's name. */
@Composable
fun MissingDep(dep: Msg.Dep, feature: String, again: () -> Unit) {
    val c = LocalBaude.current
    val clip = LocalClipboardManager.current
    val uri = LocalUriHandler.current
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterVertically), horizontalAlignment = Alignment.CenterHorizontally) {
        Icon(Adwaita.PackageXGeneric, null, tint = c.dim, modifier = Modifier.size(32.dp.icon))
        Text(depTitle(dep, feature), style = Type.title, color = c.fg, textAlign = TextAlign.Center)
        val fix = dep.fix
        val link = dep.link
        if (!fix.isNullOrBlank()) Row(Modifier.clip(RoundedCornerShape(Gap.codeRadius)).background(c.raised)
            .padding(start = 10.dp, top = 2.dp, bottom = 2.dp, end = 2.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            SelectionContainer(Modifier.weight(1f, fill = false)) { Text(fix, style = Type.mono, color = c.fg) }
            IconButton(Adwaita.EditCopy, Wording.Common.copy) {
                clip.setText(AnnotatedString(fix))
                toast(Wording.Kube.copiedTryAgain)
            }
        } else if (!link.isNullOrBlank()) Button(Wording.Deps.installPage) { try { uri.openUri(link) } catch (_: Exception) {} }
        Button(Wording.Common.tryAgain) { again() }
    }
}

/** What a feature without dep says of it (deps.title): "Kubernetes needs kubectl", or "Codex CLI isn't installed" where
 * the feature's name is in the dependency's. feature: the feature's name. */
fun depTitle(dep: Msg.Dep, feature: String): String {
    val name = feature.removeSuffix("…")
    return if (dep.name.orEmpty().contains(name, ignoreCase = true)) Wording.Deps.notInstalled(dep = dep.name.orEmpty())
    else Wording.Deps.needs(feature = name, dep = dep.name.orEmpty())
}

/** A dependency's row (depsview.row): its name (or title, where a feature's page lists it), then what's said of it while it's there (Installed, Signed in,
 * Running, 3 models), or the command that installs or readies it with Copy (else its install page; a check with no command, its status only). */
@Composable
fun DepRow(dep: Msg.Dep, title: String? = null) {
    val c = LocalBaude.current
    val clip = LocalClipboardManager.current
    val uri = LocalUriHandler.current
    ActionRow(title ?: dep.name.orEmpty(), null, titleLines = if (title != null) 2 else 1, suffix = {
        val fix = dep.fix
        val link = dep.link
        if (dep.present == true) Text(dep.ready ?: Wording.Deps.installed, style = Type.body, color = c.dim)
        else if (!fix.isNullOrBlank()) Row(verticalAlignment = Alignment.CenterVertically) {
            Text(fix, style = Type.mono, color = c.fg, maxLines = 2, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 160.dp))
            IconButton(Adwaita.EditCopy, Wording.Common.copy) {
                clip.setText(AnnotatedString(fix))
                toast(Wording.Deps.copied)
            }
        } else if (!dep.ready.isNullOrBlank()) Text(dep.ready.orEmpty(), style = Type.body, color = c.dim)
        else if (!link.isNullOrBlank() && dep.check != true) Button(Wording.Deps.installPage) {
            try { uri.openUri(link) } catch (_: Exception) {}
        }
    })
}

/** Settings → Dependencies (depsview.Page), Settings' third page: the host picked beside New session (a computer host:
 * the phone runs none of them), then what its features and its machine's apps need and whether it's there, under a
 * heading for each thing that needs them (Providers, Git and GitHub, Kubernetes, …), as its deps answer says, then its
 * deciders (DecidersGroup). */
@Composable
fun DepsPage() {
    val c = LocalBaude.current
    Mesh.tick.value
    val all = subscriptionHosts() // (computer hosts: the phone runs none of them)
    Column(Modifier.fillMaxSize().background(c.frame).verticalScroll(rememberScrollState())) {
        val shown = HostsFilter("deps_hosts", all, picked()?.takeIf { it != "phone" })
        for (h in shown) androidx.compose.runtime.key(h) { HostDeps(h, named = shown.size > 1) }
        shown.firstOrNull()?.let { DecidersGroup(it) }
    }
}

/** A host's dependencies (depsview.HostDeps): under its name (named), a heading for each thing that needs them. */
@Composable
private fun HostDeps(hostId: String, named: Boolean) {
    val c = LocalBaude.current
    var listed by remember(hostId) { mutableStateOf<List<Msg.Dep>?>(null) }
    var error by remember(hostId) { mutableStateOf<String?>(null) }
    LaunchedEffect(hostId) {
        Mesh.ask(hostId, Msg.Deps().json()) { r ->
            if (r.optString("op") == Op.ERROR) error = Msg.Error.from(r).said.orEmpty()
            else listed = Msg.DepsReply.from(r).deps.orEmpty()
        }
    }
    if (named) Text(Mesh.label(hostId), style = Type.title, color = c.fg,
        modifier = Modifier.padding(start = 14.dp, end = 10.dp, top = 14.dp, bottom = 2.dp))
    val e = error
    val l = listed
    if (e != null) BoxedList(listOf(e), "") { ActionRow(it, null) }
    else if (l != null) for ((group, deps) in l.filter { it.where != "app" }.groupBy { it.group.orEmpty() }) {
        if (group.isNotEmpty()) Heading(Wording.byKey[group] ?: group)
        BoxedList(deps, "") { DepRow(it) }
    }
}
