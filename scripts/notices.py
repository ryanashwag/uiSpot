"""Credits every project uiSpot is built from.

Writes THIRD_PARTY.md, and puts the license texts in dist/uiSpot/licenses so
that they are installed with the app. Run by scripts/build.ps1.
"""
import importlib.metadata
import json
import pathlib
import re
import shutil
import subprocess
import sys
import urllib.request
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "dist" / "uiSpot" / "licenses"
LICENSE_NAME = re.compile(r"(licen[sc]e|copying|notice|authors)", re.I)


def cell(text):
    return " ".join(str(text).split()).replace("|", "/")


def save(folder, name, data):
    target = OUT / folder
    target.mkdir(parents=True, exist_ok=True)
    (target / name).write_bytes(data)


def rust():
    """Crates linked into uiSpot.exe or used to build it."""
    command = ["cargo", "metadata", "--format-version=1", "--locked",
               "--filter-platform=x86_64-pc-windows-msvc"]
    data = json.loads(subprocess.check_output(command, cwd=ROOT))
    used = {node["id"] for node in data["resolve"]["nodes"]}
    rows = []
    for crate in sorted(data["packages"], key=lambda p: (p["name"], p["version"])):
        if crate["id"] not in used or crate["name"] == "uispot":
            continue
        name, version = crate["name"], crate["version"]
        source = pathlib.Path(crate["manifest_path"]).parent
        for file in [*source.glob("*"), *source.glob("LICENSES/*")]:
            if file.is_file() and LICENSE_NAME.search(f"{file.parent.name}/{file.name}"):
                save(f"rust/{name}-{version}", file.name, file.read_bytes())
        link = crate["repository"] or f"https://crates.io/crates/{name}"
        rows.append((name, version, crate["license"] or "see its files", link))
    return rows


def python():
    """Packages frozen into the download engine."""
    rows = []
    for dist in sorted(importlib.metadata.distributions(), key=lambda d: d.metadata["Name"].lower()):
        meta, name = dist.metadata, dist.metadata["Name"]
        if name.lower() == "pip":
            continue
        classifiers = [c.split(" :: ")[-1] for c in meta.get_all("Classifier", []) if c.startswith("License")]
        declared = meta.get("License-Expression") or ", ".join(classifiers) or (meta.get("License") or "").strip()
        if not declared or len(declared) > 80 or "\n" in declared:
            declared = "see its license file"
        for file in dist.files or []:
            path = pathlib.Path(dist.locate_file(file))
            if ".dist-info" in str(file) and LICENSE_NAME.search(str(file)) and path.is_file():
                save(f"python/{name}-{dist.version}", path.name, path.read_bytes())
        rows.append((name, dist.version, declared, f"https://pypi.org/project/{name}/{dist.version}/"))
    return rows


def tools():
    """The programs shipped beside the app. Returns their credit rows."""
    with zipfile.ZipFile(ROOT / "vendor" / "ffmpeg.zip") as archive:
        texts = {pathlib.PurePosixPath(n).name: archive.read(n)
                 for n in archive.namelist() if n.endswith(("/LICENSE", "/README.txt"))}
    for name, data in texts.items():
        save("ffmpeg", name, data)
    readme = texts["README.txt"].decode("utf-8", "replace")
    ffmpeg = re.search(r"Version:\s*(\S+)", readme)[1]
    ffmpeg_source = re.search(r"Source Code:\s*(\S+)", readme)[1]

    deno_exe = ROOT / "dist" / "uiSpot" / "tools" / "deno.exe"
    deno = subprocess.check_output([deno_exe, "--version"], text=True).split()[1]
    url = f"https://raw.githubusercontent.com/denoland/deno/v{deno}/LICENSE.md"
    with urllib.request.urlopen(url, timeout=60) as response:
        save("deno", "LICENSE.md", response.read())

    save("python-runtime", "LICENSE.txt", (pathlib.Path(sys.base_prefix) / "LICENSE.txt").read_bytes())
    python_version = "%d.%d.%d" % sys.version_info[:3]
    return [
        ("FFmpeg (gyan.dev essentials build)", ffmpeg, "GPL-3.0", ffmpeg_source),
        ("Deno", deno, "MIT", f"https://github.com/denoland/deno/tree/v{deno}"),
        ("Python", python_version, "PSF-2.0", f"https://www.python.org/downloads/release/python-{python_version.replace('.', '')}/"),
        ("Inno Setup (installer)", "6", "Inno Setup License", "https://github.com/jrsoftware/issrc"),
    ]


def table(rows):
    lines = ["| Project | Version | License | Source |", "| --- | --- | --- | --- |"]
    lines += [f"| {cell(n)} | {cell(v)} | {cell(l)} | <{s}> |" for n, v, l, s in rows]
    return "\n".join(lines)


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    programs, packages, crates = tools(), python(), rust()
    text = f"""# Third-party projects

uiSpot is built from the work of these projects. Thank you to everyone who makes them.

This file is written by `scripts/notices.py`. In an installed copy, the license
texts are in the `licenses` folder next to `uiSpot.exe`.

## Source code and licenses of a built release

- uiSpot's own code is under the MIT License.
- The download engine combines that code with GPL-licensed Python libraries, so
  the built engine as a whole is distributed under the GPL, version 3.
- FFmpeg is a separate program under the GPL, version 3. The libraries built into
  it are listed in `licenses/ffmpeg/README.txt`, and the build comes from
  <https://www.gyan.dev/ffmpeg/builds/>.
- The installer carries Microsoft's WebView2 setup program, under Microsoft's
  license terms, and runs it only where WebView2 is missing.
- The source of each component, at the version shipped, is linked below.

## Programs

{table(programs)}

## Python packages (download engine)

{table(packages)}

## Rust crates (app)

{table(crates)}
"""
    (ROOT / "THIRD_PARTY.md").write_text(text, encoding="utf-8", newline="\n")
    shutil.copy(ROOT / "THIRD_PARTY.md", OUT / "THIRD_PARTY.md")
    shutil.copy(ROOT / "LICENSE", OUT / "uiSpot-LICENSE.txt")
    print(f"Credited {len(programs)} programs, {len(packages)} Python packages, {len(crates)} crates")


main()
