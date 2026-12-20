-- Port of bench/vm/tail_rec.telos: self and mutual tail recursion with accumulators.
-- Lua guarantees proper tail calls for `return f(...)`, so the stack stays bounded
-- as in Telos. The largest value, 500000500000, fits in 64 bits.
-- match: same

local function sum_to(n, acc)
    if n == 0 then
        return acc
    end
    return sum_to(n - 1, acc + n)
end

local is_odd

local function is_even(n)
    if n == 0 then
        return true
    end
    return is_odd(n - 1)
end

function is_odd(n)
    if n == 0 then
        return false
    end
    return is_even(n - 1)
end

local function main()
    return sum_to(1000000, 0), is_even(200000)
end

return main
