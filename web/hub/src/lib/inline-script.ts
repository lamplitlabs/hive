// A value written into a <script> the page runs before React: the boot
// scripts in the document head (sidebar, mode, appearance).
//
// JSON.stringify alone is not enough there. What it writes is a JavaScript
// literal, but the HTML parser reads the script's text first: a value holding
// "</script>" would end the script early, and "<!--" changes how the rest is
// read. U+2028 and U+2029 end a line in engines older than ES2019. Each of
// these is written as its \uXXXX escape, which means the same inside a string
// literal and nothing to the HTML parser. They occur only inside the strings
// of JSON, so replacing them everywhere leaves the value what it was.
const UNSAFE_IN_SCRIPT = /[<>/\u2028\u2029]/g;

export type ScriptValue =
  | string
  | number
  | boolean
  | null
  | readonly ScriptValue[]
  | { readonly [key: string]: ScriptValue };

export function scriptLiteral(value: ScriptValue): string {
  return JSON.stringify(value).replace(
    UNSAFE_IN_SCRIPT,
    (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"),
  );
}
