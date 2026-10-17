// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** XMLList emulation backing the `describeType` result. */

// ---------------------------------------------------------------------------
// XMLList proxy — emulates E4X XMLList behavior for describeType results
// ---------------------------------------------------------------------------

const XML_LIST_TAG = Symbol("xmlList");

/** Create a Proxy-backed array that behaves like an AS3 XMLList. */
// HANDWRITTEN
export function xmlList(items: unknown[]): unknown {
  const arr = [...items];
  (arr as unknown as Record<symbol, unknown>)[XML_LIST_TAG] = true;
  return new Proxy(arr, xmlListHandler);
}

const xmlListHandler: ProxyHandler<any[]> = {
  get(target, prop, receiver) {
    // Numeric index access
    if (typeof prop === "string" && /^\d+$/.test(prop)) {
      return target[Number(prop)];
    }
    // length() as a method call (AS3 XMLList.length() is a method)
    if (prop === "length") {
      return () => target.length;
    }
    // contains(value) — checks if any item matches
    if (prop === "contains") {
      return (value: unknown) => target.some((item) => item === value || String(item) === String(value));
    }
    // toString() — join item string representations
    if (prop === "toString") {
      return () => target.map(String).join("");
    }
    // Symbol.iterator for for-of and spread
    if (prop === Symbol.iterator) {
      return target[Symbol.iterator].bind(target);
    }
    // Property projection: .name on an XMLList returns a new XMLList
    // of each item's .name property.
    if (typeof prop === "string") {
      const projected = target.map((item) => item?.[prop]);
      return xmlList(projected);
    }
    return Reflect.get(target, prop, receiver);
  },
  // Support Object.keys / Object.values / for-in enumeration.
  // Must include "length" — it's non-configurable on arrays and the
  // Proxy invariant requires ownKeys to report all non-configurable keys.
  ownKeys(target) {
    const keys: (string | symbol)[] = target.map((_, i) => String(i));
    keys.push("length");
    return keys;
  },
  getOwnPropertyDescriptor(target, prop) {
    if (prop === "length") {
      return { value: target.length, writable: true, enumerable: false, configurable: false };
    }
    if (typeof prop === "string" && /^\d+$/.test(prop)) {
      const idx = Number(prop);
      if (idx < target.length) {
        return { value: target[idx], writable: true, enumerable: true, configurable: true };
      }
    }
    return undefined;
  },
};
