// The native `telos`, which `mise run build:telos` builds with Blood ($TELOS overrides).
import { join } from "node:path";

export const TELOS = process.env.TELOS ?? join(import.meta.dirname, "../blood/out/telos");
