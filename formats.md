# Formats

vju opens **1154 formats** (1849 extensions, 145 file names) in 23 families. A file is named by its content first — its signature, then its text — and by its name last, so a wrong extension still opens as what the file is.

This file is generated from `doc/src/registry.rs`: after a change there, `VJU_WRITE_FORMATS=1 cargo test -p vju-doc formats_md` rewrites it.

## Text, code and prose (290)

As text, its lines numbered and its syntax coloured by the format's own grammar. Markdown, HTML and man pages are rendered (their source one key away); RTF is read as its plain text; a PostScript or EPS first page is drawn by Ghostscript when it is installed; an email names its sender, subject and date.

| format | extensions |
|---|---|
| Plain text | `.txt` `.text` `.log` `.nfo` `.me` `.readme` `.out` `.err` `.lst` |
| Markdown | `.md` `.markdown` `.mdown` `.mkdn` `.mkd` `.mdx` `.qmd` |
| reStructuredText | `.rst` |
| AsciiDoc | `.adoc` `.asciidoc` |
| Org mode | `.org` |
| TeX / LaTeX | `.tex` `.latex` `.ltx` `.sty` `.dtx` |
| PostScript / EPS | `.ps` `.eps` `.ai` |
| HTML | `.html` `.htm` `.xhtml` `.shtml` |
| CSS | `.css` `.pcss` |
| Sass / SCSS | `.scss` `.sass` |
| Less | `.less` |
| JavaScript | `.js` `.mjs` `.cjs` |
| TypeScript | `.ts` `.mts` `.cts` |
| JSX | `.jsx` |
| TSX | `.tsx` |
| C source | `.c` `.h` |
| C++ source | `.cpp` `.cxx` `.cc` `.hpp` `.hxx` `.hh` `.c++` `.h++` `.ipp` `.tpp` `.inl` `.cu` `.cuh` `.ino` |
| Rust source | `.rs` |
| Go source | `.go` |
| Python source | `.py` `.pyw` `.pyi` |
| Ruby source | `.rb` `.rake` `.gemspec` `.ru` `.podspec` `.rbw` |
| PHP source | `.php` `.phtml` |
| Java source | `.java` |
| Kotlin source | `.kt` `.kts` |
| Swift source | `.swift` |
| C# source | `.cs` |
| F# source | `.fs` `.fsx` `.fsi` |
| SQL | `.sql` `.ddl` `.pgsql` `.psql` `.mysql` `.plsql` |
| Shell script | `.sh` `.bash` `.zsh` `.ksh` `.command` `.ash` `.dash` `.bats` |
| PowerShell | `.ps1` `.psm1` `.psd1` |
| Batch file | `.bat` `.cmd` |
| Lua source | `.lua` `.rockspec` |
| Perl source | `.pl` `.pm` |
| Vim script | `.vim` |
| Assembly | `.asm` `.s` `.nasm` `.masm` `.fasm` |
| Makefile | `.mk` `.make` `.mak` |
| CMake | `.cmake` |
| Gradle | `.gradle` |
| Protocol Buffers | `.proto` |
| GraphQL | `.graphql` `.gql` `.graphqls` |
| R source | `.r` `.rmd` |
| Objective-C | `.m` `.mm` |
| Visual Basic | `.vb` `.vbs` `.bas` `.cls` |
| Pascal | `.pas` `.dpr` `.lpr` |
| Erlang | `.erl` `.hrl` `.escript` |
| Elixir | `.ex` `.exs` |
| Haskell | `.hs` `.lhs` `.hsc` |
| OCaml | `.ml` `.mli` |
| Clojure | `.clj` `.cljs` `.cljc` `.edn` |
| Scala | `.scala` `.sc` `.sbt` |
| Terraform / HCL | `.tf` `.tfvars` `.hcl` `.nomad` |
| Nix | `.nix` |
| Zig | `.zig` `.zon` |
| Dart | `.dart` |
| D | `.d` `.di` |
| AWK | `.awk` `.gawk` |
| Tcl | `.tcl` `.tk` |
| COBOL | `.cob` `.cbl` `.cpy` `.cobol` |
| Ada | `.adb` `.ads` `.ada` |
| Vala | `.vala` `.vapi` |
| Prolog | `.prolog` `.pro` |
| GLSL shader | `.glsl` `.vert` `.frag` `.comp` `.geom` `.tesc` `.tese` |
| WGSL shader | `.wgsl` |
| HLSL shader | `.hlsl` `.fx` `.fxh` `.hlsli` `.cginc` |
| Solidity | `.sol` |
| Nim | `.nim` `.nims` `.nimble` |
| Crystal | `.cr` |
| Haxe | `.hx` |
| Processing | `.pde` |
| QML | `.qml` `.qbs` |
| WebAssembly text | `.wat` `.wast` |
| HTTP message | `.http` `.rest` |
| To-do list | `.todo` |
| Dockerfile | `.dockerfile` `.containerfile` |
| Julia | `.jl` |
| Groovy | `.groovy` `.gvy` `.gsh` |
| Lisp | `.lisp` `.lsp` `.cl` |
| Scheme | `.scm` `.ss` `.sld` `.sls` |
| Fortran | `.f` `.for` `.f90` `.f95` `.f03` `.f08` `.f77` `.fpp` |
| Verilog | `.v` `.vh` |
| VHDL | `.vhdl` |
| Elm | `.elm` |
| Svelte component | `.svelte` |
| Vue component | `.vue` |
| Astro component | `.astro` |
| Go template | `.tmpl` `.gotmpl` `.gohtml` |
| Starlark / Bazel | `.bzl` `.bazel` `.star` |
| Justfile | `.just` |
| Ninja build | `.ninja` |
| GDScript | `.gd` |
| Raku | `.raku` `.rakumod` `.p6` |
| PureScript | `.purs` |
| Lean | `.lean` |
| Thrift | `.thrift` |
| OpenSCAD | `.scad` |
| AutoHotkey | `.ahk` |
| AppleScript | `.applescript` |
| Installer script | `.nsi` `.nsh` `.iss` |
| Fish script | `.fish` |
| C shell script | `.csh` `.tcsh` |
| Nushell script | `.nu` |
| Elvish script | `.elv` |
| Xonsh script | `.xsh` `.xonsh` |
| Cython | `.pyx` `.pxd` `.pxi` |
| Mojo | `.mojo` |
| Vyper | `.vy` |
| Hy | `.hy` |
| Fennel | `.fnl` |
| Janet | `.janet` |
| CoffeeScript | `.coffee` |
| LiveScript | `.ls` |
| ActionScript | `.as` |
| ReScript | `.res` `.resi` |
| Reason | `.re` `.rei` |
| Jsonnet | `.jsonnet` `.libsonnet` |
| Imba | `.imba` |
| OpenCL C | `.opencl` |
| Metal shader | `.metal` |
| SystemVerilog | `.sv` `.svh` |
| C3 | `.c3` `.c3i` `.c3t` |
| Carbon | `.carbon` |
| Chapel | `.chpl` |
| Odin | `.odin` |
| Hare | `.ha` |
| V | `.vsh` `.vv` |
| Gleam | `.gleam` |
| Pony | `.pony` |
| Hack | `.hack` `.hhi` |
| Apex | `.apex` `.trigger` |
| Ballerina | `.bal` |
| Squirrel | `.nut` |
| Wren | `.wren` |
| Pike | `.pike` `.pmod` |
| SourcePawn | `.sp` `.sma` |
| Linden Scripting Language | `.lsl` |
| UnrealScript | `.uc` |
| Maya Embedded Language | `.mel` |
| POV-Ray scene | `.pov` |
| Unity ShaderLab | `.shader` |
| Godot shader | `.gdshader` `.gdshaderinc` |
| Q# | `.qs` |
| Dafny | `.dfy` |
| Linker script | `.ld` `.lds` |
| Windows resource script | `.rc` `.rc2` |
| LLVM TableGen | `.td` |
| Standard ML | `.sml` `.fun` |
| Coq | `.coq` |
| Idris | `.idr` `.lidr` |
| Agda | `.agda` |
| F* | `.fst` `.fsti` |
| Isabelle theory | `.thy` |
| Dhall | `.dhall` |
| Koka | `.kk` |
| Roc | `.roc` |
| Unison | `.u` |
| Futhark | `.fut` |
| TLA+ | `.tla` |
| Emacs Lisp | `.el` |
| Racket | `.rkt` `.rktl` `.rktd` |
| SMT-LIB | `.smt2` `.smt` |
| PDDL | `.pddl` |
| APL | `.apl` `.dyalog` |
| J | `.ijs` |
| BQN | `.bqn` |
| Uiua | `.ua` |
| Eiffel | `.e` |
| Smalltalk | `.st` |
| Forth | `.fth` `.4th` `.forth` |
| Factor | `.factor` |
| Logo | `.logo` `.lgo` |
| REXX | `.rexx` `.rex` |
| Io | `.io` |
| MoonScript | `.moon` |
| Luau | `.luau` |
| Teal | `.tl` |
| MATLAB / Octave | `.matlab` |
| Scilab | `.sci` `.sce` |
| Stata | `.do` `.ado` |
| SAS | `.sas` |
| Wolfram Language | `.wl` `.wls` |
| Gnuplot script | `.gp` `.gnuplot` `.gpi` |
| MiniZinc | `.mzn` `.dzn` |
| GAMS | `.gms` |
| LLVM IR | `.ll` |
| MLIR | `.mlir` |
| Smali | `.smali` |
| CIL assembly | `.il` |
| Devicetree source | `.dts` `.dtsi` |
| SPICE netlist | `.cir` `.ckt` `.spice` |
| ABAP | `.abap` |
| Harbour / xBase | `.hb` |
| PL/I | `.pli` `.pl1` |
| JCL | `.jcl` |
| AutoIt | `.au3` |
| MAXScript | `.ms` `.mcr` |
| SuperCollider | `.scd` |
| ChucK | `.ck` |
| Faust | `.dsp` |
| Ren'Py script | `.rpy` |
| Inform 7 | `.ni` `.i7x` |
| nginx configuration | `.nginx` `.nginxconf` `.vhost` |
| Apache configuration | `.htaccess` |
| Caddyfile | `.caddyfile` |
| Crontab | `.cron` `.crontab` |
| Ignore file | `.gitignore` `.dockerignore` `.npmignore` `.eslintignore` `.prettierignore` `.hgignore` `.stylelintignore` `.vscodeignore` `.gcloudignore` `.helmignore` |
| Git attributes | `.gitattributes` |
| Hosts file | `.hosts` |
| tmux configuration | `.tmux` |
| X resources | `.xresources` `.xdefaults` |
| Readline configuration | `.inputrc` |
| DNS zone file | `.zone` |
| Varnish configuration | `.vcl` |
| RPM spec | `.spec` |
| Gentoo ebuild | `.ebuild` `.eclass` |
| BitBake recipe | `.bb` `.bbappend` `.bbclass` |
| Earthfile | `.earth` |
| Kconfig | `.kconfig` |
| GN build | `.gn` `.gni` |
| Cabal package | `.cabal` |
| opam package | `.opam` |
| Puppet manifest | `.pp` |
| Bicep | `.bicep` |
| Pkl | `.pkl` |
| Module definition | `.def` |
| sed script | `.sed` |
| jq filter | `.jq` |
| Rego policy | `.rego` |
| Gherkin feature | `.feature` |
| Robot Framework | `.robot` `.resource` |
| Prisma schema | `.prisma` |
| Cypher query | `.cypher` `.cql` |
| SPARQL query | `.rq` `.sparql` |
| PromQL | `.promql` |
| Kusto query | `.kql` `.csl` |
| EdgeQL | `.edgeql` `.esdl` |
| XQuery | `.xq` `.xquery` `.xqy` |
| Cap'n Proto schema | `.capnp` |
| FlatBuffers schema | `.fbs` |
| Avro IDL | `.avdl` |
| Smithy model | `.smithy` |
| ASN.1 | `.asn` `.asn1` |
| WebAssembly interface (WIT) | `.wit` |
| Interface definition (IDL) | `.idl` `.webidl` `.midl` |
| EBNF grammar | `.ebnf` `.bnf` `.abnf` |
| PEG grammar | `.peg` `.pegjs` `.peggy` |
| Lex grammar | `.l` `.lex` |
| Yacc grammar | `.y` `.yacc` `.yy` |
| ANTLR grammar | `.g4` |
| RELAX NG compact | `.rnc` |
| roff / man page | `.roff` `.man` `.mdoc` `.nroff` `.troff` `.1` `.2` `.3` `.4` `.5` `.6` `.7` `.8` `.9` |
| Texinfo | `.texi` `.texinfo` `.txi` |
| BibTeX | `.bib` `.bibtex` |
| Textile | `.textile` |
| MediaWiki | `.mediawiki` `.wiki` `.wikitext` |
| Creole | `.creole` |
| Perl POD | `.pod` |
| RDoc | `.rdoc` |
| Djot | `.dj` `.djot` |
| Gemtext | `.gmi` `.gemini` |
| Fountain screenplay | `.fountain` `.spmd` |
| BBCode | `.bbcode` |
| SGML | `.sgml` `.sgm` |
| DTD | `.dtd` |
| Typst | `.typ` |
| Graphviz DOT | `.gv` |
| PlantUML | `.puml` `.plantuml` `.pu` `.iuml` |
| Mermaid diagram | `.mmd` `.mermaid` |
| ABC notation | `.abc` |
| LilyPond | `.ly` `.ily` |
| RIS citations | `.ris` |
| Ledger journal | `.ledger` `.hledger` |
| Beancount | `.beancount` `.bean` |
| Twee story | `.twee` `.tw` |
| Ink story | `.ink` |
| Jinja template | `.j2` `.jinja` `.jinja2` |
| Nunjucks template | `.njk` |
| Twig template | `.twig` |
| Liquid template | `.liquid` |
| Handlebars template | `.hbs` `.handlebars` |
| Mustache template | `.mustache` |
| EJS template | `.ejs` |
| ERB template | `.erb` `.rhtml` |
| EEx template | `.eex` `.heex` `.leex` |
| JSP page | `.jsp` |
| Classic ASP page | `.asp` `.asa` |
| ASP.NET page | `.aspx` `.ascx` `.master` |
| FreeMarker template | `.ftl` `.ftlh` |
| Pug template | `.pug` `.jade` |
| Haml template | `.haml` |
| Slim template | `.slim` |

