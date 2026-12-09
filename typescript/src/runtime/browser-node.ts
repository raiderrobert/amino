import { readFileSync } from "node:fs";

import { Engine, initSync, language_version, parse_schema, set_host } from "../../wasm/browser/amino_browser.js";
import { host } from "../host.js";
import type { EvaluatorRuntime } from "../raw.js";

initSync({ module: readFileSync(new URL("../../wasm/browser/amino_browser_bg.wasm", import.meta.url)) });
set_host(host);

export const runtime: EvaluatorRuntime = { Engine, languageVersion: language_version, parseSchema: parse_schema };
