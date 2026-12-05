"""emissionpdf — PDFs in Emission's Linux pages: WebKitGTK built without its own PDF.js downloads them, and its own
(2.40 on) shows them in a frame of another origin, which a Bot's tools can't read; so a PDF a tab goes to is shown
there in PDF.js's viewer of Emission's own (vendor/pdfjs, Mozilla's prebuilt generic viewer). The PDF's response is
handed to a download into a folder of this run's own (its cookies, its POST: not fetched again), and the viewer put
in the tab as the PDF's own page (load_alternate_html: the tab's address, its history, back and reload are the PDF's),
its files and the PDF's bytes served from Emission's own scheme, emission-pdf:, so the viewer fetches nothing from
the network itself. macOS's WebKit shows PDFs itself: this isn't used there.
"""
import atexit
import html
import json
import os
import re
import secrets
import shutil
import tempfile
import urllib.parse

from gi.repository import Gio, GLib  # noqa: E402

SCHEME = "emission-pdf"
ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "vendor", "pdfjs")
VIEWER = f"{SCHEME}://viewer/web/viewer.html"
TYPES = {".mjs": "text/javascript", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm",
         ".svg": "image/svg+xml", ".png": "image/png", ".gif": "image/gif", ".json": "application/json",
         ".html": "text/html", ".ftl": "text/plain"}
GENERIC = {"application/octet-stream", "binary/octet-stream", "application/download", "application/force-download",
           "application/x-download", "application/unknown"}

docs = {}  # (token: {view, url, name, path, done, why, waiting}: the PDFs this run's shown, one a view)
folder = []


def is_pdf(response):
    """Whether response (a page's own, its main frame's) is a PDF: said so, or sent as any file with a .pdf name."""
    mime = (response.get_mime_type() or "").split(";")[0].strip().lower()
    if mime in ("application/pdf", "application/x-pdf"):
        return True
    return mime in GENERIC and file_name(response).lower().endswith(".pdf")


def file_name(response):
    return response.get_suggested_filename() or os.path.basename(
        urllib.parse.unquote(urllib.parse.urlsplit(response.get_uri() or "").path))


def registered(context):
    """emission-pdf: served in context (once a context): its pages secure, as a local file's would be."""
    if getattr(context, "emission_pdf", False):
        return
    context.emission_pdf = True
    context.register_uri_scheme(SCHEME, serve)
    security = context.get_security_manager()
    security.register_uri_scheme_as_secure(SCHEME)
    security.register_uri_scheme_as_cors_enabled(SCHEME)


def expect(view, url, name=None):
    """A token for the PDF at url view's main frame is getting (name: its file's; or, reloaded, the one it had), its
    download to come (taken: claim); any it showed before let go."""
    for token, d in list(docs.items()):
        if d["view"] is view:
            name = name or d["name"]
            drop(token)
    token = secrets.token_hex(16)
    docs[token] = {"view": view, "url": url, "name": name or "document.pdf", "path": None, "done": False, "why": None,
                   "waiting": [], "claimed": False}
    return token


def doc_url(token):
    """Where the viewer reads token's PDF (its file's name last: the name PDF.js gives it, saved or titled)."""
    return f"{SCHEME}://viewer/doc/{token}/{urllib.parse.quote(docs[token]['name'])}"


def claim(download):
    """The token of the PDF download is (one expect made for its view and address), or None: an ordinary download."""
    view, url = download.get_web_view(), download.get_request().get_uri()
    for token, d in docs.items():
        if d["view"] is view and d["url"] == url and not d["claimed"]:
            d["claimed"] = True
            return token
    return None


def destination(token):
    """Where token's PDF is written: this run's own folder, removed as it ends."""
    if not folder:
        folder.append(tempfile.mkdtemp(prefix="emission-pdf-"))
        atexit.register(shutil.rmtree, folder[0], True)
    docs[token]["path"] = os.path.join(folder[0], token + ".pdf")
    return docs[token]["path"]


def finished(token, why=None):
    """token's download ended (why: how it failed): what the viewer's waiting on given it."""
    d = docs.get(token)
    if d is None or d["done"]:
        return
    d["done"], d["why"] = True, why
    for request in d.pop("waiting"):
        answer(request, d)
    d["waiting"] = []


def drop(token):
    d = docs.pop(token, None)
    if d is None:
        return
    for request in d["waiting"]:
        request.finish_error(GLib.Error.new_literal(Gio.io_error_quark(), "closed", Gio.IOErrorEnum.CANCELLED))
    if d["path"]:
        try:
            os.remove(d["path"])
        except OSError:
            pass


