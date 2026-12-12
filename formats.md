# Formats

view opens **432 formats** (834 extensions, 47 file names) in 19 families. A file is named by its content first — its signature, then its text — and by its name last, so a wrong extension still opens as what the file is.

This file is generated from `doc/src/registry.rs`: after a change there, `VIEW_WRITE_FORMATS=1 cargo test -p view-doc formats_md` rewrites it.

## Text, code and prose (104)

As text. Markdown and HTML are rendered; RTF is read as its plain text; a PostScript or EPS first page is drawn by Ghostscript when it is installed; an email names its sender, subject and date.

| format | extensions |
|---|---|
| Plain text | `.txt` `.text` `.log` `.nfo` `.me` `.man` `.readme` `.out` `.err` `.lst` `.1` `.2` `.3` `.4` `.5` `.6` `.7` `.8` `.9` |
| Markdown | `.md` `.markdown` `.mdown` `.mkdn` `.mkd` `.mdx` |
| reStructuredText | `.rst` |
| AsciiDoc | `.adoc` `.asciidoc` |
| Org mode | `.org` |
| TeX / LaTeX | `.tex` `.latex` `.ltx` `.bib` |
| Rich Text | `.rtf` |
| PostScript / EPS | `.ps` `.eps` `.ai` |
| STEP model | `.step` `.stp` |
| IGES model | `.iges` `.igs` |
| Email message | `.eml` `.mbox` |
| HTML | `.html` `.htm` `.xhtml` `.shtml` `.mht` `.mhtml` |
| CSS | `.css` |
| Sass / SCSS | `.scss` `.sass` |
| Less | `.less` |
| JavaScript | `.js` `.mjs` `.cjs` |
| TypeScript | `.ts` `.mts` `.cts` |
| JSX | `.jsx` |
| TSX | `.tsx` |
| C source | `.c` `.h` |
| C++ source | `.cpp` `.cxx` `.cc` `.hpp` `.hxx` `.hh` |
| Rust source | `.rs` |
| Go source | `.go` |
| Python source | `.py` `.pyw` `.pyi` |
| Ruby source | `.rb` `.rake` `.gemspec` |
| PHP source | `.php` `.phtml` |
| Java source | `.java` |
| Kotlin source | `.kt` `.kts` |
| Swift source | `.swift` |
| C# source | `.cs` |
| F# source | `.fs` `.fsx` `.fsi` |
| SQL | `.sql` |
| Shell script | `.sh` `.bash` `.zsh` `.fish` `.ksh` `.csh` `.command` |
| PowerShell | `.ps1` `.psm1` `.psd1` |
| Batch file | `.bat` `.cmd` |
| Lua source | `.lua` |
| Perl source | `.pl` `.pm` |
| Vim script | `.vim` |
| Assembly | `.asm` `.s` `.nasm` |
| Makefile | `.mk` `.make` `.mak` |
| CMake | `.cmake` |
| Gradle | `.gradle` |
| Protocol Buffers | `.proto` |
| GraphQL | `.graphql` `.gql` |
| R source | `.r` `.rmd` |
| Objective-C | `.m` `.mm` |
| Visual Basic | `.vb` `.vbs` `.bas` `.cls` |
| Pascal | `.pas` `.pp` |
| Erlang | `.erl` `.hrl` |
| Elixir | `.ex` `.exs` |
| Haskell | `.hs` `.lhs` |
| OCaml | `.ml` `.mli` |
| Clojure | `.clj` `.cljs` `.cljc` `.edn` |
| Scala | `.scala` `.sc` |
| Terraform / HCL | `.tf` `.tfvars` `.hcl` |
| Nix | `.nix` |
| Zig | `.zig` |
| Dart | `.dart` |
| D | `.d` |
| AWK | `.awk` |
| Tcl | `.tcl` |
| COBOL | `.cob` `.cbl` `.cpy` |
| Ada | `.adb` `.ads` |
| Vala | `.vala` `.vapi` |
| Prolog | `.prolog` `.pro` |
| GLSL shader | `.glsl` `.vert` `.frag` `.comp` `.geom` |
| WGSL shader | `.wgsl` |
| HLSL shader | `.hlsl` `.fx` `.fxh` |
| Solidity | `.sol` |
| Nim | `.nim` |
| Crystal | `.cr` |
| Haxe | `.hx` |
| Processing | `.pde` |
| QML | `.qml` |
| WebAssembly text | `.wat` |
| HTTP message | `.http` `.rest` |
| To-do list | `.todo` |
| Dockerfile | `.dockerfile` `.containerfile` |
| Julia | `.jl` |
| Groovy | `.groovy` `.gvy` |
| Lisp | `.lisp` `.lsp` `.cl` `.el` |
| Scheme / Racket | `.scm` `.ss` `.rkt` |
| Fortran | `.f` `.for` `.f90` `.f95` `.f03` `.f08` |
| Verilog / SystemVerilog | `.v` `.vh` `.sv` `.svh` |
| VHDL | `.vhdl` |
| Elm | `.elm` |
| Svelte component | `.svelte` |
| Vue component | `.vue` |
| Astro component | `.astro` |
| Template | `.j2` `.jinja` `.jinja2` `.hbs` `.handlebars` `.mustache` `.ejs` `.erb` `.twig` `.liquid` `.njk` `.pug` `.haml` |
| Starlark / Bazel | `.bzl` `.bazel` `.star` |
| Justfile | `.just` |
| Ninja build | `.ninja` |
| GDScript | `.gd` |
| Raku | `.raku` `.rakumod` `.p6` |
| PureScript | `.purs` |
| Lean | `.lean` |
| Thrift | `.thrift` |
| G-code | `.gcode` `.gco` `.ngc` |
| OpenSCAD | `.scad` |
| gettext translation | `.po` `.pot` |
| AutoHotkey | `.ahk` |
| AppleScript | `.applescript` |
| Installer script | `.nsi` `.nsh` `.iss` |

