-- Port of bench/vm/lists.telos with the algorithms of std/list and std/iterate:
-- map calls its function once per item in order; sort is std's bottom-up stable merge
-- sort calling a `less` closure; partition computes every verdict first, then fills
-- the kept and the other items; fold and sum call their step closure per item.
-- Container plumbing uses Lua tables directly: appending grows the table (std's map
-- grows a buffer by doubling), and each merge pass writes a fresh table (std copies
-- the list, then overwrites every slot); partition needs no count of kept items to
-- size its results. Lists are 1-based tables here.
-- match: same

local function map_range(first, last, transform)
    local out, n = {}, 0
    for i = first, last do
        n = n + 1
        out[n] = transform(i)
    end
    return out
end

local function map(items, transform)
    local out = {}
    for i = 1, #items do
        out[i] = transform(items[i])
    end
    return out
end

local min = math.min

local function sort_by(items, less)
    local n = #items
    local source = items
    local width = 1
    while width < n do
        local target = {}
        local low = 0
        while low < n do
            local middle = min(low + width, n)
            local high = min(low + 2 * width, n)
            local i, j, k = low, middle, low
            while k < high do
                local take_left = i < middle
                if take_left and j < high then
                    take_left = less(source[j + 1], source[i + 1]) == false
                end
                if take_left then
                    target[k + 1] = source[i + 1]
                    i = i + 1
                else
                    target[k + 1] = source[j + 1]
                    j = j + 1
                end
                k = k + 1
            end
            low = high
        end
        source = target
        width = width * 2
    end
    return source
end

local function sort(numbers)
    return sort_by(numbers, function(a, b)
        return a < b
    end)
end

local function partition(items, keep)
    local verdicts = map(items, keep)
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

local function fold(items, initial, step)
    local acc = initial
    for i = 1, #items do
        acc = step(acc, items[i])
    end
    return acc
end

local function sum(items)
    return fold(items, 0, function(total, n)
        return total + n
    end)
end

local function main()
    local squares = map_range(0, 4999, function(n)
        return n * n
    end)
    local descending = map_range(0, 4999, function(n)
        return 4999 - n
    end)
    local sorted = sort(descending)
    local evens = partition(squares, function(n)
        return n % 2 == 0
    end)
    local total = fold(squares, 0, function(acc, n)
        return acc + n
    end)
    return #sorted, #evens, total, sum(evens)
end

return main
