import { readFileSync } from 'node:fs'

const module = new WebAssembly.Module(readFileSync(new URL('../../artifacts/telos.wasm', import.meta.url)))
export function vm() {
  const w = new WebAssembly.Instance(module).exports
  return (op, payload) => {
    const bytes = Buffer.from(JSON.stringify(payload))
    const ptr = w.telos_input(bytes.length) >>> 0
    new Uint8Array(w.memory.buffer, ptr, bytes.length).set(bytes)
    const size = w['telos_' + op](bytes.length) >>> 0
    const result = JSON.parse(Buffer.from(w.memory.buffer, w.telos_output() >>> 0, size).toString())
    if (result.error) throw Error(JSON.stringify(result.error))
    return result.ok
  }
}

export function compile(v, source) {
  const {graph, pending} = v('graph_begin', {entry:'main'})
  let requests = pending
  const std = new Map(v('std',{}).modules.map(m=>[m.path,m.source]))
  while (requests.length) {
    const answers = requests.map(({ticket,kind,specifier,module}) => {
      if (kind === 'resolve') return {ticket,module:specifier}
      const text = module === 'main' ? source : std.get(module)
      if (!text) throw Error('Unsupported module ' + module)
      return {ticket,origin:module,text}
    })
    requests = v('graph_answer',{graph,answers}).pending
  }
  return v('graph_link',{graph}).program
}