## Structured data (40)

As a tree, keys in the file's own order, every number as written. JSON5, JSONC and Hjson parse like JSON; a Jupyter notebook reads as its page (markdown, code, outputs). Binary serializations (MessagePack, CBOR, BSON, UBJSON, property lists, Protocol Buffers, Bencode) are decoded into the same tree; RON, KDL, HOCON, CSON, Java properties and registry files parse into theirs; a feed shows its items as cards. A pickle is walked, never loaded: what it would build and what it would import. GGUF and safetensors show their tensors.

| format | extensions |
|---|---|
| JSON | `.json` `.webmanifest` `.jsonld` `.map` `.tfstate` `.avsc` `.code-workspace` |
| JSON lines | `.jsonl` `.ndjson` |
| XML | `.xml` `.xsd` `.xsl` `.xslt` `.xaml` `.csproj` `.vbproj` `.fsproj` `.vcxproj` `.props` `.targets` `.nuspec` `.wsdl` `.drawio` `.ui` `.qrc` `.pom` `.iml` `.storyboard` `.xib` `.glade` `.rdf` `.owl` `.urdf` `.ncx` `.opf` `.xmp` `.mpd` `.wxs` |
| TOML | `.toml` |
| YAML | `.yaml` `.yml` |
| INI / config | `.ini` `.cfg` `.conf` `.cnf` `.desktop` `.service` `.timer` `.socket` `.inf` `.url` `.ovpn` |
| Environment file | `.env` |
| Jupyter notebook | `.ipynb` |
| HJSON | `.hjson` |
| JSON5 | `.json5` `.jsonc` |
| GGUF model | `.gguf` |
| Safetensors weights | `.safetensors` |
| HDF5 data | `.h5` `.hdf5` `.he5`, and `.nc` `.mat` by its content |
| MessagePack | `.msgpack` `.mpk` |
| CBOR | `.cbor` |
| BSON | `.bson` |
| UBJSON | `.ubj` `.ubjson` `.bjd` |
| Property list | `.plist` `.stringsdict` |
| Protocol Buffers message | `.binpb` `.pb` `.protobin` |
| Bencode | `.bencode` |
| Python pickle | `.pickle`, and `.pkl` by its content |
| Mozilla LZ4 JSON | `.mozlz4` `.jsonlz4` `.baklz4` |
| RON | `.ron` |
| KDL | `.kdl` |
| HOCON | `.hocon` |
| CSON | `.cson` |
| Java properties | `.properties` |
| Registry export | `.reg` |
| Registry hive | `.hiv` `.hive` |
| Registry policy | `.pol` |
| RSS feed | `.rss` |
| Atom feed | `.atom` |
| JSON Feed | by its name or content |
| OPML outline | `.opml` |
| NetCDF data | `.nc` |
| MATLAB data | `.mat` |
| R object | `.rds` |
| R workspace | `.rda` `.rdata` |
| ONNX model | `.onnx` |
| PyTorch model | `.pt` `.pth` `.ckpt`, and `.bin` by its content |

