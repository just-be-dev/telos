// Draws dots. What a dot is packed into, and what each picture is, stands in meadow.telos.
import type { Value } from "telos-js/wasm";

export const WIDTH = 640;
export const HEIGHT = 360;

/** A canvas nobody sees, `scale` times as fine as the dots. */
const sheet = (
  width: number,
  height: number,
  scale: number,
): readonly [HTMLCanvasElement, CanvasRenderingContext2D] => {
  const canvas = document.createElement("canvas");
  canvas.width = Math.ceil(width * scale);
  canvas.height = Math.ceil(height * scale);
  const context = canvas.getContext("2d");
  if (context === null) throw new Error("This browser has no 2D canvas");
  context.scale(scale, scale);
  return [canvas, context];
};

interface Picture {
  readonly image: HTMLCanvasElement;
  readonly size: number;
  /** Light adds up and leaves a trail. */
  readonly light: boolean;
}

const glow = (size: number, core: string, around: string, scale: number): Picture => {
  const [image, c] = sheet(size, size, scale);
  const half = size / 2;
  const fill = c.createRadialGradient(half, half, 0, half, half, half);
  fill.addColorStop(0, core);
  fill.addColorStop(0.22, around);
  fill.addColorStop(1, "transparent");
  c.fillStyle = fill;
  c.fillRect(0, 0, size, size);
  return { image, size, light: true };
};

/** Blades of grass, `lean`ing and `tall`, that end at the middle of the picture. */
const blades = (color: string, tall: number, lean: number, scale: number): Picture => {
  const size = 32;
  const [image, c] = sheet(size, size, scale);
  c.strokeStyle = color;
  c.lineWidth = 1.1;
  c.lineCap = "round";
  for (const [at, high, bend] of [
    [-2, 0.75, -1.5],
    [0, 1, lean],
    [2, 0.6, 2],
  ] as const) {
    c.beginPath();
    c.moveTo(16 + at, 17);
    c.quadraticCurveTo(16 + at, 16 - tall * high * 0.6, 16 + at + bend, 16 - tall * high);
    c.stroke();
  }
  return { image, size, light: false };
};

const drop = (scale: number): Picture => {
  const [image, c] = sheet(12, 12, scale);
  c.strokeStyle = "#9fc3ff";
  c.lineWidth = 0.8;
  c.beginPath();
  c.moveTo(6, 1);
  c.lineTo(6.4, 10);
  c.stroke();
  return { image, size: 12, light: false };
};

const pictures = (scale: number): ReadonlyArray<Picture | undefined> => [
  glow(14, "#fff", "#ffd9a0", scale), // a rocket
  glow(12, "#fff", "#ff5a4d", scale), // sparks
  glow(12, "#fff", "#ffc23d", scale),
  glow(12, "#fff", "#62e08a", scale),
  glow(12, "#fff", "#5db2ff", scale),
  glow(12, "#fff", "#d57bff", scale),
  glow(7, "#ffe9b0", "#ff8a2b", scale), // an ember
  undefined,
  drop(scale),
  glow(24, "#ffd98a", "#ff6a14", scale), // a flame
  blades("#2f6b45", 11, 1.5, scale), // grass
  blades("#3b7d4a", 14, -2, scale),
  blades("#275c40", 9, 3, scale),
  blades("#15131c", 7, 1, scale), // ashes
];

const sky = (scale: number): HTMLCanvasElement => {
  const [image, c] = sheet(WIDTH, HEIGHT, scale);
  const fill = c.createLinearGradient(0, 0, 0, HEIGHT);
  fill.addColorStop(0, "#070a1c");
  fill.addColorStop(0.7, "#161a3a");
  fill.addColorStop(1, "#2b2547");
  c.fillStyle = fill;
  c.fillRect(0, 0, WIDTH, HEIGHT);
  // The same stars every night.
  let at = 7;
  const some = (limit: number): number => (at = (at * 48271) % 2147483647) % limit;
  for (let i = 0; i < 110; i++) {
    c.fillStyle = `rgb(255 255 255 / ${0.15 + some(60) / 100})`;
    c.fillRect(some(WIDTH), some(HEIGHT * 0.75), 0.8, 0.8);
  }
  c.fillStyle = "#0c1a1c";
  c.fillRect(0, 338, WIDTH, HEIGHT - 338);
  return image;
};

export const draw = (canvas: HTMLCanvasElement): ((dots: ReadonlyArray<Value>) => void) => {
  const scale = Math.min(3, Math.max(1, window.devicePixelRatio || 1) * 1.5);
  canvas.width = WIDTH * scale;
  canvas.height = HEIGHT * scale;
  const context = canvas.getContext("2d");
  if (context === null) throw new Error("This browser has no 2D canvas");
  context.scale(scale, scale);
  const [trails, lights] = sheet(WIDTH, HEIGHT, scale);
  const behind = sky(scale);
  const all = pictures(scale);

  return (dots) => {
    context.globalCompositeOperation = "source-over";
    context.globalAlpha = 1;
    context.drawImage(behind, 0, 0, WIDTH, HEIGHT);
    // What was bright a moment ago fades.
    lights.globalCompositeOperation = "destination-out";
    lights.globalAlpha = 0.24;
    lights.fillRect(0, 0, WIDTH, HEIGHT);
    lights.globalCompositeOperation = "lighter";
    for (const dot of dots) {
      const n = Number(dot);
      const y = n % 1024;
      const x = Math.floor(n / 1024) % 1024;
      const look = Math.floor(n / 1048576);
      const picture = all[look >> 4];
      if (picture === undefined) continue;
      const to = picture.light ? lights : context;
      to.globalAlpha = (look & 15) / 15;
      to.drawImage(
        picture.image,
        x - picture.size / 2,
        y - picture.size / 2,
        picture.size,
        picture.size,
      );
    }
    context.globalCompositeOperation = "lighter";
    context.globalAlpha = 1;
    context.drawImage(trails, 0, 0, WIDTH, HEIGHT);
  };
};
