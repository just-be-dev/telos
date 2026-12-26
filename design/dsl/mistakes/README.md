# Mistakes

The same mistake with the built-in construct and with the library. `m-` and `l-` are machines, `a-` (checked with the
`actors` branch) and `b-` are actors. The libraries' ones need `machine.telos` and `actor.telos` beside them:

    cp ../machine.telos ../actor.telos . && telos check l-missing.telos
