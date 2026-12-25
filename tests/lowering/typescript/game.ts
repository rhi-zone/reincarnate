// ---- shared by every emitted program
export class SourceError { constructor(readonly message: string) {} }
export class Raised extends Error { constructor(readonly value: SourceError) { super(value.message); } }
function raise(value: SourceError): never { throw new Raised(value); }

// ---- host interface: only scalars and strings cross it
export interface TextOutput { appendText(text: string): void; appendLink(label: string, event: number): void; }

export class Runtime {
  gold: number | string = 0;
  readonly bag: string[] = ["rope"];
  readonly callbacks: ((rt: Runtime) => void)[] = [];
  constructor(readonly text: TextOutput) {}
}

// ---- GameMaker
function gmlIndexError(index: number, length: number): SourceError {
  return new SourceError(`index ${index} out of range [${length}]`);
}
export function total(prices: number[], n: number): number {
  let sum = 0;
  for (let i = 0; i < n; i++) sum += prices[i] ?? raise(gmlIndexError(i, prices.length));
  return sum;
}
export function safeTotal(prices: number[], n: number): number {
  let seen = 0;
  try {
    const first = total(prices, 1);
    seen = 1;
    return first + total(prices, n);
  } catch (e) {
    if (!(e instanceof Raised)) throw e;
    return -seen;
  }
}
export function setExtending(a: number[], i: number, v: number, fill: number): void {
  if (i < 0) raise(gmlIndexError(i, a.length));
  while (a.length < i) a.push(fill);
  a[i] = v;
}

// ---- Flash
export class Actor { hp = 10; hit(n: number): void { this.hp = (this.hp - n) | 0; } }
export class Boss extends Actor {
  armor = 2;
  override hit(n: number): void { super.hit((n - this.armor) | 0); }
}
function rangeError(index: number, length: number): SourceError {
  return new SourceError(`Error #1125: The index ${index} is out of range ${length}.`);
}
function nullError(): SourceError {
  return new SourceError("Error #1009: Cannot access a property or method of a null object reference.");
}
export function strike(party: Actor[], i: number, target: Actor | null): number {
  const boss = target instanceof Boss ? target : null;
  (party[i] ?? raise(rangeError(i, party.length))).hit(3);
  return (boss ?? raise(nullError())).hp;
}

// ---- SugarCube
function stringFrom(v: number | string | undefined): string {
  switch (typeof v) {
    case "number": return String(v);
    case "string": return v;
    case "undefined": return "undefined";
  }
}
export function passageShop(rt: Runtime): void {
  const gold = rt.gold;
  rt.gold = typeof gold === "string" ? gold + "5" : gold + 5;
  rt.text.appendText("You have ");
  rt.text.appendText(stringFrom(rt.gold));
  rt.text.appendText(" gold and ");
  rt.text.appendText(stringFrom(rt.bag[1]));
}

// ---- Harlowe
function positionError(position: number, length: number): SourceError {
  return new SourceError(`no position ${position} in ${length} values`);
}
function link(rt: Runtime, label: string, onClick: (rt: Runtime) => void): void {
  rt.text.appendLink(label, rt.callbacks.length);
  rt.callbacks.push(onClick);
}
export function passageDoor(rt: Runtime): void {
  const rooms = ["hall", "attic"];
  let n = 0;
  link(rt, "more", (rt) => {
    n = n + 1;
    rt.text.appendText(rooms[n - 1] ?? raise(positionError(n, rooms.length)));
  });
}

// ---- generator
export function* patrol(steps: number): Generator<number, string, undefined> {
  for (let i = 0; i < steps; i++) yield i;
  return "home";
}

// ---- driver (test only)
export function run(log: (s: string) => void): void {
  const attempt = (f: () => void): void => { try { f(); } catch (e) { if (!(e instanceof Raised)) throw e; log("raised " + e.value.message); } };
  const prices = [1, 2];
  log(`${safeTotal(prices, 2)} ${safeTotal(prices, 3)} ${safeTotal([], 0)}`);
  setExtending(prices, 4, 9, 0); log(prices.join(","));
  attempt(() => { total(prices, 6); });
  const boss = new Boss(); const party = [new Actor(), boss];
  log(`${strike(party, 1, boss)} ${boss.hp}`);
  attempt(() => { strike(party, 2, boss); });
  attempt(() => { strike(party, 0, new Actor()); });
  log(`${party[0]?.hp}`);
  const a = new Runtime({ appendText: log, appendLink: (l, e) => log(`[${l}#${e}]`) });
  const b = new Runtime({ appendText: log, appendLink: (l, e) => log(`[${l}#${e}]`) });
  b.gold = "x";
  passageShop(a); passageShop(b); passageDoor(a);
  for (let i = 0; i < 3; i++) attempt(() => { for (const f of a.callbacks) f(a); });
  const co = patrol(2);
  for (;;) { const s = co.next(); if (s.done === true) { log(s.value); break; } log(`${s.value}`); }
}
