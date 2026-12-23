#!/usr/bin/env bash
# Compare how `telos check` and out/check read files, resolve modules and take flags: standard output
# and exit status on symbolic links, odd paths, unreadable files, standard input and several files.
#   blood build telos.check.main -o out/check && bash tools/parity_cli.sh
# Diagnostics as Rust prints them (differences/messages.md).
export TELOS_AS_RUST=1
HERE=$(cd "$(dirname "$0")/.." && pwd)
B=$HERE/out/check; R=$HERE/../target/release/telos
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
mkdir -p "$W"/a/b/sub "$W"/out; cd "$W" || exit 1
printf 'import lib\nimport sub/x\nfn main() { lib.f() + x.g() }\n' > a/b/main.telos
printf 'pub fn f() { 1 }\n' > a/b/lib.telos; printf 'pub fn g() { 2 }\n' > a/b/sub/x.telos
printf 'import link\nfn main() { link.f() }\n' > a/b/l.telos; printf 'pub fn f() { 1 }\n' > out/link.telos; ln -s ../../out/link.telos a/b/link.telos
printf 'import inlink\nfn main() { inlink.f() }\n' > a/b/l2.telos; ln -s lib.telos a/b/inlink.telos
printf 'import dang\n' > a/b/l3.telos; ln -s nowhere a/b/dang.telos
printf 'import dir\n' > a/b/l4.telos; mkdir a/b/dir.telos
printf 'import bad\n' > a/b/l5.telos; printf 'fn f() { "\xff" }' > a/b/bad.telos
printf 'import l6\nfn main() { 1 }\n' > a/b/l6.telos
printf 'fn main() { 1 }\n' > a/b/x.y.telos; cp a/b/x.y.telos a/b/noext; cp a/b/x.y.telos a/b/.telos; cp a/b/x.y.telos ./-dash.telos
printf 'import lib\nfn main() { x }\nfn main() { lib.g }' > a/b/e.telos
printf 'import lib\nfn main() { lib.f(1) + "a" }\n' > a/b/ty.telos
printf 'fn main() { nope }\n' > a/b/u.telos; : > a/b/empty.telos; ln -s a/b lnk
printf '\xef\xbb\xbffn main() { 1 }\n' > a/b/bom.telos; printf 'fn main() {\r\n  nope\r\n}\r\n' > a/b/crlf.telos
bad=0; n=0
t() { n=$((n+1)); r=$(cd "$D"; "$R" check "$@" 2>/dev/null <"$W/in"; echo "[$?]"); b=$(cd "$D"; "$B" "$@" 2>/dev/null <"$W/in"; echo "[$?]"); if [ "$r" != "$b" ]; then bad=$((bad+1)); echo "== $D: $*"; echo "$r"; echo "-- blood"; echo "$b"; fi; }
printf 'import a/b/lib\nfn main() { lib.f() }\n' > in
D=.; for f in a/b/*.telos ./a/b/main.telos a//b//main.telos a/b/./main.telos a/b/.//./main.telos a/../a/b/main.telos "$W"/a/b/main.telos "/$W"/a/b/main.telos lnk/main.telos lnk/l.telos lnk/../b/main.telos a/b/noext a/b/.telos a/b/missing.telos a/b a/b/main.telos/ a/b/main.telos/x nodir/x.telos - "" ./-; do t --types "$f"; done
D=a/b; for f in main.telos ./main.telos l.telos l2.telos l3.telos l4.telos l5.telos l6.telos x.y.telos noext - e.telos ty.telos ../b/main.telos; do t --types $f; t $f; done
D=a/b/sub; t ../main.telos; t --types ../ty.telos
D=.; t; t --; t -x; t --typ a/b/u.telos; t -- -dash.telos; t -dash.telos; t ./-dash.telos; t - -; t a/b/u.telos a/b/x.y.telos --types a/b/lib.telos; t a/b/x.y.telos --allow-incomplete a/b/lib.telos; t a/b/missing a/b/x.y.telos; t --types -- a/b/lib.telos; t -- --types
printf 'fn f(' > in; t -; printf '\xff' > in; t -; : > in; t --types -
echo "cases $n, different $bad"; [ $bad = 0 ]
