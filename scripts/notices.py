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


GITHUB = "https://github.com/"
# Xiph's own mirrors.
XIPH = GITHUB + "xiph/"
FREEDESKTOP = "https://gitlab.freedesktop.org/"
SOURCEFORGE = "https://sourceforge.net/projects/"
WEBM = "https://chromium.googlesource.com/webm/"

# Commits of x264 by version, as written in ffmpeg.exe itself.
X264 = {"0.165.3223": "0480cb05fa188d37ae87e8f4fd8f1aea3711f7ee"}

# The libraries built into the static FFmpeg, by the name its README.txt gives
# them: (license, source). In a link, {commit} and {release} are filled in from
# the version the README states.
FFMPEG_VERSIONED = {
    "amf-headers": ("MIT", GITHUB + "GPUOpen-LibrariesAndSDKs/AMF/tree/v{release}"),
    "aom": ("BSD-2-Clause", "https://aomedia.googlesource.com/aom/+/{commit}"),
    "avisynth+": ("GPL-2.0-or-later", GITHUB + "AviSynth/AviSynthPlus/tree/{commit}"),
    "cairo": ("LGPL-2.1 or MPL-1.1", FREEDESKTOP + "cairo/cairo/-/tree/{commit}"),
    "curl": ("curl", GITHUB + "curl/curl/tree/{commit}"),
    "ffnvcodec": ("MIT", GITHUB + "FFmpeg/nv-codec-headers/tree/{commit}"),
    "freetype": ("FTL or GPL-2.0", FREEDESKTOP + "freetype/freetype/-/tree/{commit}"),
    "fribidi": ("LGPL-2.1-or-later", GITHUB + "fribidi/fribidi/tree/{release}"),
    "game-music-emu": ("LGPL-2.1-or-later", GITHUB + "libgme/game-music-emu/tree/{commit}"),
    "gsm": ("TU-Berlin", "https://www.quut.com/gsm/"),
    "harfbuzz": ("MIT", GITHUB + "harfbuzz/harfbuzz/tree/{commit}"),
    "lame": ("LGPL-2.0-or-later", SOURCEFORGE + "lame/files/lame/"),
    "libass": ("ISC", GITHUB + "libass/libass/tree/{commit}"),
    "libssh": ("LGPL-2.1", "https://git.libssh.org/projects/libssh.git/tag/?h=libssh-{release}"),
    "libvo-amrwbenc": ("Apache-2.0", GITHUB + "mstorsjo/vo-amrwbenc/tree/{commit}"),
    "libvpl": ("MIT", GITHUB + "intel/libvpl/tree/{commit}"),
    "libwebp": ("BSD-3-Clause", WEBM + "libwebp/+/{commit}"),
    "openal-soft": ("LGPL-2.0-or-later", GITHUB + "kcat/openal-soft/tree/{commit}"),
    "opencore-amr": ("Apache-2.0", SOURCEFORGE + "opencore-amr/files/opencore-amr/"),
    "openjpeg2": ("BSD-2-Clause", GITHUB + "uclouvain/openjpeg/tree/v{release}"),
    "openmpt": ("BSD-3-Clause", GITHUB + "OpenMPT/openmpt/tree/{commit}"),
    "opus": ("BSD-3-Clause", XIPH + "opus/tree/{commit}"),
    "rubberband": ("GPL-2.0-or-later", GITHUB + "breakfastquay/rubberband/tree/{commit}"),
    "SDL": ("Zlib", GITHUB + "libsdl-org/SDL/tree/{commit}"),
    "speex": ("BSD-3-Clause", XIPH + "speex/tree/{commit}"),
    "srt": ("MPL-2.0", GITHUB + "Haivision/srt/tree/{commit}"),
    "theora": ("BSD-3-Clause", XIPH + "theora/tree/{commit}"),
    "vaapi": ("MIT", GITHUB + "intel/libva/tree/{commit}"),
    "vapoursynth": ("LGPL-2.1-or-later", GITHUB + "vapoursynth/vapoursynth/tree/{commit}"),
    "vidstab": ("GPL-2.0-or-later", GITHUB + "georgmartius/vid.stab/tree/{commit}"),
    "vmaf": ("BSD-2-Clause-Patent", GITHUB + "Netflix/vmaf/tree/{commit}"),
    "vorbis": ("BSD-3-Clause", XIPH + "vorbis/tree/{commit}"),
    "vpx": ("BSD-3-Clause", WEBM + "libvpx/+/{commit}"),
    # Its version counts revisions; see X264.
    "x264": ("GPL-2.0-or-later", "https://code.videolan.org/videolan/x264/-/tree/{commit}"),
    "x265": ("GPL-2.0-or-later", GITHUB + "Multicorewareinc/x265/tree/{commit}"),
    "xvidcore": ("GPL-2.0-or-later", "https://labs.xvid.com/source/"),
    "zeromq": ("MPL-2.0", GITHUB + "zeromq/libzmq/tree/v{release}"),
    "zimg": ("WTFPL", GITHUB + "sekrit-twc/zimg/tree/{commit}"),
}
# Built in, but with no version in the README.
FFMPEG_UNVERSIONED = {
    "bzlib": ("bzip2-1.0.6", "https://sourceware.org/bzip2/"),
    "gmp": ("LGPL-3.0 or GPL-2.0", "https://gmplib.org/"),
    "gnutls": ("LGPL-2.1-or-later", "https://gitlab.com/gnutls/gnutls"),
    "iconv": ("LGPL-2.1-or-later", "https://www.gnu.org/software/libiconv/"),
    "libfontconfig": ("MIT", FREEDESKTOP + "fontconfig/fontconfig"),
    "libxml2": ("MIT", "https://gitlab.gnome.org/GNOME/libxml2"),
    "lzma": ("0BSD", GITHUB + "tukaani-project/xz"),
    "zlib": ("Zlib", GITHUB + "madler/zlib"),
}
# Other names the README's list of libraries uses for those above.
FFMPEG_ALIASES = {
    "amf": "amf-headers", "avisynth": "avisynth+", "cuda": "ffnvcodec", "cuda_llvm": "ffnvcodec",
    "cuvid": "ffnvcodec", "nvdec": "ffnvcodec", "nvenc": "ffnvcodec", "libaom": "aom",
    "libcurl": "curl", "libfreetype": "freetype", "libfribidi": "fribidi",
    "libgme": "game-music-emu", "libgsm": "gsm", "libharfbuzz": "harfbuzz", "libmfx": "libvpl",
    "libmp3lame": "lame", "libopencore_amrnb": "opencore-amr", "libopencore_amrwb": "opencore-amr",
    "libopenjpeg": "openjpeg2", "libopenmpt": "openmpt", "libopus": "opus",
    "librubberband": "rubberband", "libspeex": "speex", "libsrt": "srt", "libtheora": "theora",
    "libvidstab": "vidstab", "libvmaf": "vmaf", "libvo_amrwbenc": "libvo-amrwbenc",
    "libvorbis": "vorbis", "libvpx": "vpx", "libwebp": "libwebp", "libx264": "x264",
    "libx265": "x265", "libxvid": "xvidcore", "libzimg": "zimg", "libzmq": "zeromq",
    "openal": "openal-soft", "sdl2": "SDL",
}
# Parts of Windows.
FFMPEG_SYSTEM = {"mediafoundation", "d3d11va", "d3d12va", "dxva2"}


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