## Structured data (11)

As a tree, keys in the file's own order. JSON5, JSONC and Hjson parse like JSON; a Jupyter notebook reads as its page (markdown, code, outputs).

| format | extensions |
|---|---|
| JSON | `.json` `.gltf` `.webmanifest` `.jsonld` `.har` `.map` `.topojson` `.tfstate` `.avsc` `.code-workspace` |
| JSON lines | `.jsonl` `.ndjson` |
| GeoJSON | `.geojson` |
| XML | `.xml` `.xsd` `.xsl` `.xslt` `.rss` `.atom` `.plist` `.kml` `.gpx` `.fb2` `.xspf` `.xaml` `.csproj` `.vbproj` `.fsproj` `.vcxproj` `.props` `.targets` `.nuspec` `.resx` `.xlf` `.xliff` `.opml` `.dae` `.x3d` `.wsdl` `.musicxml` `.drawio` `.ui` `.qrc` `.pom` `.iml` `.storyboard` `.xib` `.glade` `.tmx` `.rdf` `.owl` `.urdf` `.ncx` `.opf` `.smil` `.ttml` `.dfxp` `.xmp` `.mpd` `.wxs` `.fodt` `.fods` `.fodp` |
| TOML | `.toml` |
| YAML | `.yaml` `.yml` |
| INI / config | `.ini` `.cfg` `.conf` `.cnf` `.properties` `.reg` `.pls` `.desktop` `.service` `.timer` `.socket` `.inf` `.url` `.ovpn` |
| Environment file | `.env` |
| Jupyter notebook | `.ipynb` |
| HJSON | `.hjson` |
| JSON5 | `.json5` `.jsonc` |

## Tables (3)

As a table: real quoting, the delimiter the rows agree on (`,` `;` tab `|`), a header row when there is one.

| format | extensions |
|---|---|
| CSV table | `.csv` |
| TSV table | `.tsv` `.tab` |
| Delimited table | `.psv` `.ssv` `.dsv` |

## Pictures (20)

As the picture. PNG, JPEG, GIF, WebP, BMP, ICO, SVG and AVIF are drawn by the window itself; TIFF, TGA, DDS, Netpbm, OpenEXR, Radiance HDR, QOI, Photoshop (its composite) and Apple icons are decoded first. HEIC, JPEG XL and GIMP files say their size, not their pixels. A photo also says what its camera wrote (Exif); an animation counts its frames.

