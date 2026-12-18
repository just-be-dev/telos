import { isDeepStrictEqual } from 'node:util'
import { vm, compile } from './vm.mjs'
import { variant, str, decode, exact, codec } from './wire.mjs'

function transcript(list, tools) {
  const messages = []
  for (const item of list.items) {
    const [first,second] = item.fields
    if (item.tag==='User') messages.push({role:'user',content:first.v})
    else if (item.tag==='Assistant') {
      const [id,req] = first.fields
      const name = req.tag.slice('Request'.length)
      const tool = tools.get(name)
      const args = Object.fromEntries(tool.keys.map((k,i)=>[k,decode(req.fields[i])]))
      messages.push({role:'assistant',id:id.v,name,args})
    } else {
      const call = messages.at(-1)
      if (call.id!==first.v || second.tag!==tools.get(call.name).result) throw Error('Mismatched observation')
      messages.push({role:'tool',id:first.v,name:call.name,result:decode(second.fields[0])})
    }
  }
  return messages
}

function response(json,tools,seen) {
  const x = JSON.parse(json)
  if (x && Object.hasOwn(x,'answer')) {
    exact(x,['answer'])
    if (typeof x.answer!=='string') throw Error('Invalid answer')
    return variant('Response','Answer',str(x.answer))
  }
  exact(x,['id','name','args'])
  if (typeof x.id!=='string' || !x.id.trim() || seen.has(x.id)) throw Error('Invalid or duplicate call ID')
  const tool = tools.get(x.name)
  if (!tool) throw Error('Unknown tool')
  exact(x.args,tool.keys)
  const args = tool.inputs.map((c,i)=>c.encode(x.args[tool.keys[i]]))
  seen.add(x.id)
  return variant('Response','Call',str(x.id),variant('ToolRequest',tool.request,...args))
}

// A provider consumes JSON and returns JSON. Scripts can compute their next
// reply from the same transcript that a remote provider would see.
export function scripted(...steps) {
  let index = 0
  return async json => {
    if (index===steps.length) throw Error('Provider script exhausted')
    const step = steps[index++]
    return JSON.stringify(typeof step==='function' ? await step(JSON.parse(json)) : step)
  }
}

export async function run(agent, {prompt,turns=20,provider,handlers={},journal=[],replay=false,signal}) {
  if (typeof prompt!=='string' || !Number.isSafeInteger(turns) || turns<0) throw Error('Invalid run parameters')
  const v = vm()
  const {programSource,tools,entry,schemas} = agent
  const program = compile(v,programSource)
  const capabilities = entry.entries[0].requires
  const {execution} = v('start',{program,entry:'run_agent',args:[str(prompt),{t:'int',v:String(turns)}],capabilities})
  let cursor = 0
  const seen = new Set()
  async function answer({effect,op,args}) {
    if (effect==='Model' && op==='Generate') {
      const messages = transcript(args[0],tools)
      const json = await provider(JSON.stringify({messages,tools:schemas}),{signal})
      return response(json,tools,seen)
    }
    const handler = Object.hasOwn(handlers,effect) && handlers[effect]
    if (!handler || !Object.hasOwn(handler,op)) throw Error('Missing capability '+effect+'.'+op)
    const operation = entry.effects[effect].operations.find(x=>x.name===op)
    const output = codec(operation.answer,entry.types)
    return output.encode(await handler[op](...args.map(decode)))
  }
  try {
    for (;;) {
      signal?.throwIfAborted()
      const step = v('step',{execution,budget:1000000})
      if (step.status==='paused') throw Error('VM step budget exhausted')
      if (step.status==='done') {
        if (cursor!==journal.length) throw Error('Unused journal entries')
        const {tag,fields} = decode(step.value)
        return tag==='Ok' ? {answer:fields[0]} : {error:fields[0].tag}
      }
      if (step.status!=='suspended') throw Error('Unexpected status '+step.status)
      const {request,token} = step
      let value
      if (replay) {
        const recorded = journal[cursor]
        if (!recorded || !isDeepStrictEqual(recorded.request,request)) throw Error('Replay diverged at '+cursor)
        value = recorded.value
      } else {
        if (cursor!==journal.length) throw Error('Recording requires an empty journal')
        value = await answer(request)
      }
      v('complete',{execution,token,answer:value})
      if (!replay) journal.push({request,value})
      cursor++
    }
  } finally {
    v('abandon',{execution})
    v('drop_program',{program})
  }
}
