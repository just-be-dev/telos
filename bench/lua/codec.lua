-- Port of bench/vm/codec.telos: encode 300 tool-call records to Json values and
-- decode them back, with the algorithms of std/codec's derived codecs. Json values
-- are tagged tables ({ "Integer", n }, { "Text", s }, { "Array", items },
-- { "Object", entries } with entries { key, json } in order; Null a constant).
-- Encoding writes record fields and variant tags in the order Telos does (sorted by
-- name) and builds an object's entries by prepending each field, as std/codec's row
-- recursion does (the copy itself is table.move). Decoding follows std/codec: for
-- each field, take_field scans every entry (rejecting a duplicate or a missing
-- field) and builds the remaining entries; leftovers are rejected; a variant tries
-- each tag in turn. A Result is the decoded value or { decode_error = reason };
-- records and variants are tables; equality is a field-by-field comparison as
-- Telos's derived equality does.
-- match: ported

local NULL = { "Null" }
local DONE = { "Done" }

local function prepend(items, item)
    local out = { item }
    table.move(items, 1, #items, 2, out)
    return out
end

local function decode_error(reason)
    return nil, { decode_error = reason }
end

-- Encoders -------------------------------------------------------------------------

local function encode_text(s)
    return { "Text", s }
end

local function encode_int(n)
    return { "Integer", n }
end

local function encode_action(a)
    local tag = a[1]
    if tag == "Done" then
        return { "Object", { { "Done", NULL } } }
    elseif tag == "Fetch" then
        return { "Object", { { "Fetch", { "Array", { encode_int(a[2]), encode_text(a[3]) } } } } }
    end
    return { "Object", { { "Search", encode_text(a[2]) } } }
end

local function encode_retry(retry)
    if retry == nil then
        return { "Array", {} }
    end
    return { "Array", { encode_int(retry) } }
end

local function encode_tags(tags)
    local xs = {}
    for i = 1, #tags do
        xs[i] = encode_text(tags[i])
    end
    return { "Array", xs }
end

-- Fields in sorted order (action, id, name, retry, tags); each one prepended to the
-- entries of the fields after it.
local function encode_call(c)
    local entries = prepend({}, { "tags", encode_tags(c.tags) })
    entries = prepend(entries, { "retry", encode_retry(c.retry) })
    entries = prepend(entries, { "name", encode_text(c.name) })
    entries = prepend(entries, { "id", encode_int(c.id) })
    entries = prepend(entries, { "action", encode_action(c.action) })
    return { "Object", entries }
end

-- Decoders -------------------------------------------------------------------------

local function decode_text(v)
    if v[1] == "Text" then
        return v[2]
    end
    return decode_error("expected string")
end

local function decode_int(v)
    if v[1] == "Integer" then
        return v[2]
    end
    return decode_error("expected integer")
end

local function decode_unit(v)
    if v == NULL then
        return true
    end
    return decode_error("expected null")
end

local function decode_fetch(v)
    if v[1] == "Array" and #v[2] == 2 then
        local xs = v[2]
        local id, err = decode_int(xs[1])
        if err then
            return nil, err
        end
        local url
        url, err = decode_text(xs[2])
        if err then
            return nil, err
        end
        return { "Fetch", id, url }
    end
    return decode_error("expected an array of length 2")
end

-- Externally tagged: one property whose key is the tag, tried in order.
local function decode_action(v)
    if v[1] ~= "Object" or #v[2] ~= 1 then
        return decode_error("expected a single tagged property")
    end
    local tag, part = v[2][1][1], v[2][1][2]
    if tag == "Done" then
        local _, err = decode_unit(part)
        if err then
            return nil, err
        end
        return DONE
    elseif tag == "Fetch" then
        return decode_fetch(part)
    elseif tag == "Search" then
        local query, err = decode_text(part)
        if err then
            return nil, err
        end
        return { "Search", query }
    end
    return decode_error("unknown tag")
end

local function decode_retry(v)
    if v[1] == "Array" then
        local n = #v[2]
        if n == 0 then
            return nil
        elseif n == 1 then
            return decode_int(v[2][1])
        end
    end
    return decode_error("expected a zero- or one-element array")
end

local function decode_tags(v)
    if v[1] ~= "Array" then
        return decode_error("expected array")
    end
    local xs, out = v[2], {}
    for i = 1, #xs do
        local s, err = decode_text(xs[i])
        if err then
            return nil, err
        end
        out[i] = s
    end
    return out
end

-- The value of field `key` and the other entries, as std/codec's take_field.
local function take_field(key, fields)
    local found
    for i = 1, #fields do
        if fields[i][1] == key then
            if found ~= nil then
                return decode_error("duplicate field " .. key)
            end
            found = fields[i][2]
        end
    end
    if found == nil then
        return decode_error("missing field " .. key)
    end
    local tail, n = {}, 0
    for i = 1, #fields do
        local entry = fields[i]
        if entry[1] ~= key then
            n = n + 1
            tail[n] = entry
        end
    end
    return { found, tail }
end

local function decode_call(v)
    if v[1] ~= "Object" then
        return decode_error("expected object")
    end
    local fields = v[2]
    local taken, err, action, id, name, retry, tags
    taken, err = take_field("action", fields)
    if err then return nil, err end
    action, err = decode_action(taken[1])
    if err then return nil, err end
    taken, err = take_field("id", taken[2])
    if err then return nil, err end
    id, err = decode_int(taken[1])
    if err then return nil, err end
    taken, err = take_field("name", taken[2])
    if err then return nil, err end
    name, err = decode_text(taken[1])
    if err then return nil, err end
    taken, err = take_field("retry", taken[2])
    if err then return nil, err end
    retry, err = decode_retry(taken[1])
    if err then return nil, err end
    taken, err = take_field("tags", taken[2])
    if err then return nil, err end
    tags, err = decode_tags(taken[1])
    if err then return nil, err end
    if #taken[2] ~= 0 then
        return decode_error("unexpected field")
    end
    return { id = id, name = name, tags = tags, action = action, retry = retry }
end

-- Equality -------------------------------------------------------------------------

local function equal_action(a, b)
    if a[1] ~= b[1] then
        return false
    elseif a[1] == "Fetch" then
        return a[2] == b[2] and a[3] == b[3]
    elseif a[1] == "Search" then
        return a[2] == b[2]
    end
    return true
end

local function equal_tags(a, b)
    if #a ~= #b then
        return false
    end
    for i = 1, #a do
        if a[i] ~= b[i] then
            return false
        end
    end
    return true
end

local function equal_call(a, b)
    return equal_action(a.action, b.action)
        and a.id == b.id
        and a.name == b.name
        and a.retry == b.retry
        and equal_tags(a.tags, b.tags)
end

-- The workload ---------------------------------------------------------------------

local function call(i)
    local slot = i % 9
    local shard = i % 4
    local action
    local r = i % 3
    if r == 0 then
        action = { "Search", "query " .. i }
    elseif r == 1 then
        action = { "Fetch", i, "https://example.com/" .. i }
    else
        action = DONE
    end
    local retry = nil
    if i % 2 == 0 then
        retry = i
    end
    return { id = i, name = "tool-" .. slot, tags = { "a", "b" .. shard }, action = action, retry = retry }
end

local function back(v)
    local c, err = decode_call(v)
    return c or err
end

local function map(items, transform)
    local out = {}
    for i = 1, #items do
        out[i] = transform(items[i])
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

local function main()
    local calls = {}
    for i = 0, 299 do
        calls[i + 1] = call(i)
    end
    local encoded = map(calls, function(c)
        return encode_call(c)
    end)
    local decoded = map(encoded, back)
    local ok = count_where(decoded, function(r)
        return r.decode_error == nil
    end)
    -- iterate.zip pairs the lists item by item; the test sees both.
    local mismatched = 0
    for i = 1, #calls do
        local c, r = calls[i], decoded[i]
        if r.decode_error ~= nil or not equal_call(c, r) then
            mismatched = mismatched + 1
        end
    end
    return #encoded, ok, mismatched
end

return main
