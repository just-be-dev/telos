// The Worker around app.telos, which alchemy.run.ts compiles. Each room is an object of the class `Room`.
import { worker } from "telos-js/worker";
import { actor } from "telos-js/worker/actors";
import * as app from "./app.telos.js";

export class Room extends actor(app, "Room") {}

export default worker(app);
