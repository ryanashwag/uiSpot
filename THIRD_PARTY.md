# Third-party projects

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
  is known. Where a library's version is not stated, and for x264 and x265, whose
  exact commit is not available, the link is to the project. These are the projects' own
  servers, not copies kept with uiSpot.

## Programs

| Project | Version | License | Source |
| --- | --- | --- | --- |
| FFmpeg (gyan.dev essentials build) | 9.1-essentials_build-www.gyan.dev | GPL-3.0 | <https://github.com/FFmpeg/FFmpeg/commit/74e4393595> |
| Deno | 2.9.10 | MIT | <https://github.com/denoland/deno/tree/v2.9.10> |
| Python | 3.13.12 | PSF-2.0 | <https://www.python.org/downloads/release/python-31312/> |
| Inno Setup (installer) | 6 | Inno Setup License | <https://github.com/jrsoftware/issrc> |

## Libraries inside FFmpeg

As named by the build. Their own dependencies, which it does not name, are not
listed.

| Project | Version | License | Source |
| --- | --- | --- | --- |
| amf-headers | 1.5.3-1 | MIT | <https://github.com/GPUOpen-LibrariesAndSDKs/AMF/tree/v1.5.3> |
| aom | v3.15.3-196-ge0425ecc02 | BSD-2-Clause | <https://aomedia.googlesource.com/aom/+/e0425ecc02> |
| avisynth+ | v3.7.6-82-gb5ec8855 | GPL-2.0-or-later | <https://github.com/AviSynth/AviSynthPlus/tree/b5ec8855> |
| bzlib | not stated | bzip2-1.0.6 | <https://sourceware.org/bzip2/> |
| cairo | 1.18.6-9-g07adef44b | LGPL-2.1 or MPL-1.1 | <https://gitlab.freedesktop.org/cairo/cairo/-/tree/07adef44b> |
| curl | curl-8_23_0-379-g9637d6b844 | curl | <https://github.com/curl/curl/tree/9637d6b844> |
| ffnvcodec | n13.1.15.0-4-gf205307 | MIT | <https://github.com/FFmpeg/nv-codec-headers/tree/f205307> |
| freetype | VER-2-15-0-30-gdbb00e52 | FTL or GPL-2.0 | <https://gitlab.freedesktop.org/freetype/freetype/-/tree/dbb00e52> |
| fribidi | v1.0.18 | LGPL-2.1-or-later | <https://github.com/fribidi/fribidi/tree/v1.0.18> |
| game-music-emu | 0.6.3-250-g8238afd | LGPL-2.1-or-later | <https://github.com/libgme/game-music-emu/tree/8238afd> |
| gmp | not stated | LGPL-3.0 or GPL-2.0 | <https://gmplib.org/> |
| gnutls | not stated | LGPL-2.1-or-later | <https://gitlab.com/gnutls/gnutls> |
| gsm | 1.0.24-1 | TU-Berlin | <https://www.quut.com/gsm/> |
| harfbuzz | 15.1.0-143-g7621b1cf | MIT | <https://github.com/harfbuzz/harfbuzz/tree/7621b1cf> |
| iconv | not stated | LGPL-2.1-or-later | <https://www.gnu.org/software/libiconv/> |
| lame | 4.0-1 | LGPL-2.0-or-later | <https://sourceforge.net/projects/lame/files/lame/> |
| libass | 0.17.5-25-g21b5a54 | ISC | <https://github.com/libass/libass/tree/21b5a54> |
| libfontconfig | not stated | MIT | <https://gitlab.freedesktop.org/fontconfig/fontconfig> |
| libssh | 0.12.2-1 | LGPL-2.1 | <https://git.libssh.org/projects/libssh.git/tag/?h=libssh-0.12.2> |
| libvo-amrwbenc | v0.1.3-7-g884dd24 | Apache-2.0 | <https://github.com/mstorsjo/vo-amrwbenc/tree/884dd24> |
| libvpl | v2.17.0-2-g412c5cf | MIT | <https://github.com/intel/libvpl/tree/412c5cf> |
| libwebp | v1.6.0-398-g7c382bd | BSD-3-Clause | <https://chromium.googlesource.com/webm/libwebp/+/7c382bd> |
| libxml2 | not stated | MIT | <https://gitlab.gnome.org/GNOME/libxml2> |
| lzma | not stated | 0BSD | <https://github.com/tukaani-project/xz> |
| openal-soft | 255a0e2785 | LGPL-2.0-or-later | <https://github.com/kcat/openal-soft/tree/255a0e2785> |
| opencore-amr | 0.1.6-1 | Apache-2.0 | <https://sourceforge.net/projects/opencore-amr/files/opencore-amr/> |
| openjpeg2 | 2.5.4-2 | BSD-2-Clause | <https://github.com/uclouvain/openjpeg/tree/v2.5.4> |
| openmpt | libopenmpt-0.2.6774-beta20-11233-g8ec17a9c | BSD-3-Clause | <https://github.com/OpenMPT/openmpt/tree/8ec17a9c> |
| opus | v1.6.1-101-g0145a624 | BSD-3-Clause | <https://github.com/xiph/opus/tree/0145a624> |
| rubberband | v4.0.0-2-ge4296ac | GPL-2.0-or-later | <https://github.com/breakfastquay/rubberband/tree/e4296ac> |
| SDL | release-3.4.0-1837-gfda4ece27 | Zlib | <https://github.com/libsdl-org/SDL/tree/fda4ece27> |
| speex | Speex-1.2.1-58-g09b569d | BSD-3-Clause | <https://github.com/xiph/speex/tree/09b569d> |
| srt | v1.5.7-25-g80e0bc4 | MPL-2.0 | <https://github.com/Haivision/srt/tree/80e0bc4> |
| theora | v1.2.0alpha1-224-g28fd5ec | BSD-3-Clause | <https://github.com/xiph/theora/tree/28fd5ec> |
| vaapi | 2.11.0.pre1-281-gf052e984 | MIT | <https://github.com/intel/libva/tree/f052e984> |
| vapoursynth | R82-2-gdfe97e09 | LGPL-2.1-or-later | <https://github.com/vapoursynth/vapoursynth/tree/dfe97e09> |
| vidstab | v1.1.0-291-ge2445c4 | GPL-2.0-or-later | <https://github.com/georgmartius/vid.stab/tree/e2445c4> |
| vmaf | v3.2.1-71-ga6ed0f1 | BSD-2-Clause-Patent | <https://github.com/Netflix/vmaf/tree/a6ed0f1> |
| vorbis | v1.3.7-37-g1b75110b | BSD-3-Clause | <https://github.com/xiph/vorbis/tree/1b75110b> |
| vpx | v1.17.0-100-ge019cffb8 | BSD-3-Clause | <https://chromium.googlesource.com/webm/libvpx/+/e019cffb8> |
| x264 | 0.165.3223 | GPL-2.0-or-later | <https://code.videolan.org/videolan/x264> |
| x265 | 4.3-107-g0aa41217 | GPL-2.0-or-later | <https://bitbucket.org/multicoreware/x265_git> |
| xvidcore | 1.3.7-5 | GPL-2.0-or-later | <https://labs.xvid.com/source/> |
| zeromq | 4.3.5-5 | MPL-2.0 | <https://github.com/zeromq/libzmq/tree/v4.3.5> |
| zimg | release-3.0.6-253-g67e0603 | WTFPL | <https://github.com/sekrit-twc/zimg/tree/67e0603> |
| zlib | not stated | Zlib | <https://github.com/madler/zlib> |