## Tables (28)

As a table: real quoting, the delimiter the rows agree on (`,` `;` tab `|`), a header row when there is one. A translation catalog is source beside translation, with what is untranslated counted; a dBase table, an ARFF dataset and a NumPy array show their rows; an HTTP archive its requests; a sitemap its URLs; an access log and a system log their lines.

| format | extensions |
|---|---|
| gettext translation | `.po` `.pot` |
| CSV table | `.csv` |
| TSV table | `.tsv` `.tab` |
| Delimited table | `.psv` `.ssv` `.dsv` |
| Parquet table | `.parquet` |
| Avro data | `.avro` |
| ORC table | `.orc` |
| NumPy array | `.npy` |
| Web server access log | `.log` by its content |
| System log | `.log` by its content |
| GNU recfile | `.rec` |
| Sitemap | by its name or content |
| HTTP archive | `.har` |
| XLIFF translation | `.xlf` `.xliff` |
| TMX translation memory | `.tmx` |
| Qt translation source | `.ts` by its content |
| .NET resources | `.resx` `.resw` |
| Android string resources | by its name or content |
| Apple strings | `.strings` |
| Flutter ARB | `.arb` |
| dBase table | `.dbf` |
| ARFF dataset | `.arff` |
| NumPy archive | `.npz` by its content |
| gettext catalog (compiled) | `.mo` `.gmo` |
| Arrow table | `.arrow` `.feather` `.arrows` `.ipc` |
| SPSS data | `.sav` `.zsav` |
| Stata data | `.dta` |
| SAS transport file | `.xpt` `.xport` |

## Pictures (83)

As the picture. PNG, JPEG, GIF, WebP, BMP, SVG and AVIF are drawn by the window itself; the rest are decoded first: TIFF (every page), Photoshop (its composite), GIMP (its layers, flattened), icons (their largest size), DDS, Netpbm, OpenEXR, Radiance HDR, QOI and the rasters of older systems; a sprite or a layered drawing as its flattened picture; a palette as a sheet of its colours. A camera RAW file shows the preview its camera kept inside; HEIC, JPEG XL, JPEG 2000 and JPEG-LS are decoded by an installed tool. A photo also says what its camera wrote (Exif); an animation counts its frames.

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
| HEIC image | `.heic` `.heif` `.hif` |
| JPEG XL image | `.jxl` |
| Photoshop document | `.psd` `.psb` `.pdd` |
| GIMP image | `.xcf` |
| DirectDraw surface | `.dds` |
| Targa image | `.tga` `.targa` |
| QOI image | `.qoi` |
| Netpbm image | `.pnm` `.pbm` `.pgm` `.ppm` `.pam` |
| OpenEXR image | `.exr` |
| Radiance HDR | `.hdr` |
| Apple icon | `.icns` |
| Windows Metafile | `.wmf` `.wmz` |
| Enhanced Metafile | `.emf`, and `.emz` by its content |
| Canon RAW image | `.cr2` |
| Canon RAW 3 image | `.cr3` |
| Nikon RAW image | `.nef` |
| Nikon Coolpix RAW image | `.nrw` |
| Sony RAW image | `.arw` `.sr2` `.srf` |
| Digital Negative | `.dng` |
| Olympus RAW image | `.orf` |
| Panasonic RAW image | `.rw2` `.rwl` |
| Pentax RAW image | `.pef` |
| Samsung RAW image | `.srw` |
| Fujifilm RAW image | `.raf` |
| Hasselblad RAW image | `.3fr` `.fff` |
| Epson RAW image | `.erf` |
| Minolta RAW image | `.mrw` |
| Kodak RAW image | `.kdc` |
| Kodak professional RAW image | `.dcr` |
| Mamiya RAW image | `.mef` |
| Phase One RAW image | `.iiq` |
| Sigma RAW image | `.x3f` |
| JPEG 2000 image | `.jp2` `.j2k` `.j2c` `.jpc` `.jpf` `.jpx` `.jpm` |
| JPEG-LS image | `.jls` |
| Aseprite sprite | `.ase` `.aseprite` |
| OpenRaster image | `.ora` |
| Krita document | `.kra` |
| MNG animation | `.mng` |
| JNG image | `.jng` |
| Multi-picture JPEG | `.mpo` |
| GIMP brush | `.gbr` |
| GIMP brush pipe | `.gih` |
| GIMP pattern | `.pat` by its content |
| GIMP palette | `.gpl` |
| Adobe colour swatches | `.aco` |
| Adobe colour table | `.act` |
| Adobe swatch exchange | `.ase` by its content |
| Animated cursor | `.ani` |
| PC Paintbrush image | `.pcx` `.pcc` |
| Multi-page Paintbrush image | `.dcx` |
| Amiga IFF picture | `.lbm` `.ilbm` `.ham` `.ham6` `.ham8` `.bbm` |
| Silicon Graphics image | `.sgi` `.rgb` `.rgba` `.bw` |
| Sun raster image | `.ras` `.sun` `.rast` `.im1` `.im8` `.im24` `.im32` |
| X bitmap | `.xbm` |
| X pixmap | `.xpm` |
| Wireless bitmap | `.wbmp` |
| farbfeld image | `.ff` |
| X window dump | `.xwd` |
| MacPaint image | `.pntg` `.pnt` |
| QuickDraw picture | `.pict` `.pct` |
| Atari Degas picture | `.pi1` `.pi2` `.pi3` `.pc1` `.pc2` `.pc3` |
| Atari NEOchrome picture | `.neo` |
| Microsoft Paint image | `.msp` |
| DPX film image | `.dpx` |
| Cineon film image | `.cin` |
| Portable float map | `.phm`, and `.pfm` by its content |
| Sixel graphics | `.six` `.sixel` |
| Khoros VIFF image | `.viff` `.xv` |
| MTV ray tracer image | `.mtv` |
| Nokia over-the-air bitmap | `.otb` |
| PGX image | `.pgx` |
| Alias PIX image | `.pix` `.alias` |
| Kodak Photo CD image | `.pcd` |
| PlayStation TIM texture | `.tim` |

## Drawings and 3D models (35)

As a picture of what the file describes. Meshes and scenes (STL, OBJ, PLY, OFF, 3DS, glTF, 3MF, AMF, COLLADA, X3D, VRML, FBX, MagicaVoxel) are shaded from a fixed viewpoint in their own colours, with counts, size and units; point clouds and motion-capture skeletons the same way. Line work is drawn flat: DXF with its blocks, hatches and dimensions, HP-GL plots, G-code toolpaths, Gerber and drill files, KiCad boards, GDSII layouts, embroidery stitches. DWG, Blender, FreeCAD, SketchUp and SolidWorks files show the preview picture they carry; STEP, IFC and IGES say what they hold. Nothing turns or zooms in depth: it is one picture.

