/** Deeper than this, two objects count as different. It also ends the comparison of objects that contain themselves. */
const DEEPEST = 50;

const isPlain = (value: object) => {
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
};

/** Something that knows itself whether it says the same as another one of its class, such as a temperature. */
interface Comparable {
  equals(other: unknown): boolean;
}

const isComparable = (value: object): value is Comparable => typeof (value as Partial<Comparable>).equals === "function";

/**
 * Whether two values say the same. Lists, plain objects and dates are compared by what is in them, and objects of a class by
 * its method `equals`, if it has one.
 */
export function same(one: unknown, other: unknown): boolean {
  if (one === other) return true;
  if (typeof one !== "object" || typeof other !== "object") return one !== one && other !== other;
  return sameInside(one, other, 0);
}

function sameInside(one: unknown, other: unknown, depth: number): boolean {
  if (Object.is(one, other)) return true;
  if (typeof one !== "object" || typeof other !== "object" || !one || !other || depth > DEEPEST) return false;
  if (Array.isArray(one)) {
    return Array.isArray(other) && one.length === other.length
      && one.every((item, index) => sameInside(item, other[index], depth + 1));
  }
  if (isComparable(one)) return one.constructor === other.constructor && one.equals(other);
  if (one instanceof Date) return other instanceof Date && one.getTime() === other.getTime();
  if (Array.isArray(other) || !isPlain(one) || !isPlain(other)) return false;
  const names = Object.keys(one);
  return names.length === Object.keys(other).length && names.every((name) =>
    Object.hasOwn(other, name)
    && sameInside((one as Record<string, unknown>)[name], (other as Record<string, unknown>)[name], depth + 1));
}

/**
 * Makes lists and plain objects read-only. Changing one in place would go unnoticed, so it has to fail where it happens.
 */
export function freeze<T>(value: T): T {
  if (typeof value === "object" && value !== null && !Object.isFrozen(value) && (Array.isArray(value) || isPlain(value))) {
    Object.freeze(value);
    for (const item of Object.values(value)) freeze(item);
  }
  return value;
}
