// The Worker around app.telos, which alchemy.run.ts compiles. Each room is an object of the class `Room`.
import { worker } from "telos-js/worker";
import { actor, places } from "telos-js/worker/actors";
import * as app from "./app.telos.js";

export class Room extends actor(app, "room_object") {}

export default worker(app, places);