| format | extensions |
|---|---|
| STEP model | `.step` `.stp` |
| IGES model | `.iges` `.igs` |
| G-code | `.gcode` `.gco` `.ngc` `.gc` `.tap` `.cnc`, and `.nc` by its content |
| DXF drawing | `.dxf` |
| DWG drawing | `.dwg` |
| STL model | `.stl` |
| Wavefront model | `.obj` |
| 3D Studio model | `.3ds` |
| PLY model | `.ply` |
| 3MF model | `.3mf` |
| Blender scene | `.blend` |
| FBX model | `.fbx` |
| glTF binary model | `.glb` |
| SketchUp model | `.skp` |
| HP-GL plot | `.hpgl` `.hpg` `.plt` `.hgl` |
| IFC building model | `.ifc` |
| OFF mesh | `.off` `.coff` `.noff` |
| Wavefront material library | `.mtl` |
| glTF model | `.gltf` |
| COLLADA scene | `.dae` |
| X3D scene | `.x3d` |
| VRML world | `.wrl` `.vrml` `.x3dv` |
| AMF model | `.amf` by its content |
| Point Cloud Library cloud | `.pcd` by its content |
| BVH motion capture | `.bvh` |
| MagicaVoxel model | `.vox` |
| FreeCAD document | `.fcstd` |
| SolidWorks document | `.sldprt` `.sldasm` `.slddrw` |
| Tajima embroidery | `.dst` |
| Brother embroidery | `.pes` `.pec` |
| Gerber layer | `.ger` `.gtl` `.gbl` `.gto` `.gbo` `.gts` `.gtp` `.gbp` `.gko` `.gm1` `.pho`, and `.gbr` `.gbs` by its content |
| KiCad board | `.kicad_pcb` |
| KiCad footprint | `.kicad_mod` |
| GDSII layout | `.gds` `.gds2` `.gdsii` `.sf` |
| Excellon drill file | `.drl` `.xln` `.drd` |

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
| MPEG transport stream | `.m2ts` `.m2t` `.trp` `.tp`, and `.ts` by its content |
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
| DTS audio | `.dts` by its content |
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
| NUT video | `.nut` by its content |
| IVF video | `.ivf` |
| YUV4MPEG video | `.y4m` |
| DV video | `.dv`, and `.dif` by its content |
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
| SNES SPC700 sound file | `.spc` by its content |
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
| PLS playlist | `.pls` |
| XSPF playlist | `.xspf` |
| JSPF playlist | `.jspf` |
| ASX playlist | `.asx` `.wax` `.wvx` |
| Windows Media playlist | `.wpl` `.zpl` |
| Winamp playlist | `.b4s` |
| SMIL presentation | `.smil` |
| RealAudio metafile | `.ram` |
| PotPlayer playlist | `.dpl` |
| Media Player Classic playlist | `.mpcpl` |
| AIMP playlist | `.aimppl4` |
| MusicXML score | `.musicxml` |
| Compressed MusicXML score | `.mxl` |
| MuseScore score | `.mscx` |
| MuseScore score (compressed) | `.mscz` |
| Guitar Pro tab | `.gp3` `.gp4` `.gp5` |
| Guitar Pro 7 tab | `.gp` by its content |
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

## Archives and packages (70)

As a list of members with sizes and methods, and the member that explains a package (a manifest, a control file). ZIP, TAR, cpio, ar, deb, RPM, ISO 9660 and the gzip, xz, lzma, bzip2, zstd, LZ4 and compress streams are read here; 7z, RAR, CAB, ARJ and LHA through the 7-Zip tool when it is installed.

| format | extensions |
|---|---|
| ZIP archive | `.zip` `.zipx` `.sb3` `.pk3` `.usdz` `.npz` `.oxt`, and `.exe` by its content |
| TAR archive | `.tar` `.ova` `.gem` `.pax` `.gtar` `.ustar` |
| gzip archive | `.gz` `.tgz` `.unitypackage` `.crate` `.emz` |
| bzip2 archive | `.bz2` `.tbz2` `.tbz` |
| XZ archive | `.xz` `.txz` `.lzma` |
| Zstandard archive | `.zst` `.tzst` |
| 7-Zip archive | `.7z` |
| RAR archive | `.rar` |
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
| DWF drawing | `.dwf` |
| ARJ archive | `.arj`, and `.exe` by its content |
| LHA archive | `.lzh` `.lha` |
| Virtual disk | `.vhd` `.vhdx` `.vmdk` `.vdi` `.qcow` `.qcow2` |
| SquashFS image | `.snap` `.squashfs` `.sqfs` `.sfs` |
| macOS package | `.pkg` `.mpkg` `.xar` `.safariextz` |
| Windows image | `.wim` `.swm` `.esd` |
| lzip archive | `.lz` `.tlz` |
| zlib stream | `.zz` `.zlib` |
| Snappy stream | `.sz` |
| lzop archive | `.lzo` `.tzo` |
| bzip3 archive | `.bz3` `.tbz3` |
| lrzip archive | `.lrz` |
| rzip archive | `.rz` |
| ZPAQ archive | `.zpaq` |
| MS-DOS compressed file | `.ex_` `.dl_` `.sy_` |
| dictzip data | `.dz` |
| Python egg | `.egg` |
| Web archive collection | `.wacz` |
| Conda package | `.conda` |
| Opkg package | `.ipk` `.opk` |
| Java module | `.jmod` |
| Windows app package | `.appx` `.msix` `.appxbundle` `.msixbundle` |
| Android split-APK bundle | `.xapk` `.apks` `.apkm` |
| FAT filesystem image | `.ima` `.vfd` `.fat`, and `.img` `.raw` `.dd` `.bin` by its content |
| exFAT filesystem image | `.exfat`, and `.img` `.raw` `.dd` `.bin` by its content |
| ext2/3/4 filesystem image | `.ext2` `.ext3` `.ext4`, and `.img` `.raw` `.dd` `.bin` by its content |
| NTFS filesystem image | `.ntfs`, and `.img` `.raw` `.dd` `.bin` by its content |
| XFS filesystem image | `.xfs`, and `.img` `.raw` `.dd` `.bin` by its content |
| Btrfs filesystem image | `.btrfs`, and `.img` `.raw` `.dd` `.bin` by its content |
| F2FS filesystem image | `.f2fs`, and `.img` `.raw` `.dd` `.bin` by its content |
| cramfs image | `.cramfs`, and `.img` `.raw` `.dd` `.bin` by its content |
| Partitioned disk image (MBR) | `.mbr`, and `.img` `.raw` `.dd` `.bin` `.vhd` `.vmdk` by its content |
| Partitioned disk image (GPT) | `.gpt`, and `.img` `.raw` `.dd` `.bin` `.vhd` `.vmdk` by its content |
| uuencoded file | `.uu` `.uue` |
| Base64-encoded file | `.b64` `.base64` |
| yEnc-encoded file | `.ync` `.yenc` |
| BinHex-encoded file | `.hqx` |
| Checksum list | `.md5` `.sha1` `.sha224` `.sha256` `.sha384` `.sha512` `.md5sum` `.sha1sum` `.sha256sum` `.sha512sum` `.b2sum` |
| SFV checksum list | `.sfv` |
| PAR2 recovery set | `.par2` |
| NZB Usenet index | `.nzb` |
| Web archive (WARC) | `.warc` |
| asar archive | `.asar` |
| Android backup | `.ab` |
| Nix archive | `.nar` |

## Office documents and books (46)

Text documents (Word, OpenDocument, RTF, AbiWord, DocBook) as a page with their headings, emphasis, lists, tables, links, notes and pictures; workbooks (Excel, OpenDocument, Gnumeric, SYLK, DIF) with a tab a sheet, numbers as their formats show them, merged cells and formulas; decks slide by slide with titles, bullets, notes and hidden slides; books (EPUB, FictionBook, Mobipocket) in reading order with their contents and cover; comic archives and XPS documents page by page. Charts and Windows metafiles inside a document are drawn. Pages, Numbers and Keynote show the preview they carry. Nothing in a document runs or is fetched.

