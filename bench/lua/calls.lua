-- One ordinary function call per iteration, as in bench/vm/calls.telos.
-- match: same
local function inc(n)
    return n + 1
end

local function main()
    local total = 0
    local i = 0
    while i < 10000 do
        total = total + inc(i)
        i = i + 1
    end
    return total
end

return main
