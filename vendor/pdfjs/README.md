# PDF.js

Mozilla's PDF viewer, which Emission shows PDFs in on Linux (`emissionpdf.py`). macOS's WebKit shows PDFs itself.

| | |
|---|---|
| Version | 6.5.438 |
| Licence | Apache-2.0 ([LICENSE](LICENSE)); the WebAssembly decoders in `web/wasm` carry their own licences beside them, and `web/iccs` its own |
| From | `pdfjs-6.5.438-dist.zip` (the prebuilt "generic" viewer) from https://github.com/mozilla/pdf.js/releases/tag/v6.5.438, sha256 `fcbe9ba21d9911843e3502adc178a7f549a524a4055f887bedc942e5490c6ba1` |
| Size | 7.0 MB (7,377,226 bytes, 290 files) |

The files are as released, with these left out:

- source maps (`*.map`), the sample PDF (`web/compressed.tracemonkey-pldi-09.pdf`) and the debugger (`web/debugger.*`);
- PDF scripting (`build/pdf.sandbox.mjs`, `web/wasm/quickjs-eval.*` and their licences): Emission turns it off;
- every locale but `en-US` (`web/locale/locale.json` is kept as released).

Emission serves this folder from its own `emission-pdf:` scheme and passes the viewer its options in a script it puts
in `viewer.html`'s head as it serves it (`emissionpdf.page`), so nothing here is edited.

## Updating

```sh
v=6.5.438   # the new version
cd "$(mktemp -d)" && curl -LO "https://github.com/mozilla/pdf.js/releases/download/v$v/pdfjs-$v-dist.zip"
shasum -a 256 "pdfjs-$v-dist.zip" && unzip -q "pdfjs-$v-dist.zip"
find . -name '*.map' -delete
rm -f web/compressed.tracemonkey-pldi-09.pdf web/debugger.* build/pdf.sandbox.mjs web/wasm/quickjs-eval.* web/wasm/LICENSE_*QUICKJS
find web/locale -mindepth 1 -maxdepth 1 -type d ! -name en-US -exec rm -rf {} +
rm -rf "$BAUDE/vendor/pdfjs/build" "$BAUDE/vendor/pdfjs/web" && cp -R LICENSE build web "$BAUDE/vendor/pdfjs/"
```

Then update the version, checksum and size above and in `vendor/README.md`, open a PDF in Emission on Linux, and check
that its Bot's `get_page_text` still reads it (the viewer's options, `PDFViewerApplicationOptions` and
`PDFViewerApplication.pdfDocument`, are what `emissionpdf.py` relies on).