| format | extensions |
|---|---|
| Word document | `.docx` `.docm` `.dotx` `.dotm` |
| Excel workbook | `.xlsx` `.xlsm` `.xltx` `.xltm` |
| PowerPoint deck | `.pptx` `.pptm` `.potx` `.potm` `.ppsx` `.ppsm` |
| Word 97 document | `.doc` `.dot` |
| Excel 97 workbook | `.xls` `.xlt` |
| PowerPoint 97 deck | `.ppt` `.pps` |
| OpenDocument text | `.odt` `.ott` `.odm` `.oth` |
| OpenDocument sheet | `.ods` `.ots` |
| OpenDocument deck | `.odp` `.otp` |
| EPUB book | `.epub` |
| Pages document | `.pages` |
| Numbers sheet | `.numbers` |
| Keynote deck | `.key` |
| Comic book (ZIP) | `.cbz` |
| Comic book (TAR) | `.cbt` |
| Comic book (RAR) | `.cbr` |
| Comic book (7z) | `.cb7` |
| Rich Text | `.rtf` |
| XPS document | `.xps` `.oxps` |
| Flat OpenDocument text | `.fodt` |
| StarOffice text | `.sxw` `.stw` |
| AbiWord document | `.abw` |
| AbiWord document (compressed) | `.zabw` |
| DocBook | `.dbk` `.docbook` |
| MHTML web archive | `.mht` `.mhtml` |
| Evernote export | `.enex` |
| PDF form data (XFDF) | `.xfdf` |
| Excel binary workbook | `.xlsb` |
| Flat OpenDocument sheet | `.fods` |
| StarOffice sheet | `.sxc` `.stc` |
| OpenDocument chart | `.odc` |
| Gnumeric sheet | `.gnumeric` |
| SYLK sheet | `.slk` `.sylk` |
| Data Interchange Format | `.dif` |
| Flat OpenDocument deck | `.fodp` |
| Flat OpenDocument drawing | `.fodg` |
| StarOffice deck | `.sxi` `.sti` |
| StarOffice drawing | `.sxd` `.std` |
| OpenDocument drawing | `.odg` `.otg` |
| OpenDocument formula | `.odf` |
| FictionBook | `.fb2` |
| FictionBook (zipped) | `.fbz` |
| Mobipocket / Kindle book | `.mobi` `.azw` `.azw3` `.prc` |
| HTMLZ book | `.htmlz` |
| TXTZ book | `.txtz` |
| TCR book | `.tcr` |

## Fonts (18)

A sample set in the font itself (TTF, OTF, WOFF, WOFF2, collections), with its names, measures, licence, axes and instances, features, scripts and the Unicode blocks it covers. What the window's engine cannot set — a PostScript Type 1 font, a bare CFF, a bitmap font — or would set in another font (a font of symbols, of a script without Latin letters) is drawn from its own glyphs as a sheet.

| format | extensions |
|---|---|
| TrueType font | `.ttf` |
| OpenType font | `.otf` |
| WOFF font | `.woff` |
| WOFF2 font | `.woff2` |
| TrueType collection | `.ttc` `.otc` |
| PostScript font | `.pfb` `.pfa` |
| CFF font program | `.cff` |
| BDF bitmap font | `.bdf` by its content |
| PCF bitmap font | `.pcf` |
| PC Screen Font | `.psf` `.psfu` |
| Windows bitmap font | `.fon` `.fnt` |
| Unifont glyphs | `.hex` by its content |
| Adobe font metrics | `.afm` `.acfm` `.amfm` |
| Type 1 font metrics (PFM) | `.pfm` |
| BMFont descriptor | `.fnt` by its content |
| FIGlet font | `.flf` |
| TOIlet font | `.tlf` |
| Designspace document | `.designspace` |

## Certificates and keys (35)

