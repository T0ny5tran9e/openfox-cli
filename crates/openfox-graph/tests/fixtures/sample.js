import { helper } from "./helper";

export class Widget {
  render() {
    return draw();
  }
}

export function draw() {
  return helper();
}

export const VERSION = 1;
