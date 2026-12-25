cd "$(dirname "$0")"; node expand.mjs $1.actor.telos $1.telos && ../../blood/out/telos ${2:-run} $1.telos
