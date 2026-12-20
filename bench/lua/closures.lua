-- Port of bench/vm/closures.telos: creating and calling closures (captured adders,
-- composition, a higher-order loop).
-- match: same

local function adder(k)
    return function(x)
        return x + k
    end
end

local function compose(f, g)
    return function(x)
        return g(f(x))
    end
end

local function rep(times, f, start)
    local acc = start
    local i = 0
    while i < times do
        acc = f(acc)
        i = i + 1
    end
    return acc
end

local function main()
    local total = 0
    local round = 0
    while round < 2000 do
        local step = compose(adder(round), adder(0 - round))
        total = total + rep(50, step, 0)
        round = round + 1
    end
    return total
end

return main
