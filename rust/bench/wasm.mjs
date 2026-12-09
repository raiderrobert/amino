/**
 * Loads one WebAssembly build of the npm package in ../../typescript and returns the thin layer over it that the
 * binding checks use: `engine(schema, options)` builds an engine, and `AminoError` is the package's error class.
 * Needs `just build-wasm` first.
 *
 * Usage: const { engine, AminoError } = await load("index" | "browser" | "validator");
 */
export async function load(entry) {
  const variant = { index: "full", browser: "browser", validator: "validator" }[entry];
  if (variant === undefined) throw new Error(`unknown entry point ${entry}`);
  const dist = new URL("../../typescript/dist/", import.meta.url);
  const { CoreEvaluator, CoreValidator } = await import(new URL("core.js", dist));
  const { build } = await import(new URL("registration.js", dist));
  const { AminoError } = await import(new URL("errors.js", dist));
  const { runtime } = await import(new URL(`runtime/${variant}-node.js`, dist));
  const evaluates = variant !== "validator";
  const Core = evaluates ? CoreEvaluator : CoreValidator;
  const engine = (schema, options = {}) => {
    const built = build(schema, options, evaluates);
    try {
      return new Core(new runtime.Engine(...built.args), built.callables);
    } catch (e) {
      if (typeof e === "string" && e.startsWith("err\t")) {
        const [, code, offset, ...message] = e.split("\t");
        throw new AminoError(code, message.join("\t"), undefined, offset === "" ? null : Number(offset));
      }
      throw e;
    }
  };
  return { engine, AminoError, evaluates };
}
