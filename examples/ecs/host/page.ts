// The page around meadow.telos. It answers `Stage`: it draws the dots of a frame, waits for the next one and says what
// someone did meanwhile.
import { compiled, type CompiledModule } from "telos-js/compiled";
import { RecordValue, Tuple, type Value } from "telos-js/wasm";
import { HEIGHT, WIDTH, draw } from "./draw.ts";

const FRAME = 1000 / 60;
/** After this long without a click the page sets off a rocket itself. */
const QUIET = 2500;

const find = <E extends Element>(selector: string): E => {
  const found = document.querySelector<E>(selector);
  if (found === null) throw new Error(`The page has no ${selector}`);
  return found;
};

export const start = async (module: CompiledModule): Promise<void> => {
  const canvas = find<HTMLCanvasElement>("canvas");
  const count = find<HTMLOutputElement>("output");
  const rain = find<HTMLInputElement>("#rain");
  const paint = draw(canvas);

  let clicks: Array<Tuple> = [];
  let quiet = performance.now();
  const launch = (x: number, y: number): void => {
    clicks.push(new Tuple([BigInt(Math.round(x)), BigInt(Math.round(y))]));
    quiet = performance.now();
  };
  canvas.addEventListener("pointerdown", (event) => {
    const box = canvas.getBoundingClientRect();
    launch(
      ((event.clientX - box.left) / box.width) * WIDTH,
      Math.min(((event.clientY - box.top) / box.height) * HEIGHT, HEIGHT * 0.8),
    );
  });

  let next = performance.now();
  let spent = 0;
  let shown = 0;
  const show = async (dots: ReadonlyArray<Value>): Promise<Value> => {
    const since = performance.now();
    paint(dots);
    spent += since - next;
    if (++shown % 30 === 0) {
      count.value = `${dots.length} dots, ${(spent / 30).toFixed(1)} ms a frame in Telos`;
      spent = 0;
    }
    // At most 60 frames a second, also on a faster screen.
    let now = since;
    do now = await new Promise<number>(requestAnimationFrame);
    while (now - since < FRAME * 0.75);
    if (performance.now() - quiet > QUIET)
      launch(WIDTH * (0.1 + 0.8 * Math.random()), HEIGHT * (0.15 + 0.35 * Math.random()));
    const input = new RecordValue({ clicks, rain: rain.checked });
    clicks = [];
    next = performance.now();
    return input;
  };

  launch(WIDTH * 0.35, HEIGHT * 0.25);
  launch(WIDTH * 0.65, HEIGHT * 0.35);
  await compiled(module).run("main", [], { Stage: { Show: show } });
};
