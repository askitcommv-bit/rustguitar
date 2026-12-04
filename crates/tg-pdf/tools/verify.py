"""Checks a PDF written by tg-pdf with independent readers and renders it.

    python -I verify.py file.pdf [expected text ...]

- pypdf (strict) and PyMuPDF parse it without repairs;
- every embedded FontFile2 loads in fontTools;
- text extracted by PyMuPDF and poppler's pdftotext contains the expected strings;
- Ghostscript renders every page without warnings, and PyMuPDF renders PNGs
  next to the PDF (file-p1-mupdf.png, file-gs-p1.png, ...) to look at.
Exits non-zero on any failure.
"""
import io, shutil, subprocess, sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8")
pdf = Path(sys.argv[1]).resolve()
expected = sys.argv[2:]
failures = []
def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        failures.append(what)

import pypdf
r = pypdf.PdfReader(str(pdf), strict=True)
check(len(r.pages) > 0, f"pypdf strict: {len(r.pages)} pages, info {dict(r.metadata or {})}")
from fontTools.ttLib import TTFont
for i, page in enumerate(r.pages):
    for name, ref in (page["/Resources"].get("/Font") or {}).items():
        desc = ref.get_object()["/DescendantFonts"][0].get_object()["/FontDescriptor"].get_object()
        if "/FontFile2" in desc:
            data = desc["/FontFile2"].get_object().get_data()
            tt = TTFont(io.BytesIO(data))
            check(True, f"p{i+1} {name} {desc['/FontName']}: {len(data)} B, {tt['maxp'].numGlyphs} glyphs, tables {sorted(tt.keys())}")

import pymupdf
doc = pymupdf.open(str(pdf))
check(not doc.is_repaired, "PyMuPDF opens without repair")
mu_text = ""
for i, p in enumerate(doc):
    mu_text += p.get_text()
    p.get_pixmap(dpi=144).save(str(pdf.with_name(f"{pdf.stem}-p{i+1}-mupdf.png")))
    links = [l.get("uri") for l in p.get_links()]
    print(f"     p{i+1} {p.rect.width:.1f}x{p.rect.height:.1f} pt, links {links}, fonts {[f[3] for f in p.get_fonts()]}")
print(f"     bookmarks {doc.get_toc()}")

pt = shutil.which("pdftotext")
# Xpdf's pdftotext 4.00 writes U+1D11E as two UTF-8-encoded surrogate halves; rejoin them.
raw = subprocess.run([pt, "-enc", "UTF-8", str(pdf), "-"], capture_output=True).stdout if pt else b""
pop_text = raw.decode("utf-8", "surrogatepass").encode("utf-16-le", "surrogatepass").decode("utf-16-le", "replace")
# Readers differ in where they put spaces between separately drawn words: compare without whitespace.
squash = lambda t: "".join(t.split())
for s in expected:
    check(squash(s) in squash(mu_text), f"PyMuPDF text has {s!r}")
    if pt:
        check(squash(s) in squash(pop_text), f"pdftotext text has {s!r}")
bad = sorted({hex(ord(c)) for c in mu_text + pop_text if ord(c) < 32 and not c.isspace()})
check(not bad, f"no control characters in extracted text {bad}")

gs = shutil.which("gswin64c") or shutil.which("gs")
if gs:
    out = f"{pdf.stem}-gs-p%d.png"  # relative, and no text after %d: gs 10.05 -dSAFER refuses "x-p%d-gs.png"
    res = subprocess.run([gs, "-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-dPDFSTOPONERROR", "-dPDFSTOPONWARNING",
                          "-sDEVICE=png16m", "-r110", "-dTextAlphaBits=4", "-dGraphicsAlphaBits=4",
                          f"-sOutputFile={out}", pdf.name], capture_output=True, text=True, cwd=pdf.parent)
    check(res.returncode == 0 and not res.stdout.strip() and not res.stderr.strip(),
          f"Ghostscript renders cleanly {res.stdout.strip()} {res.stderr.strip()}")

print(f"{len(failures)} failure(s)")
sys.exit(1 if failures else 0)
