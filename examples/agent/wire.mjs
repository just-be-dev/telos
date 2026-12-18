export const str = v => ({t:'string',v})
export const variant = (named,tag,...fields)=>({t:'variant',named,tag,fields})
export function objectSchema(keys,inputs) {
  return {type:'object',properties:Object.fromEntries(keys.map((k,i)=>[k,inputs[i].schema])),
    required:keys,additionalProperties:false}
}
export function exact(obj,keys) {
  if (!obj || typeof obj !== 'object' || Array.isArray(obj) ||
      Object.keys(obj).length !== keys.length || !keys.every(k=>Object.hasOwn(obj,k))) {
    throw Error('Expected exactly these fields: '+keys.join(', '))
  }
}
function check(valid,expected) {
  if (!valid) throw TypeError('Expected '+expected)
}
export function codec(type,types,stack=[]) {
  const nested = t=>codec(t,types,stack)
  switch (type.kind) {
    case 'unit': return {schema:{type:'null'},encode(x){check(x===null,'null'); return {t:'unit'}}}
    case 'string':
    case 'bool':
    case 'int':
    case 'float': {
      const kind = type.kind
      const json = {string:'string',bool:'boolean',int:'integer',float:'number'}[kind]
      const schema = {type:json}
      if (kind==='int') Object.assign(schema,{minimum:Number.MIN_SAFE_INTEGER,maximum:Number.MAX_SAFE_INTEGER})
      return {schema, encode(x){
        check(kind==='int' ? Number.isSafeInteger(x) : kind==='float' ? Number.isFinite(x) : typeof x===json,json)
        return {t:kind,v:typeof x==='number' ? String(x) : x}
      }}
    }
    case 'list': {
      const item = nested(type.item)
      return {schema:{type:'array',items:item.schema},encode(x){
        check(Array.isArray(x),'list')
        return {t:'list',items:x.map(y=>item.encode(y))}
      }}
    }
    case 'tuple': {
      const items = type.items.map(nested)
      return {schema:tupleSchema(items),encode:x=>({t:'tuple',items:encodeItems(x,items)})}
    }
    case 'named': {
      const def = types[type.ref]
      if (def?.kind!=='union' || type.args.length || stack.includes(type.ref)) break
      const choices = def.alternatives.map(a=>({
        ...a, items:a.fields.map(f=>codec(f.type,types,[...stack,type.ref]))
      }))
      return {schema:{oneOf:choices.map(a=>objectSchema(['tag','fields'],[
        {schema:{const:a.name}},{schema:tupleSchema(a.items)}
      ]))},encode(x){
        exact(x,['tag','fields'])
        const alt = choices.find(a=>a.name===x.tag)
        check(alt,type.ref)
        return variant(alt.owner,alt.name,...encodeItems(x.fields,alt.items))
      }}
    }
  }
  throw Error('Unsupported tool type '+JSON.stringify(type))
}
function tupleSchema(items) {
  return {type:'array',...(items.length ? {prefixItems:items.map(i=>i.schema)} : {}),
    minItems:items.length,maxItems:items.length}
}
function encodeItems(x,items) {
  check(Array.isArray(x) && x.length===items.length,'tuple of length '+items.length)
  return items.map((c,i)=>c.encode(x[i]))
}
export function decode(x) {
  switch(x.t) {
    case 'string': case 'bool': return x.v
    case 'unit': return null
    case 'int': check(Number.isSafeInteger(Number(x.v)),'safe integer'); return Number(x.v)
    case 'float': return Number(x.v)
    case 'list': case 'tuple': return x.items.map(decode)
    case 'variant': return {tag:x.tag,fields:x.fields.map(decode)}
    default: throw Error('Unknown value '+x.t)
  }
}