| format | extensions |
|---|---|
| PNG image | `.png` `.apng` |
| JPEG image | `.jpg` `.jpeg` `.jpe` `.jfif` |
| GIF image | `.gif` |
| WebP image | `.webp` |
| Bitmap | `.bmp` `.dib` |
| Icon | `.ico` `.cur` |
| TIFF image | `.tif` `.tiff` |
| SVG vector image | `.svg` `.svgz` |
| AVIF image | `.avif` |
| HEIC image | `.heic` `.heif` |
| JPEG XL image | `.jxl` |
| Photoshop document | `.psd` |
| GIMP image | `.xcf` |
| DirectDraw surface | `.dds` |
| Targa image | `.tga` `.targa` |
| QOI image | `.qoi` |
| Netpbm image | `.pnm` `.pbm` `.pgm` `.ppm` |
| OpenEXR image | `.exr` |
| Radiance HDR | `.hdr` |
| Apple icon | `.icns` |

## Drawings and 3D models (6)

DXF is drawn from its 2D entities; STL, OBJ, PLY and 3DS meshes as a wireframe. DWG is named by its version.

| format | extensions |
|---|---|
| DXF drawing | `.dxf` |
| DWG drawing | `.dwg` |
| STL model | `.stl` |
| Wavefront model | `.obj` |
| 3D Studio model | `.3ds` |
| PLY model | `.ply` |

## Sound and video (154)

In a player, with duration, size, codecs, frame rate, tracks, chapters and tags read from the file's own header. What the window's engine cannot play — a container or a codec (HEVC, MPEG-2, AC-3…), a tracker module, a chiptune — is converted once with ffmpeg when it is installed; without it the file's own facts stand, and its samples or streams are listed. A MIDI file shows its tracks and instruments; a playlist or a CUE sheet its entries; a score, a sound bank or a project its parts.

