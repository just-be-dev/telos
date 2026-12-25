import * as app from "./app.js";
import meta from "./app.meta.json";
import { actor, worker } from "./actors.ts";
export const Room = actor(app, meta, "Room");
export const Jobs = actor(app, meta, "Jobs");
export const Table = actor(app, meta, "Table");
export const Seat = actor(app, meta, "Seat");
export default worker(app, meta);
