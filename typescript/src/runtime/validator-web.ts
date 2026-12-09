import init, { Engine, language_version } from "../../wasm/validator/amino_wasm.js";
import type { ValidatorRuntime } from "../raw.js";

await init();

export const runtime: ValidatorRuntime = { Engine, languageVersion: language_version };
