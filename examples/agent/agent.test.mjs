import test from 'node:test'
import assert from 'node:assert/strict'
import { build } from './generate.mjs'
import { run, scripted } from './host.mjs'
import { coding, research, team, specialists, calendar, agenda, withWorkspace, library } from './environments.mjs'

const code = coding()
const prompt = 'Inspect'
const done = {answer:'done'}
const read = {id:'r',name:'Read',args:{path:'file'}}
const command = {id:'cmd',name:'Execute',args:{command:'ls'}}
const write = {id:'w',name:'Write',args:{path:'file',content:'abc'}}
const observation = ({messages})=>({answer:JSON.stringify(messages.at(-1).result)})

test('included effect schemas are flattened and internal capabilities stay hidden',()=>{
  assert.deepEqual(code.schemas.map(s=>s.name).sort(),['Execute','Read','Search','Write'])
  assert.deepEqual(code.schemas.find(s=>s.name==='Write').parameters.required,['path','content'])
  assert.deepEqual(code.entry.entries[0].requires.slice().sort(),['Approval','Model','Process','Workspace'])
})

test('new toolset, entirely Telos implementation, positional input, no JS dispatcher',async ()=>{
  const math = build({
    source:`effect Math = | Double(Int) -> Int
impl local() for Math { Double(x) => x + x }`,
    effect:'Math', given:'local()'
  })
  assert.deepEqual(math.entry.entries[0].requires,['Model'])
  const provider = scripted({id:'a',name:'Double',args:{arg0:21}},observation)
  assert.deepEqual(await run(math,{prompt,provider}),{answer:'42'})
})

test('a wrong Telos answer fails at build time',()=>{
  assert.throws(()=>build({
    source:'effect Math = | Double(Int) -> Int\nimpl local() for Math { Double(x) => "bad" }',
    effect:'Math',given:'local()'
  }),/type-mismatch/)
})

test('real IO, unit, list, call IDs, prior messages, approved process and offline replay',async ()=>{
  const journal = []
  await withWorkspace(async cmd=>cmd==='ls',async handlers=>{
    const provider = scripted(write,{id:'s',name:'Search',args:{query:'bc'}},read,command,({messages})=>{
      assert.deepEqual(messages,[
        {role:'user',content:prompt},
        {role:'assistant',...write},{role:'tool',id:'w',name:'Write',result:null},
        {role:'assistant',id:'s',name:'Search',args:{query:'bc'}},
        {role:'tool',id:'s',name:'Search',result:['file']},
        {role:'assistant',...read},{role:'tool',id:'r',name:'Read',result:'abc'},
        {role:'assistant',...command},{role:'tool',id:'cmd',name:'Execute',result:'file'}
      ])
      return done
    })
    assert.deepEqual(await run(code,{prompt,handlers,provider,journal}),done)
  })
  const recorded = JSON.parse(JSON.stringify(journal))
  assert.deepEqual(await run(code,{prompt,replay:true,journal:recorded}),done)
  await assert.rejects(run(code,{prompt:'changed',replay:true,journal}),/diverged/)
  await assert.rejects(run(code,{prompt,replay:true,journal:journal.slice(0,-1)}),/diverged/)
})

test('approval suspends and denial never invokes Process',async ()=>{
  const approval = Promise.withResolvers()
  const asked = Promise.withResolvers()
  const handlers = {Approval:{Ask(cmd){ asked.resolve(cmd); return approval.promise }}}
  const pending = run(code,{prompt,handlers,provider:scripted(command,observation)})
  assert.equal(await asked.promise,'ls')
  approval.resolve(false)
  assert.deepEqual(await pending,{answer:'"Permission denied"'})
})

test('even approved commands are restricted and paths cannot leave the directory',async ()=>{
  await withWorkspace(()=>true,async handlers=>{
    const provider = scripted({...command,args:{command:'ls; echo unexpected'}},observation)
    assert.deepEqual(await run(code,{prompt,handlers,provider}),{answer:'"Command unavailable"'})
    await assert.rejects(run(code,{prompt,handlers,provider:scripted({...read,args:{path:'../secret'}})}),/basename/)
  })
})

for (const [label,reply] of Object.entries({
  hidden:{...read,name:'Run'},unknown:{...read,name:'toString'},wrong:{...read,args:{path:2}},
  extra:{...read,args:{path:'file',other:null}},missing:{...read,args:{}},
  mixed:{...read,...done},blank:{...read,id:' '},badAnswer:{answer:42}
})) {
  test('reject '+label+' before dispatch',async ()=>{
    let calls = 0
    const handlers = {Workspace:{Read(){calls++;return 'oops'}}}
    await assert.rejects(run(code,{prompt,handlers,provider:scripted(reply)}),/Expected|Unknown tool|Invalid/)
    assert.equal(calls,0)
  })
}

test('duplicate IDs cannot cause repeated writes',async ()=>{
  let calls = 0
  const handlers = {Workspace:{Write(){calls++;return null}}}
  await assert.rejects(run(code,{prompt,handlers,provider:scripted(write,write)}),/duplicate/)
  assert.equal(calls,1)
})

test('host output type checked before next inference',async ()=>{
  const handlers = {Workspace:{Read:()=>77}}
  await assert.rejects(run(code,{prompt,handlers,provider:scripted(read,done)}),/Expected string/)
})

test('zero and exhausted budgets stop in Telos',async ()=>{
  assert.deepEqual(await run(code,{prompt,turns:0}),{error:'TurnLimit'})
  const handlers = {Workspace:{Read:()=>''}}
  assert.deepEqual(await run(code,{prompt,turns:1,handlers,provider:scripted(read)}),{error:'TurnLimit'})
})

test('calendar round trips sum types and a nullary integer operation',async ()=>{
  const event = {tag:'Meeting',fields:['2027-01-12','Demo']}
  const provider = scripted({id:'1',name:'Schedule',args:{event}},
    {id:'2',name:'Events',args:{date:event.fields[0]}},({messages})=>{
      assert.deepEqual(messages.at(-1).result,[event])
      return {id:'3',name:'Count',args:{}}
    },observation)
  assert.deepEqual(await run(calendar(),{prompt,provider,handlers:agenda()}),{answer:'1'})
})

test('invalid nested variant cannot reach calendar',async ()=>{
  const provider = scripted({id:'1',name:'Schedule',args:{event:{tag:'Meeting',fields:['a',1]}}})
  await assert.rejects(run(calendar(),{prompt,provider}),/Expected string/)
})

test('nullary constructor and read-only specialist with isolated history',async ()=>{
  const fetch = {id:'1',name:'Fetch',args:{id:'missing'}}
  const expected = {answer:'{"tag":"Missing","fields":[]}'}
  assert.deepEqual(await run(research(),{prompt,provider:scripted(fetch,observation),handlers:library({})}),expected)
  const handlers = specialists({},()=>scripted(({messages,tools})=>{
    assert.deepEqual(messages,[{role:'user',content:'child'}])
    assert.deepEqual(tools.map(t=>t.name).sort(),['Fetch','Lookup'])
    return fetch
  },observation))
  const provider = scripted({id:'1',name:'Review',args:{question:'child'}},({messages})=>({answer:messages.at(-1).result}))
  assert.deepEqual(await run(team(),{prompt,handlers,provider}),expected)
})
