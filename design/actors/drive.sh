cd "$(dirname "$0")"
node expand.mjs app.actor.telos app.telos && blood_out=../../blood/out/telos && $blood_out compile --js app.telos && bun build app.ts --external cloudflare:workers --format esm --outfile app.bundle.js >/dev/null || exit 1
ls -l app.js app.bundle.js | awk '{print $5,$9}'; gzip -c app.js | wc -c
W=../../node_modules/.bin/workerd; rm -rf disk; mkdir disk; : > app.log
c() { echo -n "$1 -> "; curl -s -m 5 --noproxy '*' http://127.0.0.1:8811$1; }
up() { $W serve app.capnp >> app.log 2>&1 & P=$!; sleep 0.8; }; down() { kill -9 $P; wait $P 2>/dev/null; echo "-- killed and restarted"; echo "-- restart" >> app.log; up; }
up
c /say/lobby/ada/hi; c /say/lobby/bob/hello; c /say/attic/eve/boo; c /history/lobby; c /history/attic
c /put/one; c /take; (c /take > late.txt) & sleep 0.3; c /put/two; wait %2 2>/dev/null; sleep 0.2; cat late.txt; c /put/three
c /play/t1/x/2; c /play/t1/x/2; c /left/t1
c /hold/12A/ada; c /hold/12A/bob; c /break/12A; sleep 0.2; c /holder/12A
down
c /history/lobby; c /take; c /left/t1; c /play/t1/o/3; c /play/t1/x/2; c /moves/t1; c /holder/12A; c /hold/12A/bob
sleep 2.5; echo "-- 2.5 s later"; c /holder/12A; c /hold/12A/bob; c /forget/12A; sleep 0.2; c /holder/12A; c /say/lobby/ada/back; c /history/lobby
kill $P; wait $P 2>/dev/null; echo "== log"; cat app.log
