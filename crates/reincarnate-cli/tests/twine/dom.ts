// The part of the DOM that the Twine runtimes draw with, for running a translated story
// without a browser.

const VOID = new Set(["br", "hr", "img"]);

export class Node {
  parent: Node | null = null;
  children: Node[] = [];

  get firstChild(): Node | null {
    return this.children[0] ?? null;
  }

  appendChild(child: Node): Node {
    if (child instanceof DocumentFragment) {
      for (const node of [...child.children]) this.appendChild(node);
      return child;
    }
    child.parent?.removeChild(child);
    child.parent = this;
    this.children.push(child);
    return child;
  }

  removeChild(child: Node): Node {
    this.children = this.children.filter((c) => c !== child);
    child.parent = null;
    return child;
  }

  get outerHTML(): string {
    return this.children.map((c) => c.outerHTML).join("");
  }
}

export class DocumentFragment extends Node {}

class Text extends Node {
  constructor(readonly data: string) {
    super();
  }

  override get outerHTML(): string {
    return this.data.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  }
}

export class Element extends Node {
  private attributes = new Map<string, string>();
  private listeners = new Map<string, (() => void)[]>();
  readonly ownerDocument = document;

  constructor(readonly tag: string) {
    super();
  }

  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }

  hasAttribute(name: string): boolean {
    return this.attributes.has(name);
  }

  removeAttribute(name: string): void {
    this.attributes.delete(name);
  }

  set className(value: string) {
    this.setAttribute("class", value);
  }

  set textContent(value: string) {
    this.children = [];
    this.appendChild(new Text(value));
  }

  addEventListener(event: string, listener: () => void): void {
    this.listeners.set(event, [...(this.listeners.get(event) ?? []), listener]);
  }

  removeEventListener(event: string, listener: () => void): void {
    this.listeners.set(event, (this.listeners.get(event) ?? []).filter((l) => l !== listener));
  }

  click(): void {
    for (const listener of this.listeners.get("click") ?? []) listener();
  }

  find(tag: string): Element | undefined {
    for (const child of this.children) {
      if (!(child instanceof Element)) continue;
      const found = child.tag === tag ? child : child.find(tag);
      if (found) return found;
    }
    return undefined;
  }

  override get outerHTML(): string {
    const attributes = [...this.attributes].map(([name, value]) => ` ${name}="${value}"`).join("");
    const start = `<${this.tag}${attributes}>`;
    return VOID.has(this.tag) ? start : `${start}${super.outerHTML}</${this.tag}>`;
  }
}

export const document = {
  createElement: (tag: string) => new Element(tag),
  createTextNode: (data: string) => new Text(data),
  createDocumentFragment: () => new DocumentFragment(),
};

Object.assign(globalThis, { document, Element, Node, DocumentFragment });