| format | extensions |
|---|---|
| CUE sheet | `.cue` |
| Playlist | `.m3u` `.m3u8` |
| MP3 audio | `.mp3` |
| WAV audio | `.wav` `.wave` `.bwf` |
| Ogg media | `.ogg` `.oga` `.ogv` `.ogx` |
| Opus audio | `.opus` |
| FLAC audio | `.flac` |
| M4A audio | `.m4a` `.m4b` `.m4r` |
| AAC audio | `.aac` |
| MP4 video | `.mp4` |
| WebM video | `.webm` `.weba` |
| Matroska video | `.mkv` `.mka` |
| QuickTime movie | `.mov` `.qt` |
| AVI video | `.avi` `.divx` |
| Windows Media video | `.wmv` `.wma` `.asf` |
| Flash video | `.flv` |
| 3GPP video | `.3gp` |
| MPEG video | `.mpeg` `.mpg` `.mpe` `.vob` `.m2p` |
| AIFF audio | `.aiff` `.aif` |
| MIDI | `.mid` `.midi` `.kar` |
| AMR audio | `.amr` |
| MPEG transport stream | `.m2ts` `.m2t` `.trp` `.tp` |
| RealMedia | `.rm` `.rmvb` `.ra` |
| MXF video | `.mxf` |
| Dolby Digital audio | `.ac3` |
| WavPack audio | `.wv` |
| Monkey's Audio | `.ape` |
| Musepack audio | `.mpc` |
| True Audio | `.tta` |
| Sun audio | `.au` `.snd` |
| Core Audio | `.caf` |
| ProTracker module | `.mod` |
| AIFF-C audio | `.aifc` |
| DSD stream file | `.dsf` |
| Creative Voice audio | `.voc` |
| Sony Wave64 audio | `.w64` |
| RF64 audio | `.rf64` |
| Amiga 8SVX audio | `.8svx` `.16sv` `.svx` |
| GSM 06.10 audio | `.gsm` |
| Speex audio | `.spx` |
| DTS audio | `.dts` |
| Dolby TrueHD audio | `.thd` `.truehd` |
| Meridian Lossless audio | `.mlp` |
| Dolby Digital Plus audio | `.eac3` `.ec3` |
| AAC audio (LATM) | `.latm` `.loas` |
| AMR-WB audio | `.awb` |
| CRI ADX audio | `.adx` |
| Nintendo BRSTM audio | `.brstm` |
| NIST SPHERE audio | `.sph` |
| AVR audio | `.avr` |
| PlayStation VAG audio | `.vag` |
| MPEG audio layer II | `.mp2` `.mpa` `.m2a` |
| SoundFont bank | `.sf2` `.sf3` |
| SFZ instrument | `.sfz` |
| RIFF MIDI | `.rmi` |
| CD audio track stub | `.cda` |
| 3GPP2 video | `.3g2` |
| iTunes video | `.m4v` |
| Flash MP4 video | `.f4v` |
| Ogg media video | `.ogm` |
| H.264 video stream | `.h264` `.264` `.avc` |
| HEVC video stream | `.h265` `.265` `.hevc` |
| AV1 video stream | `.obu` |
| MPEG video stream | `.m2v` `.m1v` `.mpv` |
| Dirac video stream | `.drc` |
| NUT video | `.nut` |
| IVF video | `.ivf` |
| YUV4MPEG video | `.y4m` |
| DV video | `.dv` `.dif` |
| GXF video | `.gxf` |
| Bink video | `.bik` `.bk2` |
| Smacker video | `.smk` |
| RoQ video | `.roq` |
| FLIC animation | `.fli` `.flc` |
| FastTracker 2 module | `.xm` |
| Scream Tracker 3 module | `.s3m` |
| Impulse Tracker module | `.it` |
| OpenMPT module | `.mptm` |
| MultiTracker module | `.mtm` |
| Composer 669 module | `.669` |
| OctaMED module | `.med` `.mmd0` `.mmd1` `.mmd2` `.mmd3` |
| Scream Tracker 2 module | `.stm` |
| UltraTracker module | `.ult` |
| Oktalyzer module | `.okt` |
| DSMI or ASYLUM module | `.amf` |
| DSIK module | `.dsm` |
| Farandole module | `.far` |
| Protracker Studio module | `.psm` |
| Unreal music package | `.umx` |
| PolyTracker module | `.ptm` |
| General Digital Music module | `.gdm` |
| DigiBooster Pro module | `.dbm` |
| X-Tracker module | `.dmf` |
| DigiTrakker module | `.mdl` |
| MadTracker 2 module | `.mt2` |
| Commodore 64 SID tune | `.sid` `.psid` `.rsid` |
| NES sound file | `.nsf` |
| Extended NES sound file | `.nsfe` |
| SNES SPC700 sound file | by its content |
| Game Boy sound file | `.gbs` |
| Video Game Music log | `.vgm` |
| Video Game Music log (gzipped) | `.vgz` |
| ZX Spectrum AY tune | `.ay` |
| Atari SAP tune | `.sap` |
| PC Engine HES tune | `.hes` |
| MSX KSS tune | `.kss` |
| Genesis YM2612 log | `.gym` |
| Atari ST SNDH tune | `.sndh` |
| S98 sound log | `.s98` |
| PlayStation sound file (PSF) | `.minipsf` |
| PlayStation 2 sound file (PSF2) | `.psf2` `.minipsf2` |
| Sega Saturn sound file (SSF) | `.ssf` `.minissf` |
| Sega Dreamcast sound file (DSF) | `.minidsf` |
| Nintendo 64 sound file (USF) | `.miniusf` |
| Game Boy Advance sound file (GSF) | `.gsf` `.minigsf` |
| Super Nintendo sound file (SNSF) | `.snsf` `.minisnsf` |
| Nintendo DS sound file (2SF) | `.2sf` `.mini2sf` |
| Nintendo DS sound file (NCSF) | `.ncsf` `.minincsf` |
| Capcom QSound file (QSF) | `.qsf` `.miniqsf` |
| PLS playlist | by its content |
| XSPF playlist | by its content |
| JSPF playlist | `.jspf` |
| ASX playlist | `.asx` `.wax` `.wvx` |
| Windows Media playlist | `.wpl` `.zpl` |
| Winamp playlist | `.b4s` |
| SMIL presentation | by its content |
| RealAudio metafile | `.ram` |
| PotPlayer playlist | `.dpl` |
| Media Player Classic playlist | `.mpcpl` |
| AIMP playlist | `.aimppl4` |
| MusicXML score | by its content |
| Compressed MusicXML score | `.mxl` |
| MuseScore score | `.mscx` |
| MuseScore score (compressed) | `.mscz` |
| Guitar Pro tab | `.gp3` `.gp4` `.gp5` |
| Guitar Pro 7 tab | `.gp` |
| Power Tab document | `.ptb` |
| Finale document | `.musx` |
| NoteWorthy Composer score | `.nwctxt` |
| Ableton Live set | `.als` |
| FL Studio project | `.flp` |
| REAPER project | `.rpp` |
| Audacity project | `.aup` |
| Audacity 3 project | `.aup3` |
| LMMS project | `.mmp` |
| LMMS project (compressed) | `.mmpz` |
| Hydrogen song | `.h2song` |
| Rosegarden composition | `.rg` |
| Ardour session | `.ardour` |
| MLT video project | `.mlt` `.kdenlive` |
| Final Cut Pro XML | `.fcpxml` |
| Edit decision list | `.edl` |
| Premiere Pro project | `.prproj` |
| OpenShot project | `.osp` |

