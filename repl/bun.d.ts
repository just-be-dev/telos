// The few Bun APIs the REPL's build and serve scripts use, declared locally so
// the repo does not need the @types/bun dependency.
declare const Bun: {
  build(options: {
    entrypoints: Array<string>;
    outdir: string;
    target: "browser";
    format: "esm";
    minify: boolean;
    sourcemap: "linked";
    naming: string;
    splitting?: boolean;
    define?: Record<string, string>;
  }): Promise<{ success: boolean; logs: Array<unknown> }>;
  file(path: string): Blob & { exists(): Promise<boolean> };
  write(path: string, data: string): Promise<number>;
  serve(options: {
    hostname: string;
    port: number;
    fetch(req: Request): Response | Promise<Response>;
  }): { hostname: string; port: number };
};
