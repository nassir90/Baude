# vendor

Libraries Baude and Record use, kept here so they work without installing anything. `widgets.py` puts this folder
first on `sys.path`.

| Library | Version | Licence | From |
|---|---|---|---|
| [Pygments](https://pygments.org) (`pygments/`): syntax highlighting of code in chats and the Code page | 2.21.0 | BSD-2-Clause ([pygments.LICENSE](pygments.LICENSE), [pygments.AUTHORS](pygments.AUTHORS)) | `pygments-2.21.0-py3-none-any.whl` from PyPI, sha256 `2363c69b61c4a97c838da3b130dcd6468f4848992b21a82f2a63ec34377137d9`, unchanged |
| [PDF.js](https://mozilla.github.io/pdf.js/) (`pdfjs/`): the PDF viewer Emission shows PDFs in on Linux; [pdfjs/README.md](pdfjs/README.md) says what was left out and how to update | 6.5.438 | Apache-2.0 ([pdfjs/LICENSE](pdfjs/LICENSE)) | `pdfjs-6.5.438-dist.zip` from its GitHub release, sha256 `fcbe9ba21d9911843e3502adc178a7f549a524a4055f887bedc942e5490c6ba1`, trimmed (7.0 MB) |
