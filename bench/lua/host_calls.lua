-- Approximation of bench/vm/host_calls.telos. The harness is the host: with the Host
-- grant it runs `main` in a coroutine and answers every yielded `Host.Inc(n)` with
-- n + 1, as telos-bench answers each suspended request from Rust. In Lua both sides
-- are Lua code in one state, so a request is a coroutine switch, not a VM exit.
-- match: approx

local yield = coroutine.yield

local function main()
    local total = 0
    local i = 0
    while i < 10000 do
        total = total + yield("Host", "Inc", i)
        i = i + 1
    end
    return total
end

return main