def ffmpeg_libraries(readme):
    """Credit rows for what is built into FFmpeg. Stops if one is not known."""
    lines = readme.splitlines()

    def section(title):
        start = next(i for i, line in enumerate(lines) if line.strip() == title) + 1
        while not lines[start].strip():
            start += 1
        end = start
        while end < len(lines) and lines[end].strip():
            end += 1
        return lines[start:end]

    versions = dict(line.split(maxsplit=1) for line in
                    section("release-essentials external libraries' versions:"))
    named = [name for title in ("External libraries:",
                                "External libraries providing hardware acceleration:")
             for line in section(title) for name in line.split()]

    known = FFMPEG_VERSIONED.keys() | FFMPEG_UNVERSIONED.keys()
    missing = [n for n in versions if n not in FFMPEG_VERSIONED]
    missing += [n for n in named
                if n not in FFMPEG_SYSTEM and FFMPEG_ALIASES.get(n, n) not in known]
    if missing:
        sys.exit(f"Add a source link to scripts/notices.py for: {', '.join(missing)}")

    rows = []
    for name, version in versions.items():
        license_name, link = FFMPEG_VERSIONED[name]
        version = version.strip()
        commit = re.search(r"-g([0-9a-f]{7,})$", version)
        if name == "x264":
            if version not in X264:
                sys.exit(f"Add the commit of x264 {version} to X264 in scripts/notices.py")
            commit = (None, X264[version])
        link = link.format(commit=commit[1] if commit else version,
                           release=re.sub(r"-\d+$", "", version))
        rows.append((name, version, license_name, link))
    for name in sorted({FFMPEG_ALIASES.get(n, n) for n in named} & FFMPEG_UNVERSIONED.keys()):
        license_name, link = FFMPEG_UNVERSIONED[name]
        rows.append((name, "not stated", license_name, link))
    return sorted(rows, key=lambda row: row[0].lower())