## Archives and packages (29)

As a list of members with sizes and methods, and the member that explains a package (a manifest, a control file). ZIP, TAR, cpio, ar, deb, RPM, ISO 9660 and the gzip, xz, lzma, bzip2, zstd, LZ4 and compress streams are read here; 7z, RAR, CAB, ARJ and LHA through the 7-Zip tool when it is installed.

| format | extensions |
|---|---|
| ZIP archive | `.zip` `.zipx` `.cbz` `.kmz` `.appx` `.msix` `.egg` `.sb3` `.pk3` `.usdz` `.npz` `.oxt` |
| TAR archive | `.tar` `.cbt` `.ova` `.gem` |
| gzip archive | `.gz` `.tgz` `.unitypackage` `.crate` `.emz` |
| bzip2 archive | `.bz2` `.tbz2` `.tbz` |
| XZ archive | `.xz` `.txz` `.lzma` |
| Zstandard archive | `.zst` `.tzst` |
| 7-Zip archive | `.7z` `.cb7` |
| RAR archive | `.rar` `.cbr` |
| Cabinet archive | `.cab` |
| Debian package | `.deb` `.udeb` |
| RPM package | `.rpm` |
| Disc image | `.iso` |
| Java archive | `.jar` `.war` `.ear` |
| Android package | `.apk` `.aab` `.aar` |
| Browser extension | `.crx` `.xpi` |
| LZ4 archive | `.lz4` |
| cpio archive | `.cpio` |
| ar archive | `.a` `.lib` |
| Brotli stream | `.br` |
| compress archive | `.z` `.taz` |
| Python wheel | `.whl` |
| NuGet package | `.nupkg` |
| VS Code extension | `.vsix` |
| iOS app | `.ipa` |
| XPS document | `.xps` `.oxps` |
| 3MF model | `.3mf` |
| DWF drawing | `.dwf` |
| ARJ archive | `.arj` |
| LHA archive | `.lzh` `.lha` |

## Office documents and books (13)

Word, OpenDocument and Pages text as text; spreadsheets as a table; decks and EPUB as pages.

| format | extensions |
|---|---|
| Word document | `.docx` `.docm` `.dotx` `.dotm` |
| Excel workbook | `.xlsx` `.xlsm` `.xltx` `.xltm` |
| PowerPoint deck | `.pptx` `.pptm` `.potx` `.potm` `.ppsx` `.ppsm` |
| Word 97 document | `.doc` `.dot` |
| Excel 97 workbook | `.xls` `.xlt` |
| PowerPoint 97 deck | `.ppt` `.pps` |
| OpenDocument text | `.odt` `.ott` |
| OpenDocument sheet | `.ods` `.ots` |
| OpenDocument deck | `.odp` `.otp` |
| EPUB book | `.epub` |
| Pages document | `.pages` |
| Numbers sheet | `.numbers` |
| Keynote deck | `.key` |

## Fonts (6)

