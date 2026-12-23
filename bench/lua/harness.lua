-- Times one Lua port of a bench/vm workload the way scripts/bench-vm.ts times the Telos
-- original: compile and load once (untimed), run once and check the printed result,
-- warm up, then time repeated executions of `main` alone.
--
--   lua bench/lua/harness.lua check PORT EXPECT [GRANT...]
--   lua bench/lua/harness.lua time PORT EXPECT WARMUP_S TIME_S MIN_RUNS MAX_RUNS [GRANT...]
--
-- PORT is a file returning the workload's `main`. EXPECT is the `// expect:` header of
-- the Telos original; the run fails (exit 1) unless `main` produces exactly that text.
-- GRANTs name effects the host answers: `main` then runs in a coroutine, and every
-- `coroutine.yield(EFFECT, OP, n)` reaching the harness is answered with `n + 1`, as
-- blood/cli/bench.blood answers host requests.
--
-- Each sample is the process CPU time (user + system) of one execution, read with
-- os.clock(), which is clock(3): getrusage(RUSAGE_SELF) user + system time on macOS
-- and CLOCK_PROCESS_CPUTIME_ID on Linux, the same figure
-- blood/cli/bench.blood reads. The garbage collector stays in its default mode; nothing is collected
-- by the harness between samples. Prints one JSON object on stdout.

local mode, port, expect = arg[1], arg[2], arg[3]

local function fail(message)
    io.stderr:write("harness: ", message, "\n")
    os.exit(1)
end

if (mode ~= "check" and mode ~= "time") or not port or not expect then
    fail("usage: lua harness.lua check|time PORT EXPECT [WARMUP_S TIME_S MIN_RUNS MAX_RUNS] [GRANT...]")
end
-- Stock PUC Lua only: LuaJIT defines `jit`, and its numbers differ.
if jit ~= nil then
    fail("this is LuaJIT (" .. tostring(jit.version) .. "); the comparison is against stock PUC Lua")
end

local warmup, budget, min_runs, max_runs = 0, 0, 0, 0
local first_grant = 4
if mode == "time" then
    warmup, budget = tonumber(arg[4]), tonumber(arg[5])
    min_runs, max_runs = math.tointeger(tonumber(arg[6])), math.tointeger(tonumber(arg[7]))
    if not (warmup and budget and min_runs and max_runs) or max_runs < min_runs or max_runs < 1 then
        fail("bad sampling settings")
    end
    first_grant = 8
end
local grants = {}
for i = first_grant, #arg do
    grants[arg[i]] = true
end

-- The printed form of a result, as `telos run` prints it: Ints in decimal, Bools,
-- Strings quoted, several values as a tuple. A Float fails: every workload result
-- is an Int, so a Float means an operation left integer arithmetic.
local function show(value)
    local t = math.type(value)
    if t == "integer" then
        return tostring(value)
    elseif t == "float" then
        fail("result " .. tostring(value) .. " is a float, not an Int")
    elseif type(value) == "boolean" then
        return tostring(value)
    elseif type(value) == "string" then
        if value:find('[%c"\\]') then
            fail("result string needs escaping: " .. value)
        end
        return '"' .. value .. '"'
    end
    fail("cannot print a result of type " .. type(value))
end

local function show_all(...)
    local n = select("#", ...)
    if n == 1 then
        return show((...))
    end
    local parts = {}
    for i = 1, n do
        parts[i] = show((select(i, ...)))
    end
    return "(" .. table.concat(parts, ", ") .. ")"
end

-- Compile and load: untimed.
local chunk, err = loadfile(port, "t")
if not chunk then
    fail(err)
end
local main = chunk()
if type(main) ~= "function" then
    fail(port .. " must return its main function")
end

-- One execution. With grants, `main` runs in a coroutine and the harness is its host.
local run
if next(grants) == nil then
    run = main
else
    local create, resume, status = coroutine.create, coroutine.resume, coroutine.status
    -- Answers requests until `main` returns (a tail call per request: no allocation).
    local function answer(co, ok, ...)
        if not ok then
            error((...), 0)
        end
        if status(co) == "dead" then
            return ...
        end
        local effect, op, n = ...
        if not grants[effect] or math.type(n) ~= "integer" then
            error("unexpected host request " .. tostring(effect) .. "." .. tostring(op), 0)
        end
        return answer(co, resume(co, n + 1))
    end
    run = function()
        local co = create(main)
        return answer(co, resume(co))
    end
end

-- Verify before any timing.
local got = show_all(run())
if got ~= expect then
    fail("expected " .. expect .. " but got " .. got)
end
if mode == "check" then
    io.write(string.format('{"result":%q}\n', got))
    return
end

local clock = os.clock

local warm = 0
local warm_until = clock() + warmup
while warm < 1 or clock() < warm_until do
    run()
    warm = warm + 1
end

local samples = {}
local began = clock()
while #samples < max_runs and (#samples < min_runs or clock() - began < budget) do
    local c0 = clock()
    run()
    local c1 = clock()
    samples[#samples + 1] = string.format("%d", math.floor((c1 - c0) * 1e9 + 0.5))
end

io.write(string.format(
    '{"version":%q,"result":%q,"warmup_runs":%d,"cpu_ns":[%s]}\n',
    _VERSION,
    got,
    warm,
    table.concat(samples, ",")
))
