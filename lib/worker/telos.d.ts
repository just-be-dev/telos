// app.telos.js before buildWorker has written it.
declare module "*.telos.js" {
  const program: import("../../src/compiled.ts").CompiledProgram;
  export default program;
}
