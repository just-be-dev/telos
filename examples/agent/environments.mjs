import { readFileSync } from 'node:fs'
import { mkdtemp, rm, readdir, readFile, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { build } from './generate.mjs'
import { run } from './host.mjs'

const exec = promisify(execFile)
const source = file=>readFileSync(new URL(file+'.telos',import.meta.url),'utf8')
export const coding = () => build({
  source:source('coding'), effect:'Coding', given:'supervised()',
  descriptions:{
    Read:'Read one UTF-8 file by basename.',
    Write:'Replace one UTF-8 file by basename.',
    Search:'List files containing a substring, in sorted order.',
    Execute:'Request approval to run ls or pwd.'
  }
})
export const research = () => build({
  source:source('research'), effect:'Research',
  descriptions:{Lookup:'Find local documents containing a substring.',Fetch:'Get the title and body by ID.'}
})
export const calendar = () => build({
  source:source('calendar'), effect:'Calendar',
  descriptions:{Schedule:'Add a meeting with an ISO date and title.',Events:'List meetings on an ISO date.',Count:'Count all meetings.'}
})

// Only the host creates files in this private directory. Never accept a
// caller-supplied working directory or execute an arbitrary command string.
export async function withWorkspace(approve,body) {
  const root = await mkdtemp(join(tmpdir(),'telos-agent-'))
  function file(name) {
    if (!/^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,119}$/.test(name)) throw Error('Invalid basename')
    return join(root,name)
  }
  const Workspace = {
    Read: name=>readFile(file(name),'utf8'),
    Write: async (name,text)=>{
      await writeFile(file(name),text,{mode:0o600})
      return null
    },
    Search: async query=>{
      const names = []
      for (const name of (await readdir(root)).sort()) {
        if ((await Workspace.Read(name)).includes(query)) names.push(name)
      }
      return names
    }
  }
  const Process = {
    async Run(command) {
      if (command!=='ls' && command!=='pwd') return 'Command unavailable'
      const {stdout} = await exec('/bin/'+command,[],{cwd:root,env:{LC_ALL:'C'},timeout:2000})
      return stdout.trimEnd()
    }
  }
  try { return await body({Workspace,Process,Approval:{Ask:approve}}) }
  finally { await rm(root,{recursive:true,force:true}) }
}

export function library(documents) {
  return {Research:{
    Lookup:query=>Object.keys(documents).filter(id=>documents[id].includes(query)).sort(),
    Fetch:id=>Object.hasOwn(documents,id)
      ? {tag:'Found',fields:[id,documents[id]]} : {tag:'Missing',fields:[]}
  }}
}

export function agenda() {
  const events = []
  return {Calendar:{
    Schedule(event) {
      const [date,title] = event.fields
      if (!/^\d{4}-\d{2}-\d{2}$/.test(date) || !title.trim() ||
          !Number.isFinite(Date.parse(date)) || new Date(date).toISOString().slice(0,10)!==date)
        throw Error('Invalid meeting')
      events.push(event)
      return event
    },
    Events:date=>events.filter(e=>e.fields[0]===date),
    Count:()=>events.length
  }}
}

export const team = () => build({source:source('team'),effect:'Delegation'})
export function specialists(documents,providerFor) {
  async function delegate(agent,role,prompt) {
    const result = await run(agent,{prompt,provider:providerFor(role),handlers:library(documents),turns:6})
    if (result.error) throw Error(role+' stopped: '+result.error)
    return result.answer
  }
  // Both specialists have read-only capabilities and fresh transcripts.
  return {Delegation:{
    ResearchTopic:q=>delegate(research(),'research',q),
    Review:q=>delegate(research(),'review',q)
  }}
}
