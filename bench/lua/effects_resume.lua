-- Approximation of bench/vm/effects_resume.telos. Each `given` runs its body in a
-- fresh coroutine: a handler that resumes calls coroutine.resume, and one that
-- returns without resuming abandons the coroutine (an early exit). Same operations,
-- same counts, same results; the mechanism is Lua's, not an effect system.
-- match: approx

local yield, create, resume, status = coroutine.yield, coroutine.create, coroutine.resume, coroutine.status

local function produce(count)
    local last = 0
    local i = 0
    while i < count do
        last = yield(i) -- Emit.Yield(i)
        i = i + 1
    end
    return last
end

local function search(count)
    local i = 0
    while i < count do
        yield(i) -- Probe.Look(i)
        i = i + 1
    end
    return -1
end

-- `body(arg) given summing()`: adds each value up and resumes with the running total.
local function summing(body, arg)
    local total = 0
    local co = create(body)
    local ok, value = resume(co, arg)
    while true do
        if not ok then
            error(value, 0)
        end
        if status(co) == "dead" then
            return value
        end
        total = total + value
        ok, value = resume(co, total)
    end
end

-- `body(arg) given stop_at(limit)`: ends the whole `given` with the first value at or
-- above `limit`, resuming with smaller ones.
local function stop_at(limit, body, arg)
    local co = create(body)
    local ok, value = resume(co, arg)
    while true do
        if not ok then
            error(value, 0)
        end
        if status(co) == "dead" then
            return value
        end
        if value >= limit then
            return value
        end
        ok, value = resume(co, value)
    end
end

local function main()
    local hits = 0
    local round = 0
    while round < 100 do
        hits = hits + stop_at(10, search, 100000)
        round = round + 1
    end
    return summing(produce, 50000), hits
end

return main