A sample drawn in the font itself (TTF, OTF, WOFF, WOFF2, collections), with its names, style, glyph count and tables. PostScript Type 1 fonts show their header.

| format | extensions |
|---|---|
| TrueType font | `.ttf` |
| OpenType font | `.otf` |
| WOFF font | `.woff` |
| WOFF2 font | `.woff2` |
| TrueType collection | `.ttc` `.otc` |
| PostScript font | `.pfb` `.pfa` `.pfm` |

## Certificates and keys (10)

Field by field: a certificate's subject, issuer, validity, key, names and SHA-256 fingerprint; a request; a revocation list; PKCS#7 and PKCS#12 bundles; PGP packets; SSH public keys with their fingerprint. A private key says its kind and whether a passphrase locks it — never its material.

| format | extensions |
|---|---|
| PEM file | `.pem` |
| X.509 certificate | `.crt` `.cer` |
| DER certificate | `.der` |
| PKCS#12 bundle | `.p12` `.pfx` |
| PEM key | by its content |
| Certificate request | `.csr` |
| Revocation list | `.crl` |
| PKCS#7 bundle | `.p7b` `.p7c` `.p7s` `.p7m` |
| PGP data | `.asc` `.gpg` `.pgp` `.sig` |
| SSH public key | by its content |

## Databases (1)

Every table with its columns, row count and first rows; views, indexes and triggers with their SQL. Read from the file's pages: nothing is executed.

| format | extensions |
|---|---|
| SQLite database | `.sqlite` `.sqlite3` `.db` `.db3` `.s3db` `.sl3` `.gpkg` `.mbtiles` |

## Subtitles and lyrics (24)

As timed cues: each with its start, its end and its text, markup dropped and a speaker's name kept. Closed captions (SCC) are decoded; a format that counts in frames says the rate it was read at; picture subtitles (PGS, VobSub) list when each picture shows.

| format | extensions |
|---|---|
| SubRip subtitles | `.srt` |
| WebVTT subtitles | `.vtt` |
| ASS subtitles | `.ass` `.ssa` |
| LRC lyrics | `.lrc` |
| MicroDVD subtitles | `.sub` |
| MPL2 subtitles | `.mpl` |
| SAMI subtitles | `.smi` `.sami` |
| TTML subtitles | `.itt` |
| SubViewer subtitles | by its content |
| YouTube SBV subtitles | `.sbv` |
| Scenarist closed captions | `.scc` |
| EBU STL subtitles | by its content |
| Spruce STL subtitles | by its content |
| Universal Subtitle Format | `.usf` |
| JACOsub subtitles | `.jss` |
| RealText subtitles | `.rt` |
| PJS subtitles | `.pjs` |
| VPlayer subtitles | by its content |
| AQTitle subtitles | `.aqt` |
| QuickTime text | by its content |
| VobSub subtitles | `.idx` |
| PGS subtitles | `.sup` |
| GPAC timed text | `.ttxt` |
| MPlayer subtitles | by its content |

## Executables and binary containers (45)

The header's own facts (machine, version, sizes, counts), sections or streams where the format has them, else a hexdump of its first bytes.

