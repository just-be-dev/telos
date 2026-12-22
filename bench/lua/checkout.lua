-- Port of bench/vm/checkout.telos: price 400 carts, with the algorithms of the std
-- functions it calls (result.traverse stops at the first error; iterate.maximum and
-- iterate.sum fold with a closure; filter-then-count calls its test per item;
-- partition computes every verdict first; string.join concatenates part by part).
-- Telos features become their Lua idioms: the Catalog handler installed with `given`
-- is a function the body calls through an upvalue (the handler only answers, so this
-- is the same work minus effect dispatch); an error is a returned (nil, error) pair
-- and matching the result a test of it; tuples and errors are tables; `?? None` is nil.
-- match: ported

local catalog -- the installed Catalog handler (`given shop()`)

local function shop(name)
    if name == "apple" then
        return 40
    elseif name == "bread" then
        return 250
    elseif name == "tea" then
        return 475
    elseif name == "milk" then
        return 120
    elseif name == "rice" then
        return 310
    end
    return nil
end

local function line_cost(line)
    local name, quantity = line[1], line[2]
    if quantity <= 0 then
        return nil, { "BadQuantity", name, quantity }
    end
    local price = catalog(name)
    if price == nil then
        return nil, { "UnknownItem", name }
    end
    return price * quantity
end

local function traverse(items, f)
    local out = {}
    for i = 1, #items do
        local value, err = f(items[i])
        if err ~= nil then
            return nil, err
        end
        out[i] = value
    end
    return out
end

local function fold(items, initial, step)
    local acc = initial
    for i = 1, #items do
        acc = step(acc, items[i])
    end
    return acc
end

local function maximum(items)
    return fold(items, nil, function(best, n)
        if best ~= nil and best > n then
            return best
        end
        return n
    end)
end

local function sum(items)
    return fold(items, 0, function(total, n)
        return total + n
    end)
end

local function join(parts, separator)
    local out = ""
    local started = false
    for i = 1, #parts do
        if started then
            out = out .. separator .. parts[i]
        else
            out = parts[i]
            started = true
        end
    end
    return out
end

local function money(cents)
    local whole = cents // 100
    local rest = cents % 100
    local pad = rest < 10 and "0" or ""
    return whole .. "." .. pad .. rest
end

local function checkout(cart)
    local costs, err = traverse(cart, line_cost)
    if err ~= nil then
        if err[1] == "UnknownItem" then
            return "no such item: " .. err[2]
        end
        return "cannot buy " .. err[3] .. " of " .. err[2]
    end
    local largest = maximum(costs)
    local summary = largest ~= nil and money(largest) or "nothing"
    local total = money(sum(costs))
    return join({ "total " .. total, "largest line " .. summary }, "; ")
end

local function item(k)
    local r = k % 7
    if r == 0 then
        return "apple"
    elseif r == 1 then
        return "bread"
    elseif r == 2 then
        return "tea"
    elseif r == 3 then
        return "milk"
    elseif r == 4 then
        return "rice"
    elseif r == 5 then
        return "apple"
    end
    return k % 5 == 0 and "cake" or "tea"
end

local function cart(seed)
    local out = {}
    for i = 0, seed % 8 do
        out[i + 1] = { item(seed + i), (seed * 3 + i) % 4 - (seed % 23 == 0 and 1 or 0) }
    end
    return out
end

local function count_where(items, keep)
    local n = 0
    for i = 1, #items do
        if keep(items[i]) then
            n = n + 1
        end
    end
    return n
end

local function partition(items, keep)
    local verdicts = {}
    for i = 1, #items do
        verdicts[i] = keep(items[i])
    end
    local yes, no = {}, {}
    local y = 0
    for i = 1, #items do
        if verdicts[i] then
            y = y + 1
            yes[y] = items[i]
        else
            no[i - y] = items[i]
        end
    end
    return yes, no
end

local function main()
    local outer = catalog
    catalog = shop
    local receipts = {}
    for seed = 0, 399 do
        receipts[seed + 1] = checkout(cart(seed))
    end
    catalog = outer
    local missing = count_where(receipts, function(r)
        return r == "no such item: cake"
    end)
    local empty = partition(receipts, function(r)
        return r == "total 0.00; largest line nothing"
    end)
    return #receipts, missing, #empty, receipts[4] or ""
end

return main
