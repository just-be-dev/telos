import { readFileSync } from 'node:fs'
import { compile, vm } from './vm.mjs'
import { codec, objectSchema } from './wire.mjs'

const core = readFileSync(new URL('agent.telos', import.meta.url), 'utf8')
const apply = (name, args) => args.length ? name + '(' + args.join(', ') + ')' : name

// Specialize the existential pair as two closed sums. The request constructor
// determines which answer constructor the checked dispatcher must produce.
export function build({source, effect, given = '', descriptions = {}}) {
  if (!/^[A-Z][A-Za-z0-9_]*$/.test(effect)) throw Error('Invalid effect name')
  const v = vm()
  const probe = compile(v, source + '\nfn reflect_tools() -> Unit requires ' + effect + ' { () }')
  const {contract} = v('contract', {program:probe, entries:['reflect_tools']})
  const {effects,types} = contract
  const ops = effects[effect].operations
  if (!ops.length || effects[effect].type_params.length) throw Error('Expected a concrete tool interface')
  const tools = new Map()
  const requests = [], results = [], clauses = []
  for (const op of ops) {
    const {name, params} = op
    if (tools.has(name)) throw Error('Ambiguous tool ' + name)
    const keys = params.map((p,i)=>p.name ?? 'arg'+i)
    if (new Set(keys).size !== keys.length) throw Error('Duplicate argument name')
    const inputs = params.map(p=>codec(p.type,types))
    const output = codec(op.answer,types)
    const parameters = objectSchema(keys,inputs)
    const schema = {name, description:Object.hasOwn(descriptions,name) ? descriptions[name] : name,
      parameters, returns:output.schema}
    const request = 'Request' + name
    const result = 'Returned' + name
    tools.set(name,{schema,keys,inputs,output,request,result})
    requests.push(apply(request,params.map(p=>p.written)))
    results.push(apply(result,[op.written_answer ?? 'Unit']))
    const vars = keys.map((_,i)=>'arg'+i)
    const owner = declaringEffect(effects,effect,name)
    const call = apply(owner+'.'+name,vars)
    clauses.push('Perform('+apply(request,vars)+') => '+result+'('+call+')')
  }
  const programSource = [
    core, source,
    'type ToolRequest =\n    | ' + requests.join('\n    | '),
    'type ToolAnswer =\n    | ' + results.join('\n    | '),
    'impl dispatch() for Invoke<ToolRequest, ToolAnswer> {\n    '+clauses.join('\n    ')+'\n}',
    'fn run_agent(prompt: String, turns: Int) {',
    '    (agent(prompt, turns) given dispatch())' + (given ? ' given '+given : ''),
    '}',''
  ].join('\n')
  const program = compile(v,programSource)
  const entry = v('contract',{program,entries:['run_agent']}).contract
  return {programSource,tools,entry,schemas:[...tools.values()].map(t=>t.schema)}
}

// An included operation must dispatch through its declaring interface so
// that e.g. a local Shell implementation handles Coding.Execute.
function declaringEffect(effects,root,name) {
  const owners = new Set(effects[root].includes
    .filter(e=>effects[e].operations.some(op=>op.name===name))
    .map(e=>declaringEffect(effects,e,name)))
  if (owners.size>1) throw Error('Ambiguous owner for '+name)
  return owners.values().next().value ?? root
}
