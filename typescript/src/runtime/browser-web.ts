import init, { Engine, language_version, parse_schema, set_host } from "../../wasm/browser/amino_browser.js";
import { host } from "../host.js";
import type { EvaluatorRuntime } from "../raw.js";

await init();
set_host(host);

export const runtime: EvaluatorRuntime = { Engine, languageVersion: language_version, parseSchema: parse_schema };