## Python packages (download engine)

| Project | Version | License | Source |
| --- | --- | --- | --- |
| altgraph | 0.17.5 | MIT License | <https://pypi.org/project/altgraph/0.17.5/> |
| annotated-doc | 0.0.7 | MIT | <https://pypi.org/project/annotated-doc/0.0.7/> |
| annotated-types | 0.9.0 | MIT | <https://pypi.org/project/annotated-types/0.9.0/> |
| anyio | 4.16.0 | MIT | <https://pypi.org/project/anyio/4.16.0/> |
| beautifulsoup4 | 4.15.0 | MIT License | <https://pypi.org/project/beautifulsoup4/4.15.0/> |
| brotli | 1.2.1 | MIT | <https://pypi.org/project/brotli/1.2.1/> |
| certifi | 2026.11.20 | Mozilla Public License 2.0 (MPL 2.0) | <https://pypi.org/project/certifi/2026.11.20/> |
| cffi | 2.1.1 | MIT-0 | <https://pypi.org/project/cffi/2.1.1/> |
| charset-normalizer | 3.5.3 | MIT | <https://pypi.org/project/charset-normalizer/3.5.3/> |
| click | 8.5.1 | BSD-3-Clause | <https://pypi.org/project/click/8.5.1/> |
| colorama | 0.4.6 | BSD License | <https://pypi.org/project/colorama/0.4.6/> |
| curl_cffi | 0.15.0 | MIT | <https://pypi.org/project/curl_cffi/0.15.0/> |
| dacite | 1.9.3 | MIT License | <https://pypi.org/project/dacite/1.9.3/> |
| datastar-py | 1.0.3 | MIT | <https://pypi.org/project/datastar-py/1.0.3/> |
| Deprecated | 3.0.1 | MIT | <https://pypi.org/project/Deprecated/3.0.1/> |
| dnspython | 2.9.2 | ISC | <https://pypi.org/project/dnspython/2.9.2/> |
| fastapi | 0.169.1 | MIT | <https://pypi.org/project/fastapi/0.169.1/> |
| h11 | 0.16.0 | MIT License | <https://pypi.org/project/h11/0.16.0/> |
| idna | 3.22 | BSD-3-Clause | <https://pypi.org/project/idna/3.22/> |
| jaconv | 0.5.0 | MIT License | <https://pypi.org/project/jaconv/0.5.0/> |
| Jinja2 | 3.1.6 | BSD License | <https://pypi.org/project/Jinja2/3.1.6/> |
| markdown-it-py | 4.4.0 | MIT License | <https://pypi.org/project/markdown-it-py/4.4.0/> |
| MarkupSafe | 3.0.4 | BSD-3-Clause | <https://pypi.org/project/MarkupSafe/3.0.4/> |
| mdurl | 0.1.2 | MIT License | <https://pypi.org/project/mdurl/0.1.2/> |
| mutagen | 1.48.1 | GPL-2.0-or-later | <https://pypi.org/project/mutagen/1.48.1/> |
| opentelemetry-api | 1.46.2 | Apache-2.0 | <https://pypi.org/project/opentelemetry-api/1.46.2/> |
| packaging | 26.4 | Apache-2.0 OR BSD-2-Clause | <https://pypi.org/project/packaging/26.4/> |
| pefile | 2024.8.26 | MIT | <https://pypi.org/project/pefile/2024.8.26/> |
| pillow | 13.0.0 | MIT-CMU | <https://pypi.org/project/pillow/13.0.0/> |
| platformdirs | 4.16.0 | MIT | <https://pypi.org/project/platformdirs/4.16.0/> |
| pycparser | 3.12 | BSD-3-Clause | <https://pypi.org/project/pycparser/3.12/> |
| pycryptodomex | 3.24.2 | BSD License, Public Domain | <https://pypi.org/project/pycryptodomex/3.24.2/> |
| pydantic | 2.14.4 | MIT | <https://pypi.org/project/pydantic/2.14.4/> |
| pydantic_core | 2.50.5 | MIT | <https://pypi.org/project/pydantic_core/2.50.5/> |
| Pygments | 2.21.1 | BSD-2-Clause | <https://pypi.org/project/Pygments/2.21.1/> |
| pyinstaller | 6.22.3 | GNU General Public License v2 (GPLv2) | <https://pypi.org/project/pyinstaller/6.22.3/> |
| pyinstaller-hooks-contrib | 2026.11 | Apache Software License, GNU General Public License v2 (GPLv2) | <https://pypi.org/project/pyinstaller-hooks-contrib/2026.11/> |
| pykakasi | 2.3.0 | GNU General Public License v3 or later (GPLv3+) | <https://pypi.org/project/pykakasi/2.3.0/> |
| pymongo | 4.20.3 | Apache-2.0 | <https://pypi.org/project/pymongo/4.20.3/> |
| PyOTP | 2.12.5 | MIT | <https://pypi.org/project/PyOTP/2.12.5/> |
| python-dateutil | 4.0.0 | BSD-3-Clause | <https://pypi.org/project/python-dateutil/4.0.0/> |
| python-multipart | 0.0.37 | Apache-2.0 | <https://pypi.org/project/python-multipart/0.0.37/> |
| python-slugify | 8.0.4 | MIT License | <https://pypi.org/project/python-slugify/8.0.4/> |
| pywin32-ctypes | 0.2.3 | BSD-3-Clause | <https://pypi.org/project/pywin32-ctypes/0.2.3/> |
| RapidFuzz | 3.14.7 | MIT | <https://pypi.org/project/RapidFuzz/3.14.7/> |
| readerwriterlock | 1.0.10 | MIT License | <https://pypi.org/project/readerwriterlock/1.0.10/> |
| redis | 8.2.1 | MIT | <https://pypi.org/project/redis/8.2.1/> |
| requests | 2.34.2 | Apache Software License | <https://pypi.org/project/requests/2.34.2/> |
| rich | 13.9.4 | MIT License | <https://pypi.org/project/rich/13.9.4/> |
| setuptools | 84.2.1 | MIT | <https://pypi.org/project/setuptools/84.2.1/> |
| soundcloud-v2 | 1.7.0 | MIT License | <https://pypi.org/project/soundcloud-v2/1.7.0/> |
| soupsieve | 4.1.6 | MIT | <https://pypi.org/project/soupsieve/4.1.6/> |
| spotapi | 1.2.8 | see its license file | <https://pypi.org/project/spotapi/1.2.8/> |
| spotdl | 4.6.0 | MIT | <https://pypi.org/project/spotdl/4.6.0/> |
| spotipy | 2.26.1 | MIT | <https://pypi.org/project/spotipy/2.26.1/> |
| spotipyFree | 1.9.16 | see its license file | <https://pypi.org/project/spotipyFree/1.9.16/> |
| starlette | 1.11.2 | BSD-3-Clause | <https://pypi.org/project/starlette/1.11.2/> |
| syncedlyrics | 1.0.1 | MIT License | <https://pypi.org/project/syncedlyrics/1.0.1/> |
| text-unidecode | 1.3 | see its license file | <https://pypi.org/project/text-unidecode/1.3/> |
| typing-inspection | 0.4.5 | MIT | <https://pypi.org/project/typing-inspection/0.4.5/> |
| typing_extensions | 4.16.0 | PSF-2.0 | <https://pypi.org/project/typing_extensions/4.16.0/> |
| tzdata | 2026.6 | Apache-2.0 | <https://pypi.org/project/tzdata/2026.6/> |
| Unidecode | 1.4.0 | GNU General Public License v2 or later (GPLv2+) | <https://pypi.org/project/Unidecode/1.4.0/> |
| urllib3 | 2.8.1 | MIT | <https://pypi.org/project/urllib3/2.8.1/> |
| uvicorn | 0.23.2 | BSD-3-Clause | <https://pypi.org/project/uvicorn/0.23.2/> |
| validators | 0.36.0 | MIT License | <https://pypi.org/project/validators/0.36.0/> |
| websockets | 14.2 | BSD License | <https://pypi.org/project/websockets/14.2/> |
| wrapt | 2.5.2 | BSD-2-Clause | <https://pypi.org/project/wrapt/2.5.2/> |
| yt-dlp | 2026.12.12 | Unlicense | <https://pypi.org/project/yt-dlp/2026.12.12/> |
| yt-dlp-ejs | 0.9.0 | Unlicense AND MIT AND ISC | <https://pypi.org/project/yt-dlp-ejs/0.9.0/> |
| ytmusicapi | 1.12.5 | MIT | <https://pypi.org/project/ytmusicapi/1.12.5/> |