def tools():
    """The programs shipped beside the app. Returns their credit rows, and those
    of the libraries inside FFmpeg."""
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
    programs = [
        ("FFmpeg (gyan.dev essentials build)", ffmpeg, "GPL-3.0", ffmpeg_source),
        ("Deno", deno, "MIT", f"https://github.com/denoland/deno/tree/v{deno}"),
        ("Python", python_version, "PSF-2.0", f"https://www.python.org/downloads/release/python-{python_version.replace('.', '')}/"),
        ("Inno Setup (installer)", "6", "Inno Setup License", "https://github.com/jrsoftware/issrc"),
    ]
    return programs, ffmpeg_libraries(readme)


def table(rows):
    lines = ["| Project | Version | License | Source |", "| --- | --- | --- | --- |"]
    lines += [f"| {cell(n)} | {cell(v)} | {cell(l)} | <{s}> |" for n, v, l, s in rows]
    return "\n".join(lines)


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    (programs, libraries), packages, crates = tools(), python(), rust()
    text = f"""# Third-party projects

uiSpot is built from the work of these projects. Thank you to everyone who makes them.

This file is written by `scripts/notices.py`. In an installed copy, the license
texts are in the `licenses` folder next to `uiSpot.exe`.

## Source code and licenses of a built release

- uiSpot's own code is under the MIT License.
- The download engine combines that code with GPL-licensed Python libraries, so
  the built engine as a whole is distributed under the GPL, version 3.
- FFmpeg is a separate program under the GPL, version 3. It is built with the
  libraries listed under "Libraries inside FFmpeg", some of them GPL. The build,
  and its `README.txt` in `licenses/ffmpeg`, come from
  <https://www.gyan.dev/ffmpeg/builds/>.
- The installer carries Microsoft's WebView2 setup program, under Microsoft's
  license terms, and runs it only where WebView2 is missing.
- The source of each component is linked below, at the version shipped where one
  is known. Where a library's version is not stated, the link is to the project.
  These are the projects' own servers, not copies kept with uiSpot.

## Programs

{table(programs)}

## Libraries inside FFmpeg

As named by the build. Their own dependencies, which it does not name, are not
listed.

{table(libraries)}

## Python packages (download engine)

{table(packages)}

## Rust crates (app)

{table(crates)}
"""
    (ROOT / "THIRD_PARTY.md").write_text(text, encoding="utf-8", newline="\n")
    shutil.copy(ROOT / "THIRD_PARTY.md", OUT / "THIRD_PARTY.md")
    shutil.copy(ROOT / "LICENSE", OUT / "uiSpot-LICENSE.txt")
    print(f"Credited {len(programs)} programs, {len(libraries)} FFmpeg libraries, "
          f"{len(packages)} Python packages, {len(crates)} crates")


if __name__ == "__main__":
    main()