def dropped(view):
    """view's closed: its PDF let go."""
    for token, d in list(docs.items()):
        if d["view"] is view:
            drop(token)


def page(token):
    """The viewer's page for token's PDF: PDF.js's viewer.html, told before it starts where the PDF is and to keep to
    itself (no history of its own: the tab's address stays the PDF's; no saved preferences, no scripts in PDFs)."""
    d = docs[token]
    options = {"defaultUrl": doc_url(token), "disableHistory": True, "disablePreferences": True,
               "enableScripting": False, "disableRange": True, "disableStream": True,
               "localeProperties": {"lang": "en-US"}}
    setup = ("<script>document.addEventListener('webviewerloaded', () => {"
             f"const o = {json.dumps(options)};"
             "for (const k in o) PDFViewerApplicationOptions.set(k, o[k]);});</script>")
    with open(os.path.join(ROOT, "web", "viewer.html"), encoding="utf-8") as f:
        text = f.read()
    return re.sub(r"<title>[^<]*</title>", lambda _m: f"<title>{html.escape(d['name'])}</title>",
                  text.replace("<head>", "<head>" + setup, 1), count=1)


def showing(view):
    """Whether view's page is the viewer (the main resource Emission's own, under the PDF's address)."""
    resource = view.get_main_resource()
    return resource is not None and (resource.get_uri() or "").startswith(SCHEME + ":")


def reopen_js(token):
    """A body (run in the viewer's own world) opening token's PDF in it: its page reloaded, the tab's history as it
    was."""
    return f"await PDFViewerApplication.open({{url: {json.dumps(doc_url(token))}}});"


def text_js(cap):
    """A body (run in the viewer's own world) giving the PDF's text, page by page, cut at cap characters."""
    return (f"const app = window.PDFViewerApplication, cap = {int(cap)};"
            "if (!app) return null; await app.initializedPromise;"
            "for (let i = 0; i < 100 && !app.pdfDocument; i++) await new Promise(r => setTimeout(r, 100));"
            "const doc = app.pdfDocument; if (!doc) return 'The PDF hasn\\'t loaded.';"
            "let out = '';"
            "for (let p = 1; p <= doc.numPages; p++) {"
            "  const items = (await (await doc.getPage(p)).getTextContent()).items;"
            "  out += (p > 1 ? '\\n\\n' : '') + '[Page ' + p + ' of ' + doc.numPages + ']\\n' +"
            "    items.map(i => (i.str || '') + (i.hasEOL ? '\\n' : '')).join('');"
            "  if (out.length > cap) return out.slice(0, cap) + '\\n(… cut short at page ' + p + ')'; }"
            "return out;")


def serve(request):
    """An emission-pdf: request: the viewer's own files (vendor/pdfjs), or a PDF's bytes, to its own view only."""
    parts = urllib.parse.urlsplit(request.get_uri())
    path = urllib.parse.unquote(parts.path)
    if parts.netloc != "viewer":
        return missing(request)
    if path.startswith("/doc/"):
        d = docs.get(path.split("/")[2])
        if d is None or request.get_web_view() is not d["view"]:
            return missing(request)
        if d["done"]:
            return answer(request, d)
        d["waiting"].append(request)
        return
    file = os.path.normpath(os.path.join(ROOT, path.lstrip("/")))
    if not file.startswith(ROOT + os.sep) or not os.path.isfile(file):
        return missing(request)
    send(request, file, TYPES.get(os.path.splitext(file)[1], "application/octet-stream"))


def answer(request, d):
    if d["why"] is not None or not d["path"]:
        request.finish_error(GLib.Error.new_literal(Gio.io_error_quark(), d["why"] or "no PDF",
                                                    Gio.IOErrorEnum.FAILED))
        return
    send(request, d["path"], "application/pdf")


def send(request, path, mime):
    try:
        with open(path, "rb") as f:
            data = f.read()
    except OSError as e:
        request.finish_error(GLib.Error.new_literal(Gio.io_error_quark(), e.strerror or "unreadable",
                                                    Gio.IOErrorEnum.FAILED))
        return
    request.finish(Gio.MemoryInputStream.new_from_bytes(GLib.Bytes.new(data)), len(data), mime)


def missing(request):
    request.finish_error(GLib.Error.new_literal(Gio.io_error_quark(), request.get_uri(),
                                                Gio.IOErrorEnum.NOT_FOUND))
