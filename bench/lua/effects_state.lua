-- Approximation of bench/vm/effects_state.telos. Lua has no effect handlers; the
-- closest general mechanism is a coroutine: the body yields each `Counter.Next`
-- request and the handler, which owns the state, resumes it with the answer. Lua
-- would run this faster as a plain closure call (the handler is tail-resumptive),
-- which is what `closures` measures; this port keeps the control transfer.
-- match: approx

local yield, create, resume, status = coroutine.yield, coroutine.create, coroutine.resume, coroutine.status

local function drain(count)
    local total = 0
    local i = 0
    while i < count do
        total = total + yield("Next")
        i = i + 1
    end
    return total
end

-- `body(...) given counting_from(start)`.
local function counting_from(start, body, ...)
    local current = start
    local co = create(body)
    local ok, request = resume(co, ...)
    while true do
        if not ok then
            error(request, 0)
        end
        if status(co) == "dead" then
            return request
        end
        local value = current
        current = current + 1
        ok, request = resume(co, value)
    end
end

local function main()
    return counting_from(1, drain, 100000)
end

return main
