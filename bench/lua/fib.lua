-- Port of bench/vm/fib.telos: non-tail recursion, naive Fibonacci (about 150k calls).
-- match: same

local function fib(n)
    if n < 2 then
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

local function main()
    return fib(25)
end

return main
