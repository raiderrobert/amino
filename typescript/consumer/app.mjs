/** A browser app that uses all three web entry points, for the bundler checks. */
import * as full from "@raiderrobert/amino";
import * as browser from "@raiderrobert/amino/browser";
import * as validator from "@raiderrobert/amino/validator";

import { check } from "./checks.mjs";

check("default", full, true);
check("browser", browser, true);
check("validator", validator, false);
globalThis.aminoChecked = true;
