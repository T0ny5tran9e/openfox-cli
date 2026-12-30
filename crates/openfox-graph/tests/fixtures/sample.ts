import { helper } from "./helper";

export interface Greeter {
  greet(name: string): string;
}

export class Person implements Greeter {
  name: string;
  constructor(name: string) {
    this.name = name;
  }
  greet(name: string): string {
    return hello(name);
  }
}

export function hello(name: string): string {
  return "hello " + name;
}

export const MAX = 100;
