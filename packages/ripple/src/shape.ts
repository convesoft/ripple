/** Descriptions of JSON values. Each one checks a value and gives its TypeScript type. */

/** `T` is the type of every value that passes `verify`. */
export interface Shape<T> {
  /** Throws a {@link Mismatch} that names the place. */
  verify(value: unknown, at: string): void;
  /** The accepted strings or numbers, if there are only a few. {@link oneOf} chooses by them. */
  readonly codes?: readonly unknown[];
  /** Whether the field can be missing. */
  readonly optional?: boolean;
  /** Never set. It keeps `T` in the type. */
  readonly type?: T;
}

export type Infer<S> = S extends Shape<infer T> ? T : never;

/** Some fields of an object. The fields of several parts can make up one object. */
export interface Part<T> {
  /** Whether every code in the record is one that this part accepts. */
  fits(record: Fields): boolean;
  /** Checks the fields of this part and adds their names to `known`. */
  verify(record: Fields, at: string, known: Set<string>): void;
  readonly type?: T;
}

type Fields = Readonly<Record<string, unknown>>;
type Shapes = Readonly<Record<string, Shape<unknown>>>;
type Optional = { readonly optional: true };
type Flat<T> = { [K in keyof T]: T[K] } & {};
type FieldsOf<S extends Shapes> = Flat<
  { [K in keyof S as S[K] extends Optional ? never : K]: Infer<S[K]> } & {
    [K in keyof S as S[K] extends Optional ? K : never]?: Infer<S[K]>;
  }
>;
type PartOf<P> = P extends Part<infer T> ? T : never;
type All<P extends readonly unknown[]> = P extends readonly [infer First, ...infer Rest]
  ? PartOf<First> & All<Rest>
  : unknown;

export class Mismatch extends Error {}

/** Returns the value with its type if it has the shape. */
export function parse<T>(shape: Shape<T>, value: unknown): T {
  shape.verify(value, "report");
  // `verify` has checked everything that `T` says.
  return value as T;
}

export function isRecord(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export const string: Shape<string> = {
  verify(value, at) {
    if (typeof value !== "string") throw new Mismatch(`${at} is no string`);
  },
};

/** A number of things, a time in seconds, or a version. */
export const integer: Shape<number> = {
  verify(value, at) {
    if (!Number.isSafeInteger(value)) throw new Mismatch(`${at} is no integer`);
  },
};

export function code<const C extends string | number>(...codes: C[]): Shape<C> {
  return {
    codes,
    verify(value, at) {
      if (!codes.some((code) => code === value)) {
        throw new Mismatch(`${at} has the unknown value ${JSON.stringify(value)}`);
      }
    },
  };
}

export function nullable<T>(shape: Shape<T>): Shape<T | null> {
  return {
    verify(value, at) {
      if (value !== null) shape.verify(value, at);
    },
  };
}

export function optional<T>(shape: Shape<T>): Shape<T> & Optional {
  return { ...shape, optional: true };
}

/** A field that the object must not have. */
export const absent: Shape<never> & Optional = {
  codes: [],
  optional: true,
  verify(_, at) {
    throw new Mismatch(`${at} is unexpected`);
  },
};

export function list<T>(item: Shape<T>): Shape<T[]> {
  return {
    verify(value, at) {
      if (!Array.isArray(value)) throw new Mismatch(`${at} is no list`);
      value.forEach((entry, index) => item.verify(entry, `${at}[${index}]`));
    },
  };
}

/** An object with any keys. */
export function record<T>(item: Shape<T>): Shape<Record<string, T>> {
  return {
    verify(value, at) {
      if (!isRecord(value)) throw new Mismatch(`${at} is no object`);
      for (const [key, entry] of Object.entries(value)) item.verify(entry, `${at}.${key}`);
    },
  };
}

export function fields<S extends Shapes>(shapes: S): Part<FieldsOf<S>> {
  const entries = Object.entries(shapes);
  return {
    fits: (value) =>
      entries.every(([name, { codes, optional }]) =>
        name in value ? (codes?.includes(value[name]) ?? true) : optional || !codes,
      ),
    verify(value, at, known) {
      for (const [name, shape] of entries) {
        known.add(name);
        if (name in value) shape.verify(value[name], `${at}.${name}`);
        else if (!shape.optional) throw new Mismatch(`${at}.${name} is missing`);
      }
    },
  };
}

/** The fields of the one part whose codes the object has. */
export function oneOf<const P extends readonly Part<unknown>[]>(
  ...parts: P
): Part<PartOf<P[number]>> {
  return {
    fits: (value) => parts.some((part) => part.fits(value)),
    verify(value, at, known) {
      const part = parts.find((part) => part.fits(value));
      if (!part) throw new Mismatch(`${at} has an unknown code or an unknown combination of codes`);
      part.verify(value, at, known);
    },
  };
}

/** All of these fields together. */
export function allOf<const P extends readonly Part<unknown>[]>(...parts: P): Part<All<P>> {
  return {
    fits: (value) => parts.every((part) => part.fits(value)),
    verify(value, at, known) {
      for (const part of parts) part.verify(value, at, known);
    },
  };
}

/** An object with these fields and no others. */
export function object<T>(part: Part<T>): Shape<T> {
  return {
    verify(value, at) {
      if (!isRecord(value)) throw new Mismatch(`${at} is no object`);
      const known = new Set<string>();
      part.verify(value, at, known);
      const unknown = Object.keys(value).find((name) => !known.has(name));
      if (unknown !== undefined) throw new Mismatch(`${at}.${unknown} is unknown`);
    },
  };
}
