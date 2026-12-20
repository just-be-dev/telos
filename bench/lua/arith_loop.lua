-- Port of bench/vm/arith_loop.telos: a `while` loop over locals doing Int arithmetic
-- and comparisons. `%` here has only non-negative operands, where Lua's floored `%`
-- and Telos's truncating `%` agree; no value leaves the 64-bit range.
-- match: same

local function main()
    local total = 0
    local i = 0
    while i < 1000000 do
        total = total + (i * 7 + 3) % 5
        i = i + 1
    end
    return total
end

return main
