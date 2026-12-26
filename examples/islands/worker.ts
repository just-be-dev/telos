// The Worker around app.telos: `pages` draws its pages as HTML.
import { pages } from "telos-js/ui";
import { worker } from "telos-js/worker";
import * as app from "./app.telos.js";
import { manifest } from "./islands.telos.js";

export default worker(app, () => pages(manifest));
