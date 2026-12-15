// Deploy settings the Projects runner passes as environment variables.
// Without them (a plain `alchemy deploy`) the site deploys as an ordinary
// Worker on workers.dev. Kept free of Alchemy imports so it is unit-testable.
//
// - PROJECT_NAME  the repo name; names the stack and the prod Worker
// - STAGE         `prod` for main, `b-<slug>-<hash>` for other branches
// - PROJECT_HOST  `<project>.<zone>`, the hostname prod claims
// - PROJECT_ZONE  the Cloudflare zone that hostname is in
// The runner also sets BASE_PATH, which is ignored: the REPL uses relative
// asset URLs and is served from the root.

export type Env = Readonly<Record<string, string | undefined>>;

export interface Placement {
  readonly name?: string;
  readonly domain?: string;
  readonly routes?: ReadonlyArray<{ readonly pattern: string; readonly zoneName: string }>;
}

export interface DeployConfig {
  readonly name: string;
  readonly stage: string | undefined;
  readonly isProd: boolean;
  readonly placement: Placement;
}

const read = (env: Env, key: string): string | undefined => env[key]?.trim() || undefined;

export function deployConfig(env: Env): DeployConfig {
  const name = read(env, "PROJECT_NAME") ?? "telos";
  const stage = read(env, "STAGE");
  const isProd = stage === "prod";
  const zone = read(env, "PROJECT_ZONE") ?? "just-be.dev";
  const host = read(env, "PROJECT_HOST") ?? `${name}.${zone}`;
  // The custom domain gives the host DNS and a certificate. The route is there
  // too because the zone's wildcard route outranks custom domains.
  const placement: Placement =
    stage === undefined
      ? {}
      : isProd
        ? { name, domain: host, routes: [{ pattern: `${host}/*`, zoneName: zone }] }
        : { name: `${name}-${stage}` };
  return { name, stage, isProd, placement };
}