## Rust crates (app)

| Project | Version | License | Source |
| --- | --- | --- | --- |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | <https://github.com/oyvindln/adler2> |
| adler32furious | 0.1.2 | MIT OR Apache-2.0 | <https://github.com/srijs/adler32furious> |
| aho-corasick | 1.1.5 | Unlicense OR MIT | <https://github.com/BurntSushi/aho-corasick> |
| alloc-no-stdlib | 3.0.0 | BSD-3-Clause | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| alloc-stdlib | 0.3.0 | BSD-3-Clause | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| anyhow | 1.0.105 | MIT OR Apache-2.0 | <https://github.com/dtolnay/anyhow> |
| base64 | 0.23.1 | MIT OR Apache-2.0 | <https://github.com/marshallpierce/rust-base64> |
| bit-set | 0.11.1 | Apache-2.0 OR MIT | <https://github.com/contain-rs/bit-vec> |
| bit-vec | 0.10.2 | Apache-2.0 OR MIT | <https://github.com/contain-rs/bit-vec> |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | <https://github.com/bitflags/bitflags> |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/utils> |
| brotli | 9.1.6 | BSD-3-Clause AND MIT | <https://github.com/dropbox/rust-brotli> |
| brotli-decompressor | 6.4.2 | BSD-3-Clause/MIT | <https://github.com/dropbox/rust-brotli-decompressor> |
| byteorder | 1.5.1 | Unlicense OR MIT | <https://github.com/BurntSushi/byteorder> |
| bytes | 1.12.2 | MIT | <https://github.com/tokio-rs/bytes> |
| camino | 1.2.6 | MIT OR Apache-2.0 | <https://github.com/camino-rs/camino> |
| cargo-platform | 0.3.5 | MIT OR Apache-2.0 | <https://github.com/rust-lang/cargo> |
| cargo_metadata | 0.23.1 | MIT | <https://github.com/oli-obk/cargo_metadata> |
| cargo_toml | 1.0.1 | Apache-2.0 OR MIT | <https://gitlab.com/lib.rs/cargo_toml> |
| cc | 1.16.0 | MIT OR Apache-2.0 | <https://github.com/rust-lang/cc-rs> |
| cfb | 0.14.0 | MIT | <https://github.com/mdsteele/rust-cfb> |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | <https://github.com/rust-lang/cfg-if> |
| const-oid | 0.10.3 | Apache-2.0 OR MIT | <https://github.com/RustCrypto/formats> |
| cookie | 0.18.4 | MIT OR Apache-2.0 | <https://github.com/SergioBenitez/cookie-rs> |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/utils> |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 | <https://github.com/srijs/rust-crc32fast> |
| crossbeam-channel | 0.5.17 | MIT OR Apache-2.0 | <https://github.com/crossbeam-rs/crossbeam> |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 | <https://github.com/crossbeam-rs/crossbeam> |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/traits> |
| cssparser | 0.38.0 | MPL-2.0 | <https://github.com/servo/rust-cssparser> |
| cssparser-macros | 0.7.1 | MPL-2.0 | <https://github.com/servo/rust-cssparser> |
| ctor | 1.0.15 | Apache-2.0 OR MIT | <https://github.com/mmastrac/linktime> |
| darling | 0.24.1 | MIT | <https://github.com/TedDriggs/darling> |
| darling_core | 0.24.1 | MIT | <https://github.com/TedDriggs/darling> |
| darling_macro | 0.24.1 | MIT | <https://github.com/TedDriggs/darling> |
| deranged | 0.5.9 | MIT OR Apache-2.0 | <https://github.com/jhpratt/deranged> |
| derive_more | 2.1.1 | MIT | <https://github.com/JelteF/derive_more> |
| derive_more-impl | 2.1.1 | MIT | <https://github.com/JelteF/derive_more> |
| digest | 0.11.3 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/traits> |
| dirs | 6.0.0 | MIT OR Apache-2.0 | <https://github.com/soc/dirs-rs> |
| dirs | 7.0.0 | MIT OR Apache-2.0 | <https://codeberg.org/dirs/dirs-rs> |
| dirs-sys | 0.5.0 | MIT OR Apache-2.0 | <https://github.com/dirs-dev/dirs-sys-rs> |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 | <https://github.com/yaahc/displaydoc> |
| dom_query | 0.30.1 | MIT | <https://github.com/niklak/dom_query> |
| dpi | 0.1.2 | Apache-2.0 AND MIT | <https://github.com/rust-windowing/winit> |
| dtoa | 1.0.11 | MIT OR Apache-2.0 | <https://github.com/dtolnay/dtoa> |
| dtoa-short | 0.3.5 | MPL-2.0 | <https://github.com/upsuper/dtoa-short> |
| dunce | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | <https://gitlab.com/kornelski/dunce> |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 | <https://github.com/dtolnay/dyn-clone> |
| embed-resource | 3.0.12 | MIT | <https://github.com/nabijaczleweli/rust-embed-resource> |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | <https://github.com/indexmap-rs/equivalent> |
| erased-serde | 0.4.12 | MIT OR Apache-2.0 | <https://github.com/dtolnay/erased-serde> |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | <https://github.com/smol-rs/fastrand> |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 | <https://github.com/image-rs/fdeflate> |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | <https://github.com/rust-lang/cc-rs> |
| flate2 | 1.2.0 | MIT OR Apache-2.0 | <https://github.com/rust-lang/flate2-rs> |
| fnv | 1.0.7 | Apache-2.0 / MIT | <https://github.com/servo/rust-fnv> |
| foldhash | 0.2.0 | Zlib | <https://github.com/orlp/foldhash> |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 | <https://github.com/servo/rust-url> |
| getrandom | 0.3.4 | MIT OR Apache-2.0 | <https://github.com/rust-random/getrandom> |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | <https://github.com/rust-random/getrandom> |
| glob | 0.3.4 | MIT OR Apache-2.0 | <https://github.com/rust-lang/glob> |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | <https://github.com/rust-lang/hashbrown> |
| heck | 0.5.0 | MIT OR Apache-2.0 | <https://github.com/withoutboats/heck> |
| html5ever | 0.40.1 | MIT OR Apache-2.0 | <https://github.com/servo/html5ever> |
| http | 1.6.0 | MIT OR Apache-2.0 | <https://github.com/hyperium/http> |
| http-range | 0.1.8 | MIT | <https://github.com/bancek/rust-http-range.git> |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/hybrid-array> |
| ico | 0.6.0 | MIT | <https://github.com/mdsteele/rust-ico> |
| icu_collections | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_locale_core | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_normalizer | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_properties | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_properties_data | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| icu_provider | 2.4.0 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| ident_case | 1.0.1 | MIT/Apache-2.0 | <https://github.com/TedDriggs/ident_case> |
| idna | 1.1.0 | MIT OR Apache-2.0 | <https://github.com/servo/rust-url/> |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT | <https://github.com/hsivonen/idna_adapter> |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | <https://github.com/indexmap-rs/indexmap> |
| infer | 0.22.0 | MIT | <https://github.com/bojand/infer> |
| itoa | 1.0.19 | MIT OR Apache-2.0 | <https://github.com/dtolnay/itoa> |
| json-patch | 5.0.0 | MIT/Apache-2.0 | <https://github.com/idubrov/json-patch> |
| jsonptr | 0.8.2 | MIT OR Apache-2.0 | <https://github.com/chanced/jsonptr> |
| keyboard-types | 0.8.3 | MIT OR Apache-2.0 | <https://github.com/rust-windowing/keyboard-types> |
| libc | 0.2.192 | MIT OR Apache-2.0 | <https://github.com/rust-lang/libc> |
| litemap | 0.8.3 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| log | 0.4.35 | MIT OR Apache-2.0 | <https://github.com/rust-lang/log> |
| markup5ever | 0.40.0 | MIT OR Apache-2.0 | <https://github.com/servo/html5ever> |
| memchr | 2.8.4 | Unlicense OR MIT | <https://github.com/BurntSushi/memchr> |
| mime | 0.3.18 | MIT OR Apache-2.0 | <https://github.com/hyperium/mime> |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| mio | 1.2.6 | MIT | <https://github.com/tokio-rs/mio> |
| muda | 0.22.3 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/muda> |
| new_debug_unreachable | 1.0.6 | MIT | <https://github.com/mbrubeck/rust-debug-unreachable> |
| normpath | 1.5.2 | MIT OR Apache-2.0 | <https://github.com/dylni/normpath> |
| num-conv | 0.2.2 | MIT OR Apache-2.0 | <https://github.com/jhpratt/num-conv> |
| opener | 0.8.5 | MIT OR Apache-2.0 | <https://github.com/Seeker14491/opener> |
| option-ext | 0.2.0 | MPL-2.0 | <https://github.com/soc/option-ext.git> |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | <https://github.com/servo/rust-url/> |
| phf | 0.14.0 | MIT | <https://github.com/rust-phf/rust-phf> |
| phf_codegen | 0.14.0 | MIT | <https://github.com/rust-phf/rust-phf> |
| phf_generator | 0.14.0 | MIT | <https://github.com/rust-phf/rust-phf> |
| phf_macros | 0.14.0 | MIT | <https://github.com/rust-phf/rust-phf> |
| phf_shared | 0.14.0 | MIT | <https://github.com/rust-phf/rust-phf> |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | <https://github.com/taiki-e/pin-project-lite> |
| plist | 1.11.1 | MIT | <https://github.com/ebarnard/rust-plist/> |
| png | 0.18.1 | MIT OR Apache-2.0 | <https://github.com/image-rs/image-png> |
| potential_utf | 0.1.6 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 | <https://github.com/jhpratt/powerfmt> |
| precomputed-hash | 0.1.1 | MIT | <https://github.com/emilio/precomputed-hash> |
| proc-macro2 | 1.0.113 | MIT OR Apache-2.0 | <https://github.com/dtolnay/proc-macro2> |
| quick-xml | 0.43.0 | MIT | <https://github.com/tafia/quick-xml> |
| quote | 1.0.47 | MIT OR Apache-2.0 | <https://github.com/dtolnay/quote> |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib | <https://github.com/rust-windowing/raw-window-handle> |
| regex | 1.13.2 | MIT OR Apache-2.0 | <https://github.com/rust-lang/regex> |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 | <https://github.com/rust-lang/regex> |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 | <https://github.com/rust-lang/regex> |
| rfd | 0.15.4 | MIT | <https://github.com/PolyMeilex/rfd> |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT | <https://github.com/rust-lang/rustc-hash> |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | <https://github.com/djc/rustc-version-rs> |
| same-file | 1.0.6 | Unlicense/MIT | <https://github.com/BurntSushi/same-file> |
| schemars | 0.8.22 | MIT | <https://github.com/GREsau/schemars> |
| schemars_derive | 0.8.22 | MIT | <https://github.com/GREsau/schemars> |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | <https://github.com/bluss/scopeguard> |
| selectors | 0.41.0 | MPL-2.0 | <https://github.com/servo/stylo> |
| semver | 1.0.28 | MIT OR Apache-2.0 | <https://github.com/dtolnay/semver> |
| serde | 1.0.230 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde-untagged | 0.1.9 | MIT OR Apache-2.0 | <https://github.com/dtolnay/serde-untagged> |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_derive_internals | 0.29.1 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | <https://github.com/serde-rs/json> |
| serde_repr | 0.1.21 | MIT OR Apache-2.0 | <https://github.com/dtolnay/serde-repr> |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| serde_with | 3.25.0 | MIT OR Apache-2.0 | <https://github.com/jonasbb/serde_with/> |
| serde_with_macros | 3.25.0 | MIT OR Apache-2.0 | <https://github.com/jonasbb/serde_with/> |
| serialize-to-javascript | 0.1.2 | MIT OR Apache-2.0 | <https://github.com/chippers/serialize-to-javascript> |
| serialize-to-javascript-impl | 0.1.2 | MIT OR Apache-2.0 | <https://github.com/chippers/serialize-to-javascript> |
| servo_arc | 0.5.0 | MIT OR Apache-2.0 | <https://github.com/servo/stylo> |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/hashes> |
| shlex | 2.0.1 | MIT OR Apache-2.0 | <https://github.com/comex/rust-shlex> |
| simd-adler32 | 0.3.10 | MIT | <https://github.com/mcountryman/simd-adler32> |
| siphasher | 1.0.6 | MIT OR Apache-2.0 | <https://github.com/jedisct1/rust-siphash> |
| sirocco | 0.4.3 | MIT OR Apache-2.0 | <https://github.com/srijs/sirocco> |
| smallvec | 1.16.7 | MIT OR Apache-2.0 | <https://github.com/smallvec/smallvec> |
| socket2 | 0.6.7 | MIT OR Apache-2.0 | <https://github.com/rust-lang/socket2> |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | <https://github.com/storyyeller/stable_deref_trait> |
| static_vcruntime | 3.0.0 | MIT OR Apache-2.0 OR Zlib | <https://github.com/ChrisDenton/static_vcruntime> |
| string_cache | 0.11.0 | MIT OR Apache-2.0 | <https://github.com/servo/string-cache> |
| string_cache_codegen | 0.11.2 | MIT OR Apache-2.0 | <https://github.com/servo/string-cache> |
| strsim | 0.11.1 | MIT | <https://github.com/rapidfuzz/strsim-rs> |
| syn | 2.0.119 | MIT OR Apache-2.0 | <https://github.com/dtolnay/syn> |
| syn | 3.0.12 | MIT OR Apache-2.0 | <https://github.com/dtolnay/syn> |
| synstructure | 0.14.0 | MIT | <https://github.com/mystor/synstructure> |
| tao | 0.38.0 | Apache-2.0 | <https://github.com/tauri-apps/tao> |
| tauri | 2.13.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-build | 2.8.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-codegen | 2.8.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-macros | 2.8.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-runtime | 2.13.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-runtime-wry | 2.14.0 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-utils | 2.11.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri> |
| tauri-winres | 0.3.7 | MIT | <https://github.com/tauri-apps/winres> |
| tendril | 0.5.1 | MIT OR Apache-2.0 | <https://github.com/servo/html5ever> |
| thiserror | 2.0.27 | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| thiserror-impl | 2.0.27 | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| time | 0.3.55 | MIT OR Apache-2.0 | <https://github.com/time-rs/time> |
| time-core | 0.1.9 | MIT OR Apache-2.0 | <https://github.com/time-rs/time> |
| time-macros | 0.2.32 | MIT OR Apache-2.0 | <https://github.com/time-rs/time> |
| tinystr | 0.8.5 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| tokio | 1.55.1 | MIT | <https://github.com/tokio-rs/tokio> |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| tray-icon | 0.27.0 | MIT OR Apache-2.0 | <https://github.com/tauri-apps/tray-icon> |
| typeid | 1.0.3 | MIT OR Apache-2.0 | <https://github.com/dtolnay/typeid> |
| typenum | 1.20.1 | MIT OR Apache-2.0 | <https://github.com/paholg/typenum> |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | <https://github.com/dtolnay/unicode-ident> |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 | <https://github.com/unicode-rs/unicode-segmentation> |
| url | 2.5.9 | MIT OR Apache-2.0 | <https://github.com/servo/rust-url> |
| urlpattern | 0.6.0 | MIT | <https://github.com/denoland/rust-urlpattern> |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT | <https://github.com/hsivonen/utf8_iter> |
| utf_types | 1.0.0 | Apache-2.0 OR MIT | <https://github.com/hsivonen/utf_types> |
| uuid | 1.30.0 | Apache-2.0 OR MIT | <https://github.com/uuid-rs/uuid> |
| version_check | 0.9.5 | MIT/Apache-2.0 | <https://github.com/SergioBenitez/version_check> |
| vswhom | 0.1.0 | MIT | <https://github.com/nabijaczleweli/vswhom.rs> |
| vswhom-sys | 0.1.3 | MIT | <https://github.com/nabijaczleweli/vswhom-sys.rs> |
| walkdir | 2.5.1 | Unlicense/MIT | <https://github.com/BurntSushi/walkdir> |
| web-time | 1.1.0 | MIT OR Apache-2.0 | <https://github.com/daxpedda/web-time> |
| web_atoms | 0.3.0 | MIT OR Apache-2.0 | <https://github.com/servo/html5ever> |
| webview2-com | 0.39.1 | MIT | <https://github.com/wravery/webview2-rs> |
| webview2-com-macros | 0.8.1 | MIT | <https://github.com/wravery/webview2-rs> |
| webview2-com-sys | 0.39.1 | MIT | <https://github.com/wravery/webview2-rs> |
| winapi-util | 0.1.11 | Unlicense OR MIT | <https://github.com/BurntSushi/winapi-util> |
| window-vibrancy | 0.8.1 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/tauri-plugin-vibrancy> |
| windows | 0.62.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-core | 0.62.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-future | 0.3.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-link | 0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-result | 0.4.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-version | 0.1.7 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| winnow | 1.0.5 | MIT | <https://github.com/winnow-rs/winnow> |
| winreg | 0.56.0 | MIT | <https://github.com/gentoo90/winreg-rs> |
| writeable | 0.6.4 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| wry | 0.58.2 | Apache-2.0 OR MIT | <https://github.com/tauri-apps/wry> |
| yoke | 0.8.4 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| yoke-derive | 0.8.4 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerofrom | 0.1.8 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerofrom-derive | 0.1.8 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerotrie | 0.2.5 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerovec | 0.11.9 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerovec-derive | 0.11.7 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zlib-rs | 0.6.10 | Zlib | <https://github.com/trifectatechfoundation/zlib-rs> |
| zmij | 1.0.23 | MIT | <https://github.com/dtolnay/zmij> |
