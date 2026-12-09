import { readFileSync } from "node:fs";

import { Engine, initSync, language_version } from "../../wasm/validator/amino_wasm.js";
import type { ValidatorRuntime } from "../raw.js";

initSync({ module: readFileSync(new URL("../../wasm/validator/amino_wasm_bg.wasm", import.meta.url)) });

export const runtime: ValidatorRuntime = { Engine, languageVersion: language_version };