| format | extensions |
|---|---|
| ELF binary | `.elf` `.so` `.o` `.ko` `.dylib` |
| Windows executable | `.exe` `.dll` `.sys` `.scr` `.ocx` `.cpl` `.drv` `.efi` `.com` |
| Mach-O binary | `.macho` |
| Java class | `.class` |
| Python bytecode | `.pyc` `.pyo` |
| Lua bytecode | `.luac` |
| Dalvik executable | `.dex` |
| Windows installer | `.msi` |
| macOS disk image | `.dmg` |
| macOS package | `.pkg` `.mpkg` |
| AppImage | `.appimage` |
| ROM image | `.nes` `.gba` `.gbc` `.gb` `.sfc` `.smc` `.n64` `.z64` `.nds` |
| Binary data | `.bin` `.dat` `.img` `.raw` `.dump` `.mem` `.hex` |
| Blender scene | `.blend` |
| FBX model | `.fbx` |
| glTF binary model | `.glb` |
| SketchUp model | `.skp` |
| Rhino model | `.3dm` |
| 3ds Max scene | `.max` |
| DjVu document | `.djvu` `.djv` |
| CHM help | `.chm` |
| Mobipocket ebook | `.mobi` `.azw` `.azw3` `.prc` |
| Microsoft Reader book | `.lit` |
| Parquet table | `.parquet` |
| Avro data | `.avro` |
| ORC table | `.orc` |
| Packet capture | `.pcap` `.pcapng` `.cap` |
| DICOM image | `.dcm` |
| Windows image | `.wim` `.swm` `.esd` |
| Virtual disk | `.vhd` `.vhdx` `.vmdk` `.vdi` `.qcow` `.qcow2` |
| Excel binary workbook | `.xlsb` |
| Snap package | `.snap` |
| Access database | `.mdb` `.accdb` |
| Visio drawing | `.vsd` `.vsdx` `.vssx` |
| Publisher document | `.pub` |
| OneNote notebook | `.one` `.onetoc2` |
| Flash movie | `.swf` |
| Windows shortcut | `.lnk` |
| KeePass database | `.kdbx` |
| Java keystore | `.jks` `.keystore` |
| GGUF model | `.gguf` |
| Safetensors weights | `.safetensors` |
| NumPy array | `.npy` |
| HDF5 data | `.h5` `.hdf5` `.he5` `.nc` |
| Shapefile | `.shp` `.shx` |

## WebAssembly (1)

Its sections, imports and exports.

| format | extensions |
|---|---|
| WebAssembly module | `.wasm` |

## BitTorrent (1)

Its trackers, files and piece size, as a tree.

| format | extensions |
|---|---|
| BitTorrent file | `.torrent` |

## Diffs and patches (1)

Hunk by hunk, added and removed lines marked.

| format | extensions |
|---|---|
| Diff / patch | `.diff` `.patch` |

## Calendars (1)

One card per event or to-do.

| format | extensions |
|---|---|
| iCalendar | `.ics` `.ifb` `.ical` `.icalendar` |

## Contacts (1)

One card per contact.

| format | extensions |
|---|---|
| vCard | `.vcf` `.vcard` |

## PDF (1)

Its pages, drawn by Poppler when it is installed, and their text; the text alone otherwise.

| format | extensions |
|---|---|
| PDF document | `.pdf` |

## File names

Names that are a format by themselves, whatever their extension.

| name | opens as |
|---|---|
| `makefile` | Makefile |
| `gnumakefile` | Makefile |
| `dockerfile` | Dockerfile |
| `containerfile` | Dockerfile |
| `cmakelists.txt` | CMake |
| `justfile` | Justfile |
| `jenkinsfile` | Groovy |
| `rakefile` | Ruby source |
| `gemfile` | Ruby source |
| `vagrantfile` | Ruby source |
| `brewfile` | Ruby source |
| `podfile` | Ruby source |
| `pkgbuild` | Shell script |
| `apkbuild` | Shell script |
| `.bashrc` | Shell script |
| `.bash_profile` | Shell script |
| `.bash_aliases` | Shell script |
| `.zshrc` | Shell script |
| `.zprofile` | Shell script |
| `.zshenv` | Shell script |
| `.profile` | Shell script |
| `.env` | Environment file |
| `.envrc` | Shell script |
| `.gitconfig` | INI / config |
| `.gitmodules` | INI / config |
| `.editorconfig` | INI / config |
| `.npmrc` | INI / config |
| `.pylintrc` | INI / config |
| `.flake8` | INI / config |
| `.clang-format` | YAML |
| `.clang-tidy` | YAML |
| `cargo.lock` | TOML |
| `poetry.lock` | TOML |
| `uv.lock` | TOML |
| `pipfile` | TOML |
| `pipfile.lock` | JSON |
| `flake.lock` | JSON |
| `.babelrc` | JSON5 |
| `.eslintrc` | JSON5 |
| `.prettierrc` | JSON5 |
| `build` | Starlark / Bazel |
| `workspace` | Starlark / Bazel |
| `meson.build` | Python source |
| `sconstruct` | Python source |
| `.vimrc` | Vim script |
| `go.mod` | Plain text |
| `go.sum` | Plain text |
