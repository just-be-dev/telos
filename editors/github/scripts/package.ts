// Zip the built extension (dist/, as left by `npm run build` or the browser checks) into
// editors/github/telos-for-github.zip, with manifest.json at the archive root, so it can be
// unzipped and loaded with "Load unpacked". Does not rebuild: it packages what was tested.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "dist");
const zip = join(root, "telos-for-github.zip");
const FILES = ["content.css", "content.js", "manifest.json"];

const present = existsSync(dist) ? readdirSync(dist).sort() : [];
if (present.join(",") !== FILES.join(",")) {
  throw new Error(`dist/ should hold exactly ${FILES.join(", ")}; found ${present.join(", ") || "nothing"} (run npm run build)`);
}
const manifest = JSON.parse(readFileSync(join(dist, "manifest.json"), "utf8")) as Record<string, unknown>;
if (manifest.manifest_version !== 3 || "permissions" in manifest || "host_permissions" in manifest) {
  throw new Error("dist/manifest.json must be Manifest V3 with no permissions");
}

rmSync(zip, { force: true });
// -X: no extra file attributes, -D: no directory entries; files at the archive root.
execFileSync("zip", ["-q", "-X", "-D", zip, ...FILES], { cwd: dist, stdio: "inherit" });
console.log(`packaged ${zip} (version ${String(manifest.version)})`);