Field by field, with fingerprints and expiry said plainly: certificates (every extension in words, a chain's links by name), requests, revocation lists, PKCS#7/CMS, PKCS#12; OpenPGP keys, signatures and messages; SSH keys, certificates, known_hosts and authorized_keys; JSON Web Keys and Tokens; the headers of encrypted containers (LUKS, KeePass, age). Nothing is verified or decrypted, and a secret — a private key, a password, a token's signature — is named and sized, never shown.

| format | extensions |
|---|---|
| PEM file | `.pem` |
| X.509 certificate | `.crt` `.cer` `.der` |
| PKCS#12 bundle | `.p12` `.pfx` |
| Key | `.key` by its content |
| Certificate request | `.csr` |
| Revocation list | `.crl` |
| PKCS#7 bundle | `.p7b` `.p7c` |
| PGP data | `.asc` `.gpg` `.pgp` `.sig` |
| SSH public key | `.pub` by its content |
| KeePass database | `.kdbx` |
| Java keystore | `.jks` `.keystore` |
| CMS signature | `.p7s` |
| CMS encrypted message | `.p7m` |
| Java JCEKS key store | `.jceks` |
| SSH authorized keys | by its name or content |
| SSH known hosts | by its name or content |
| PuTTY private key | `.ppk` |
| SSH signature | `.sig` by its content |
| SSH key revocation list | `.krl` |
| GnuPG keybox | `.kbx` |
| GnuPG trust database | by its name or content |
| JSON Web Key | `.jwk` |
| JSON Web Key set | `.jwks` |
| JSON Web Token | `.jwt` `.jws` `.jwe` |
| PASETO token | `.paseto` |
| Signed envelope (DSSE) | `.dsse` |
| Sigstore bundle | `.sigstore` |
| LUKS encrypted volume | `.luks` |
| KeePass 1 database | `.kdb` |
| Password Safe database | `.psafe3` |
| age encrypted file | `.age` |
| age keys | `.txt` by its content |
| OpenSSL encrypted file | `.enc` by its content |
| AES Crypt file | `.aes` |
| gocryptfs configuration | by its name or content |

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
| TTML subtitles | `.ttml` `.dfxp` `.itt` |
| SubViewer subtitles | `.sub` `.txt` by its content |
| YouTube SBV subtitles | `.sbv` |
| Scenarist closed captions | `.scc` |
| EBU STL subtitles | `.stl` by its content |
| Spruce STL subtitles | `.stl` by its content |
| Universal Subtitle Format | `.usf` |
| JACOsub subtitles | `.jss` |
| RealText subtitles | `.rt` |
| PJS subtitles | `.pjs` |
| VPlayer subtitles | `.txt` by its content |
| AQTitle subtitles | `.aqt` |
| QuickTime text | `.txt` by its content |
| VobSub subtitles | `.idx`, and `.sub` by its content |
| PGS subtitles | `.sup` |
| GPAC timed text | `.ttxt` |
| MPlayer subtitles | `.sub` by its content |

## Executables and binary containers (58)

The header's own facts (machine, version, sizes, counts), sections or streams where the format has them, else a hexdump of its first bytes.

| format | extensions |
|---|---|
| ELF binary | `.elf` `.so` `.o` `.ko` `.axf` |
| Windows executable | `.exe` `.dll` `.sys` `.scr` `.ocx` `.cpl` `.drv` `.efi` `.com` `.mui` `.pyd` |
| Mach-O binary | `.macho` `.dylib` |
| Java class | `.class` |
| Python bytecode | `.pyc` `.pyo` |
| Lua bytecode | `.luac` |
| Dalvik executable | `.dex` |
| Windows installer | `.msi` |
| macOS disk image | `.dmg` |
| AppImage | `.appimage` |
| Binary data | `.bin` `.dat` `.img` `.raw` `.dump` `.mem` |
| Rhino model | `.3dm` |
| 3ds Max scene | `.max` |
| Microsoft Reader book | `.lit` |
| Packet capture | `.pcap` `.pcapng` `.cap` |
| Access database | `.mdb` `.accdb` |
| DjVu document | `.djvu` `.djv` |
| CHM help | `.chm` |
| Visio drawing | `.vsd` `.vsdx` `.vssx` |
| Publisher document | `.pub` |
| OneNote notebook | `.one` `.onetoc2` |
| Flash movie | `.swf` |
| Windows shortcut | `.lnk` |
| Static library | `.a` `.lib` by its content |
| COFF object | `.obj` `.o` by its content |
| Git object | `.bin` by its content |
| Git pack | `.pack` |
| Git pack index | `.idx` by its content |
| Git index | `.bin` by its content |
| terminfo entry | `.bin` by its content |
| GResource bundle | `.gresource` |
| GVDB database | `.compiled` by its content |
| ICC colour profile | `.icc` `.icm` |
| Intel HEX firmware | `.hex` `.ihex` `.ihx` |
| Motorola S-record | `.srec` `.s19` `.s28` `.s37` `.mot` |
| TI-TXT firmware | `.txt` by its content |
| UF2 firmware | `.uf2` |
| U-Boot image | `.uimage` |
| Device tree blob | `.dtb` `.dtbo` |
| FIT image | `.itb` |
| Android boot image | `.img` by its content |
| Windows minidump | `.mdmp` |
| Windows crash dump | `.dmp` by its content |
| Program database (PDB) | `.pdb` by its content |
| Java heap dump | `.hprof` |
| Windows event log | `.evtx` |
| Windows event log (legacy) | `.evt` |
| Windows Prefetch | `.pf` by its content |
| Apple crash report | `.crash`, and `.ips` by its content |
| systemd journal | `.journal` |
| Login records | by its name or content |
| perf profile | by its name or content |
| gcov coverage data | `.gcda` `.gcno` |
| LLVM profile data | `.profdata` `.profraw` |
| Windows thumbnail cache | by its name or content |
| Recycle Bin record | `.dat` by its content |
| Windows Help | `.hlp` |
| Windows resources | `.res` by its content |

## WebAssembly (1)

Its sections, imports and exports.

| format | extensions |
|---|---|
| WebAssembly module | `.wasm` |

## BitTorrent (3)

A torrent as what it would fetch: its files as a listing with their sizes, and beside it the info-hash (computed here, v1 and v2), the magnet link, piece size, trackers by tier, web seeds and the private flag. A magnet link says what it names; a client's resume file its progress.

| format | extensions |
|---|---|
| BitTorrent file | `.torrent` |
| Magnet link | `.magnet` |
| Torrent resume file | `.fastresume` |

## Diffs and patches (1)

Hunk by hunk, added and removed lines marked.

| format | extensions |
|---|---|
| Diff / patch | `.diff` `.patch` |

## Calendars and tasks (4)

As an agenda: one card per event, to-do, journal entry or free/busy block, in the order they happen — when (in its own time zone, or said to be floating), how long, the recurrence in words, place, organizer, attendees with their replies, reminders. A holiday list is a table; a todo.txt list is its tasks, open ones first by priority.

| format | extensions |
|---|---|
| iCalendar | `.ics` `.ifb` `.ical` `.icalendar` |
| vCalendar 1.0 | `.vcs` |
| Outlook holidays | `.hol` |
| todo.txt tasks | `.txt` by its content |

## Contacts (3)

One card per person, sorted by name: every phone, email and address with the label the file gives it, company and title, dates, notes, accounts; a photo is said (its kind and size), a linked one is never fetched. A directory export (LDIF) lists its entries and never shows a password attribute.

| format | extensions |
|---|---|
| vCard | `.vcf` `.vcard` |
| LDIF directory export | `.ldif` `.ldi` |
| Windows contact | `.contact` |

## PDF (1)

Its pages, drawn by Poppler when it is installed, and their text; the text alone otherwise.

| format | extensions |
|---|---|
| PDF document | `.pdf` |

## Maps and geodata (23)

As a map drawn from the file's own shapes — points, lines and areas on a graticule with a scale bar and a few names — with its bounds, counts and names beside it. A track (GPX, TCX, FIT, IGC, NMEA, OziExplorer) also says its length, climb, times and speed; a shapefile reads the `.dbf` and `.prj` beside it; an OpenStreetMap extract draws its ways; a LAS cloud is seen from above; elevation grids are shaded relief inside their coordinates. PMTiles and LASzip say their header's facts; a coordinate system is a tree of its definition; a world file explains its six numbers.

| format | extensions |
|---|---|
| GPX track | `.gpx`, and `.xml` by its content |
| KML map | `.kml`, and `.xml` by its content |
| KMZ map | `.kmz`, and `.zip` by its content |
| GeoJSON | `.geojson` `.geojsonl` `.geojsons`, and `.json` by its content |
| TopoJSON | `.topojson`, and `.json` by its content |
| GML features | `.gml`, and `.xml` by its content |
| OpenStreetMap XML | `.osm`, and `.xml` by its content |
| Garmin TCX activity | `.tcx`, and `.xml` by its content |
| WKT geometry | `.wkt`, and `.txt` by its content |
| IGC flight log | `.igc` |
| NMEA log | `.nmea`, and `.txt` `.log` by its content |
| OziExplorer track or waypoints | `.wpt`, and `.plt` by its content |
| Shapefile | `.shp` `.shx` |
| Garmin FIT activity | `.fit` |
| WKB geometry | `.wkb` |
| OpenStreetMap PBF | `.pbf` |
| PMTiles archive | `.pmtiles` |
| LAS point cloud | `.las` `.laz` |
| SRTM elevation | `.hgt` |
| ESRI ASCII grid | `.asc` by its content |
| Surfer grid | `.grd` |
| Coordinate system | `.prj` |
| World file | `.tfw` `.pgw` `.jgw` `.gfw` `.bpw`, and `.wld` by its content |

## Science (71)

What the file measures or describes, read from its own records. A protein or nucleic acid (PDB, mmCIF) is drawn as its backbone, one colour a chain, with its title, method, resolution and chains. A molecule (Molfile, SDF, MOL2, XYZ, CML) is drawn as a chemist draws it — a skeletal formula from its atoms and bonds — with its formula and weight; an SDF of many structures is a table of them with their data fields. A JCAMP-DX spectrum is drawn as a plot with its axes; a CIF says its cell and symmetry and lists its atom sites. Sequences (FASTA, FASTQ, 2bit, GenBank, EMBL), alignments (SAM, BAM), variants (VCF), intervals and features (BED, GFF, GTF) are tables of their records with the file's totals: lengths, N50, GC content, quality encoding, mapped reads, kinds of variant. A Newick file is its tree. SMILES, InChI, PQR, GROMACS and Mascot peak lists are tables. A FITS file lists its HDUs and draws its first image in grey between its 1st and 99th percentiles (a spectrum as a line), else shows its first table; a VOTable is its first table, a ROOT file its keys, a set of orbital elements one row a satellite with its period and altitudes. A DICOM file says how its picture was made and draws it (plain, run-length packed or baseline JPEG); a NIfTI, Analyze, NRRD or MetaImage volume is drawn by its three middle slices; an EDF or BDF recording as its traces, a lane a signal. What names a patient, a study or a place, and every date, is never shown: the view says it is withheld. A gzipped file opens as what it holds.

| format | extensions |
|---|---|
| FASTA sequences | `.fasta` `.fa` `.fna` `.faa` `.ffn` `.frn` `.fas` `.a2m` `.a3m`, and `.txt` `.gz` by its content |
| FASTQ reads | `.fastq` `.fq`, and `.txt` `.gz` by its content |
| FASTA index | `.fai` |
| 2bit genome | `.2bit` |
| GenBank record | `.gbk` `.genbank` `.gbff` `.gpff`, and `.gb` `.txt` `.gz` by its content |
| EMBL record | `.embl`, and `.txt` `.dat` by its content |
| SAM alignments | `.sam`, and `.txt` by its content |
| BAM alignments | `.bam` |
| VCF variants | `.vcf` `.gz` by its content |
| BED intervals | `.bed` `.bedgraph` `.bdg`, and `.txt` `.gz` by its content |
| GFF features | `.gff` `.gff3`, and `.txt` `.gz` by its content |
| GTF features | `.gtf`, and `.txt` `.gz` by its content |
| Newick tree | `.nwk` `.newick` `.tre` `.tree`, and `.txt` by its content |
| PDB structure | `.pdb` `.ent`, and `.txt` `.gz` by its content |
| mmCIF structure | `.mmcif` `.mcif`, and `.cif` `.gz` by its content |
| Clustal alignment | `.aln` `.clustal` `.clw`, and `.txt` by its content |
| Stockholm alignment | `.sth` `.sto` `.stk`, and `.txt` by its content |
| PHYLIP alignment | `.phy` `.phylip`, and `.txt` `.dat` by its content |
| NEXUS data | `.nex` `.nxs` `.nexus`, and `.txt` by its content |
| GCG MSF alignment | `.msf`, and `.txt` by its content |
| NBRF/PIR sequences | `.pir`, and `.txt` by its content |
| Multiple alignment (MAF) | `.maf`, and `.txt` by its content |
| Mauve alignment (XMFA) | `.xmfa`, and `.txt` by its content |
| Sequencer trace (ABIF) | `.ab1` `.abi` `.fsa` |
| 454 flowgram reads (SFF) | `.sff`, and `.gz` by its content |
| nib sequence | `.nib` |
| BCF variants | `.bcf`, and `.gz` by its content |
| CRAM alignments | `.cram` |
| BAM index | `.bai` |
| CSI index | `.csi`, and `.gz` by its content |
| Tabix index | `.tbi`, and `.gz` by its content |
| BLAT alignments (PSL) | `.psl` `.pslx`, and `.txt` `.csv` `.tsv` by its content |
| Assembly graph (GFA) | `.gfa` `.gfa2`, and `.txt` by its content |
| Genome alignment chains | `.chain`, and `.txt` by its content |
| HHsuite search result | `.hhr`, and `.txt` by its content |
| DSSP secondary structure | `.dssp`, and `.txt` by its content |
| Gene Ontology annotations | `.gaf` `.gpa` `.gpad`, and `.txt` by its content |
| MDL Molfile | `.mol`, and `.txt` by its content |
| SDF structures | `.sdf` `.sd`, and `.txt` by its content |
| Tripos MOL2 | `.mol2` |
| XYZ molecule | `.xyz`, and `.txt` by its content |
| Chemical Markup Language | `.cml`, and `.xml` by its content |
| SMILES list | `.smiles`, and `.smi` `.txt` by its content |
| InChI identifiers | `.inchi`, and `.txt` by its content |
| PQR structure | `.pqr` |
| GROMACS structure | `.gro` |
| CIF crystal structure | `.cif`, and `.txt` by its content |
| JCAMP-DX spectrum | `.jdx` `.dx` `.jcamp` `.jcm`, and `.txt` by its content |
| Mascot peak list | `.mgf`, and `.txt` by its content |
| MDL reaction | `.rxn`, and `.txt` by its content |
| ChemDraw XML sketch | `.cdxml`, and `.xml` by its content |
| Indigo KET sketch | `.ket`, and `.json` by its content |
| Maestro structure | `.mae` `.maegz`, and `.gz` by its content |
| DICOM image | `.dcm` `.dicom` |
| NIfTI volume | `.nii`, and `.hdr` `.gz` by its content |
| Analyze 7.5 volume | `.hdr` by its content |
| NRRD volume | `.nrrd` `.nhdr` |
| MetaImage volume | `.mha` `.mhd` |
| EDF biosignal recording | `.edf` |
| BDF biosignal recording | `.bdf` |
| FreeSurfer volume | `.mgh` `.mgz`, and `.gz` by its content |
| Philips PAR/REC volume | `.par` |
| AFNI volume | `.head` |
| TrackVis streamlines | `.trk` |
| MRtrix streamlines | `.tck` |
| GIFTI surface | `.gii` |
| FITS data | `.fits` `.fts`, and `.fit` `.gz` by its content |
| VOTable | `.vot` `.votable`, and `.xml` by its content |
| ROOT file | `.root` |
| ECSV table | `.ecsv`, and `.txt` `.csv` by its content |
| Orbital elements (TLE) | `.tle`, and `.txt` by its content |

## Games and emulation (149)

What the file's own header says, its checksums verified: a cartridge's or a disc's title, system, region and sizes; a save's player and place; a patch's records. What a file carries is drawn — a DS banner icon, memory card icons, a Spectrum or C64 screen, a save's screenshot, the board a chess or Go game ends on — and game archives are listed (WAD, PAK, VPK, MPQ, BSA, Godot, Ren'Py, RPG Maker). Minecraft data reads as a tree, a region file as a map of its chunks; tile maps list their layers. Nothing a file carries is run.

| format | extensions |
|---|---|
| ROM image | `.rom` |
| NES ROM | `.nes` |
| NES ROM (UNIF) | `.unf` `.unif` |
| Famicom Disk System disk | `.fds` |
| SNES ROM | `.sfc` `.smc` `.swc` `.fig` |
| Game Boy ROM | `.gb` `.gbc` `.sgb` |
| Game Boy Advance ROM | `.gba` `.agb` |
| Nintendo DS ROM | `.nds` `.dsi` `.srl` |
| Nintendo 3DS cartridge image | `.cci`, and `.3ds` by its content |
| Nintendo 3DS content (NCCH) | `.cxi` `.cfa` |
| Nintendo 3DS title (CIA) | `.cia` |
| Nintendo 64 ROM | `.n64` `.z64` `.v64` |
| Virtual Boy ROM | `.vboy`, and `.vb` by its content |
| Pokémon Mini ROM | `.min` |
| Sega Master System ROM | `.sms` `.sg` |
| Sega Game Gear ROM | `.gg` |
| Sega Mega Drive / Genesis ROM | `.gen` `.smd`, and `.md` `.bin` by its content |
| Sega 32X ROM | `.32x` |
| PC Engine / TurboGrafx-16 ROM | `.pce` `.sgx` |
| Neo Geo ROM (NEO) | `.neo` by its content |
| Neo Geo Pocket ROM | `.ngp` `.npc`, and `.ngc` by its content |
| WonderSwan ROM | `.ws` `.wsc` |
| Atari 2600 ROM | `.a26` |
| Atari 5200 ROM | `.a52` |
| Atari 7800 ROM | `.a78` |
| Atari Lynx ROM | `.lnx` |
| Atari Jaguar ROM | `.j64` `.jag` |
| ColecoVision ROM | `.col` |
| Intellivision ROM | `.int` `.itv` |
| Vectrex ROM | `.vec` |
| Odyssey² ROM | `.o2` |
| Fairchild Channel F ROM | `.chf` |
| MSX ROM | `.mx1` `.mx2`, and `.rom` by its content |
| Arduboy game package | `.arduboy` |
| CHIP-8 program | `.ch8` |
| GameCube disc | `.gcm`, and `.iso` by its content |
| Wii disc | `.iso` by its content |
| Wii WBFS disc | `.wbfs` |
| GameCube / Wii disc (RVZ, WIA) | `.rvz` `.wia` |
| GameCube / Wii disc (CISO) | `.ciso` |
| Dolphin GCZ disc | `.gcz` |
| Wii WAD package | `.wad` by its content |
| GameCube / Wii executable (DOL) | `.dol` |
| GameCube / Wii module | `.rel` |
| GameCube save | `.gci` |
| Switch homebrew (NRO) | `.nro` |
| Switch executable (NSO) | `.nso` |
| Switch package (NSP) | `.nsp` |
| Switch game card | `.xci` |
| Switch content archive | `.nca` |
| Sega CD disc | `.iso` `.bin` by its content |
| Sega Saturn disc | `.iso` `.bin` by its content |
| Dreamcast disc | `.iso` `.bin` by its content |
| Dreamcast GD-ROM index | `.gdi` |
| DiscJuggler image | `.cdi` |
| MAME compressed disc | `.chd` |
| PlayStation executable | `.psx`, and `.exe` by its content |
| PlayStation memory card | `.mcd` `.gme` `.vmp`, and `.mcr` `.mem` by its content |
| PlayStation 2 save | `.psu` `.cbs`, and `.max` by its content |
| PSP package (PBP) | `.pbp` |
| PlayStation parameters (SFO) | `.sfo` |
| Compressed PSP disc (CSO) | `.cso` |
| PlayStation package | `.pkg` by its content |
| PlayStation signed executable | `.self` `.sprx` |
| Xbox executable | `.xbe` |
| Xbox 360 package | `.bin` by its content |
| PICO-8 cartridge | `.p8` |
| PICO-8 cartridge (PNG) | `.png` by its content |
| Tape image | `.tap` by its content |
| TZX tape | `.tzx` `.cdt` |
| Snapshot | `.sna` |
| Z80 snapshot | `.z80` |
| SZX snapshot | `.szx` |
| ZX Spectrum screen | `.scr` by its content |
| ZX81 program | `.81`, and `.p` by its content |
| Commodore program | `.prg` |
| Commodore disk | `.d64` `.d71` `.d81` |
| C64 tape archive | `.t64` |
| C64 cartridge | `.crt` by its content |
| C64 GCR disk | `.g64` |
| Koala picture (C64) | `.koa` `.kla` |
| Doodle picture (C64) | `.dd`, and `.ddl` by its content |
| Amiga disk image | `.adf` |
| Amiga executable | `.exe` by its content |
| Disk image | `.dsk` |
| Doom WAD | `.wad` |
| PAK archive | `.pak` |
| Unreal Engine pak | `.pak` by its content |
| Doom 3 PK4 archive | `.pk4` |
| LÖVE game | `.love` |
| Build engine GRP | `.grp` |
| Blood RFF archive | `.rff` |
| Valve VPK archive | `.vpk` |
| Steam GCF cache | `.gcf` |
| BSP map | `.bsp` |
| Game demo | `.dem` |
| Quake / Half-Life / Source model | `.mdl` by its content |
| Quake II model | `.md2` |
| Quake III model | `.md3` |
| Blizzard MPQ archive | `.mpq` `.scx` `.sc2map` `.sc2replay` |
| Warcraft III map | `.w3x` `.w3m` |
| Warcraft III replay | `.w3g` |
| Bethesda plugin | `.esp` `.esm` `.esl` |
| Bethesda BSA archive | `.bsa` |
| Bethesda BA2 archive | `.ba2` |
| Bethesda save game | `.ess` `.fos` |
| GTA IMG archive | `.img` by its content |
| RAGE RPF archive | `.rpf` |
| Unreal package | `.uasset` `.umap` `.upk` |
| Unity asset bundle | `.unity3d` |
| Unity serialized assets | `.assets` |
| Unity package | `.unitypackage` by its content |
| Godot PCK | `.pck` |
| RPG Maker archive | `.rgssad` `.rgss2a` `.rgss3a` |
| Ren'Py archive | `.rpa` |
| GameMaker data | `.win` |
| Minecraft NBT data | `.nbt` `.mcstructure` |
| Minecraft world data | `.dat` by its content |
| Minecraft server list | `.dat` by its content |
| Minecraft player data | `.dat` by its content |
| Minecraft schematic | `.schematic` `.schem` |
| Litematica schematic | `.litematic` |
| Minecraft region | `.mca` |
| Minecraft Bedrock world | `.mcworld` `.mctemplate` |
| Minecraft Bedrock pack | `.mcpack` `.mcaddon` |
| Note Block Studio song | `.nbs` |
| Diablo II character | `.d2s` |
| Maxis package (DBPF) | `.package` |
| OpenTTD savegame | `.sav` `.scn` by its content |
| Terraria world | `.wld` |
| Pokémon save (generation 3) | `.sav` by its content |
| IPS patch | `.ips` |
| BPS patch | `.bps` |
| UPS patch | `.ups` |
| PPF disc patch | `.ppf` |
| APS patch | `.aps` |
| VCDIFF / xdelta patch | `.vcdiff` `.xdelta` `.xdelta3` |
| Cheat list | `.cht` |
| Chess games (PGN) | `.pgn` |
| Chess position | `.fen` `.epd` |
| Game record (SGF) | `.sgf` |
| Bridge deals (PBN) | `.pbn` |
| Z-machine story | `.z1` `.z2` `.z3` `.z4` `.z5` `.z6` `.z7` `.z8` |
| Blorb package | `.blorb` `.blb` `.zblorb` `.zlb` `.gblorb`, and `.glb` by its content |
| Glulx story | `.ulx` |
| TADS game | `.gam` `.t3` |
| Tiled map | `.tmj`, and `.tmx` `.json` by its content |
| Tiled tileset | `.tsj`, and `.tsx` `.json` by its content |
| LDtk project | `.ldtk` |

## Mail, messages and personal records (16)

A message as a message: subject, who wrote to whom and when, then its body and its attachments by name, type and size. The MIME tree is walked (alternatives, related pictures, forwarded messages, delivery reports, invitations, signed and encrypted parts named), headers and text are decoded in their charsets, and an HTML body is drawn sanitized: no script, no remote load, links shown and never followed. Outlook messages and TNEF open the same way; a mailbox lists its messages with their true count. Beside mail: chat and SMS exports as a table of messages, bank statements as their transactions with the stated balances and exact totals, bookmarks as their folder tree, e-reader clippings as cards.

| format | extensions |
|---|---|
| Email message | `.eml` |
| Mailbox | `.mbox` `.mbs` |
| Apple Mail message | `.emlx` |
| News article | `.nws` |
| Outlook message | `.msg` |
| Outlook template | `.oft` |
| TNEF message (winmail.dat) | `.tnef`, and `.dat` by its content |
| Browser bookmarks | `.html` `.htm` by its content |
| Chrome bookmarks | `.json` `.bak` by its content |
| WhatsApp chat | `.txt` by its content |
| Kindle clippings | `.txt` by its content |
| SMS backup | `.xml` by its content |
| OFX statement | `.ofx` `.qfx` `.qbo` |
| QIF statement | `.qif` |
| ISO 20022 bank statement | `.xml` by its content |
| SWIFT MT940 statement | `.sta` `.mt940` `.mt942` |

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
| `buck` | Starlark / Bazel |
| `tiltfile` | Starlark / Bazel |
| `snakefile` | Python source |
| `wscript` | Python source |
| `sconscript` | Python source |
| `makefile.am` | Makefile |
| `makefile.in` | Makefile |
| `kbuild` | Makefile |
| `.zlogin` | Shell script |
| `.zlogout` | Shell script |
| `.bash_logout` | Shell script |
| `.kshrc` | Shell script |
| `.cshrc` | C shell script |
| `.tcshrc` | C shell script |
| `.login` | C shell script |
| `.emacs` | Emacs Lisp |
| `.gvimrc` | Vim script |
| `_vimrc` | Vim script |
| `.exrc` | Vim script |
| `guardfile` | Ruby source |
| `capfile` | Ruby source |
| `thorfile` | Ruby source |
| `berksfile` | Ruby source |
| `fastfile` | Ruby source |
| `appfile` | Ruby source |
| `dangerfile` | Ruby source |
| `mix.lock` | Elixir |
| `rebar.config` | Erlang |
| `.justfile` | Justfile |
| `nginx.conf` | nginx configuration |
| `.htaccess` | Apache configuration |
| `httpd.conf` | Apache configuration |
| `apache2.conf` | Apache configuration |
| `caddyfile` | Caddyfile |
| `crontab` | Crontab |
| `.gitignore` | Ignore file |
| `.dockerignore` | Ignore file |
| `.npmignore` | Ignore file |
| `.eslintignore` | Ignore file |
| `.prettierignore` | Ignore file |
| `.hgignore` | Ignore file |
| `.ignore` | Ignore file |
| `.gcloudignore` | Ignore file |
| `.helmignore` | Ignore file |
| `.vscodeignore` | Ignore file |
| `.stylelintignore` | Ignore file |
| `.gitattributes` | Git attributes |
| `hosts` | Hosts file |
| `.tmux.conf` | tmux configuration |
| `tmux.conf` | tmux configuration |
| `.xresources` | X resources |
| `.xdefaults` | X resources |
| `.inputrc` | Readline configuration |
| `earthfile` | Earthfile |
| `kconfig` | Kconfig |
| `cabal.project` | Cabal package |
| `md5sums` | Checksum list |
| `sha1sums` | Checksum list |
| `sha256sums` | Checksum list |
| `sha512sums` | Checksum list |
| `b2sums` | Checksum list |
| `checksums` | Checksum list |
| `checksums.txt` | Checksum list |
| `sha256sums.txt` | Checksum list |
| `ntuser.dat` | Registry hive |
| `usrclass.dat` | Registry hive |
| `access.log` | Web server access log |
| `access_log` | Web server access log |
| `syslog` | System log |
| `feed.json` | JSON Feed |
| `sitemap.xml` | Sitemap |
| `strings.xml` | Android string resources |
| `utmp` | Login records |
| `wtmp` | Login records |
| `btmp` | Login records |
| `perf.data` | perf profile |
| `gschemas.compiled` | GVDB database |
| `thumbs.db` | Windows thumbnail cache |
| `ehthumbs.db` | Windows thumbnail cache |
| `game.unx` | GameMaker data |
| `game.ios` | GameMaker data |
| `game.droid` | GameMaker data |
| `globalgamemanagers` | Unity serialized assets |
| `level.dat` | Minecraft world data |
| `level.dat_old` | Minecraft world data |
| `servers.dat` | Minecraft server list |
| `cacerts` | Java keystore |
| `authorized_keys` | SSH authorized keys |
| `authorized_keys2` | SSH authorized keys |
| `known_hosts` | SSH known hosts |
| `ssh_known_hosts` | SSH known hosts |
| `trustdb.gpg` | GnuPG trust database |
| `gocryptfs.conf` | gocryptfs configuration |
| `winmail.dat` | TNEF message (winmail.dat) |
| `todo.txt` | todo.txt tasks |
| `done.txt` | todo.txt tasks |
| `_chat.txt` | WhatsApp chat |
| `my clippings.txt` | Kindle clippings |
